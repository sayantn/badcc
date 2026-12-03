use std::fmt::Debug;
use std::hash::Hash;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{env, fs, io, iter, panic, ptr};

use anstyle::{AnsiColor, Color, Style};
use hashbrown::HashMap;
use parking_lot::RwLock;
use terminal_size::Width;
use unicode_width::UnicodeWidthChar;

use crate::{Ident, QuotedData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Location {
    pub src: SourceFile,
    pub offset: usize,
    pub file: QuotedData,
    pub line: usize,
}

struct SourceFileData {
    path: Box<Path>,
    bytes: Box<[u8]>,
    line_starts: Box<[usize]>,
}

#[derive(Clone, Copy)]
pub struct SourceFile(&'static SourceFileData);

static FILE_CACHE: LazyLock<RwLock<HashMap<PathBuf, SourceFile>>> = LazyLock::new(RwLock::default);

impl SourceFile {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().canonicalize()?;

        // Fast path: already loaded.
        if let Some(&file) = FILE_CACHE.read().get(&path) {
            return Ok(file);
        }

        // Slow path: hold write lock across check + read so concurrent callers don't double-read.
        let mut cache = FILE_CACHE.write();
        if let Some(&file) = cache.get(&path) {
            return Ok(file);
        }

        let src = fs::read(&path)?;
        let file = Self::from_bytes(path.clone().into_boxed_path(), src);
        cache.insert(path, file);
        Ok(file)
    }

    fn from_bytes(path: Box<Path>, mut bytes: Vec<u8>) -> Self {
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }

        let line_starts = iter::once(0)
            .chain(memchr::memchr_iter(b'\n', &bytes).map(|i| i + 1))
            .collect();

        let data = Box::leak(Box::new(SourceFileData {
            path,
            bytes: bytes.into_boxed_slice(),
            line_starts,
        }));

        Self(data)
    }

    pub fn path(self) -> &'static Path {
        &self.0.path
    }

    pub fn bytes(self) -> &'static [u8] {
        &self.0.bytes
    }

    pub fn line_starts(self) -> &'static [usize] {
        &self.0.line_starts
    }
}

impl PartialEq for SourceFile {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for SourceFile {}

impl Hash for SourceFile {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        ptr::hash(self.0, state);
    }
}

impl Debug for SourceFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SourceFile").field(&self.path()).finish()
    }
}

#[derive(Debug, Clone, Copy)]
enum ExpansionData {
    Macro {
        name: Ident,
        call_site: Span,
    },
    Paste {
        lhs: Span,
        rhs: Span,
        macro_frame: Expansion,
    },
    Stringify {
        arg: Option<Span>,
        macro_frame: Expansion,
    },
    Include {
        include_site: Span,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Expansion(&'static ExpansionData);

impl Expansion {
    fn alloc(data: ExpansionData) -> Self {
        Self(Box::leak(Box::new(data)))
    }

    /// Strips token-synthesis wrappers (`Paste`, `Stringify`) to the enclosing
    /// lexical frame (`Macro` or `Include`).
    fn frame(self) -> Self {
        match *self.0 {
            ExpansionData::Macro { .. } | ExpansionData::Include { .. } => self,
            ExpansionData::Paste { macro_frame, .. }
            | ExpansionData::Stringify { macro_frame, .. } => macro_frame,
        }
    }

    /// Location in the outer frame that entered this frame.
    fn parent_site(self) -> Span {
        match *self.0 {
            ExpansionData::Macro { call_site, .. } => call_site,
            ExpansionData::Include { include_site } => include_site,
            ExpansionData::Paste { macro_frame, .. }
            | ExpansionData::Stringify { macro_frame, .. } => macro_frame.parent_site(),
        }
    }
}

fn frame_depth(mut parent: Option<Expansion>) -> usize {
    let mut depth = 0;
    while let Some(exp) = parent {
        depth += 1;
        parent = exp.parent_site().parent;
    }
    depth
}

impl PartialEq for Expansion {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for Expansion {}

#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub start: Location,
    pub len: usize,
    pub parent: Option<Expansion>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Level {
    Error,
    Warning,
    Note,
}

impl Level {
    const ERROR_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Red)));
    const WARNING_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Yellow)));
    const NOTE_STYLE: Style = Style::new().fg_color(Some(Color::Ansi(AnsiColor::Blue)));

    fn style(self) -> Style {
        match self {
            Self::Error => Self::ERROR_STYLE,
            Self::Warning => Self::WARNING_STYLE,
            Self::Note => Self::NOTE_STYLE,
        }
    }

    fn desc(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
            Self::Note => "note",
        }
    }
}

impl Span {
    pub fn new(start: Location, len: usize) -> Self {
        Self {
            start,
            len,
            parent: None,
        }
    }

    /// Allocates a shared expansion frame for all tokens produced by a macro invocation.
    pub fn enter_macro(self, name: Ident) -> Expansion {
        Expansion::alloc(ExpansionData::Macro {
            name,
            call_site: self,
        })
    }

    /// Allocates a shared expansion frame for tokens lexed from an `#include`d file.
    pub fn enter_include(self) -> Expansion {
        Expansion::alloc(ExpansionData::Include { include_site: self })
    }

    /// Attaches a `##` paste synthesis frame to this span.
    pub fn enter_paste(self, lhs: Self, rhs: Self, macro_frame: Expansion) -> Self {
        debug_assert!(matches!(*macro_frame.0, ExpansionData::Macro { .. }));
        self.with_parent(Expansion::alloc(ExpansionData::Paste {
            lhs,
            rhs,
            macro_frame,
        }))
    }

    /// Attaches a `#` stringify synthesis frame to this span.
    pub fn enter_stringify(self, arg: Option<Self>, macro_frame: Expansion) -> Self {
        debug_assert!(matches!(*macro_frame.0, ExpansionData::Macro { .. }));
        self.with_parent(Expansion::alloc(ExpansionData::Stringify {
            arg,
            macro_frame,
        }))
    }

    /// Attaches a macro expansion frame to this span.
    pub fn with_parent(mut self, parent: Expansion) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn ancestors(self) -> impl FusedIterator<Item = Expansion> {
        iter::successors(self.parent.map(Expansion::frame), |exp| {
            exp.parent_site().parent.map(Expansion::frame)
        })
    }

    /// Outermost call-site span (needed for `__LINE__` and `__FILE__` inside macros).
    pub fn root(mut self) -> Self {
        while let Some(exp) = self.parent {
            match *exp.0 {
                ExpansionData::Include { .. } => break,
                _ => self = exp.parent_site(),
            }
        }
        self
    }

    pub fn line(self) -> usize {
        self.start.line
    }

    pub fn file(self) -> QuotedData {
        self.start.file
    }

    pub fn merge(mut self, mut other: Self) -> Self {
        if self.parent.map(Expansion::frame) != other.parent.map(Expansion::frame) {
            let mut d1 = frame_depth(self.parent);
            let mut d2 = frame_depth(other.parent);

            while d1 > d2 {
                self = self.parent.unwrap().parent_site();
                d1 -= 1;
            }
            while d2 > d1 {
                other = other.parent.unwrap().parent_site();
                d2 -= 1;
            }
            while self.parent.map(Expansion::frame) != other.parent.map(Expansion::frame) {
                self = self.parent.unwrap().parent_site();
                other = other.parent.unwrap().parent_site();
            }
        }

        if self.start.src != other.start.src {
            return self;
        }

        let start = if other.start.offset < self.start.offset {
            other.start
        } else {
            self.start
        };
        let end = (self.start.offset + self.len).max(other.start.offset + other.len);

        // Preserve `Paste`/`Stringify` on `s.merge(s)`, otherwise collapse to the shared frame.
        let parent = if self.parent == other.parent {
            self.parent
        } else {
            self.parent.map(Expansion::frame)
        };

        Self {
            start,
            len: end - start.offset,
            parent,
        }
    }

    fn emit_header(self, message: &str, level: Level) {
        let line_starts = self.start.src.line_starts();
        let last_line = line_starts.len() - 2;
        let start_idx =
            (line_starts.partition_point(|&s| s <= self.start.offset) - 1).min(last_line);
        let column = self.start.offset - line_starts[start_idx];

        let style = level.style();
        let file_display = String::from_utf8_lossy(self.start.file.as_bytes());

        eprintln!(
            "{file_display}:{}:{}: {style}{}{style:#}: {message}",
            self.start.line,
            column + 1,
            level.desc(),
        );
    }

    fn emit_single(self, message: &str, level: Level, max_width: usize) {
        let file_bytes = self.start.src.bytes();
        let line_starts = self.start.src.line_starts();

        let span_start = self.start.offset;
        let span_end = span_start + self.len;

        let last_line = line_starts.len() - 2;
        let start_idx = (line_starts.partition_point(|&s| s <= span_start) - 1).min(last_line);
        let end_idx = if self.len == 0 {
            start_idx
        } else {
            (line_starts.partition_point(|&s| s < span_end) - 1).min(last_line)
        };

        let width = (self.start.line + (end_idx - start_idx))
            .checked_ilog10()
            .unwrap_or(0) as usize
            + 1;
        let gutter_width = width + 3; // "{line:>width$} | "
        let style = level.style();

        self.emit_header(message, level);

        for idx in start_idx..=end_idx {
            let line_start = line_starts[idx];
            let line_end = line_starts[idx + 1] - 1;
            let line_bytes = file_bytes[line_start..line_end].trim_suffix(b"\r");

            let hl_start = span_start.saturating_sub(line_start).min(line_bytes.len());
            let hl_end = span_end
                .min(line_end)
                .saturating_sub(line_start)
                .min(line_bytes.len());

            let before = String::from_utf8_lossy(&line_bytes[..hl_start]);
            let highlighted = String::from_utf8_lossy(&line_bytes[hl_start..hl_end]);
            let after = String::from_utf8_lossy(&line_bytes[hl_end..]);

            let win = format_windowed_line(&before, &highlighted, &after, gutter_width, max_width);
            let left = if win.left_dots { "..." } else { "" };
            let right = if win.right_dots { "..." } else { "" };
            let line = self.start.line + (idx - start_idx);

            eprintln!(
                "{line:>width$} | {left}{}{style}{}{style:#}{}{right}",
                win.before, win.highlighted, win.after,
            );
            eprintln!(
                "{:width$} | {:pad$}{style}{:^<caret_len$}{style:#}",
                "",
                "",
                "",
                pad = win.pad,
                caret_len = win.caret_len,
            );
        }
    }

    fn emit_msg(self, message: &str, level: Level) {
        let max_width = *TERMINAL_WIDTH;
        self.emit_single(message, level, max_width);

        let mut macro_frames = Vec::new();
        let mut include_frames = Vec::new();
        for exp in self.ancestors() {
            match *exp.0 {
                ExpansionData::Macro { name, call_site } => macro_frames.push((name, call_site)),
                ExpansionData::Include { include_site } => include_frames.push(include_site),
                ExpansionData::Paste { .. } | ExpansionData::Stringify { .. } => unreachable!(),
            }
        }

        // Token-synthesis operand notes (non-recursive so traces stay compact).
        let enclosing_call = macro_frames.first().map(|&(_, site)| site);
        if let Some(parent) = self.parent {
            match *parent.0 {
                ExpansionData::Paste {
                    lhs,
                    rhs,
                    macro_frame,
                } => {
                    let mut operands = Vec::new();
                    collect_paste_operands(lhs, macro_frame, &mut operands);
                    collect_paste_operands(rhs, macro_frame, &mut operands);
                    for op in operands {
                        emit_operand_note("pasted operand here", op, enclosing_call, max_width);
                    }
                }
                ExpansionData::Stringify {
                    arg: Some(arg_span),
                    ..
                } => {
                    emit_operand_note("stringified from here", arg_span, enclosing_call, max_width);
                }
                _ => {}
            }
        }

        // Macro expansion stack: full snippets up to depth 3; collapse middle frames beyond that.
        let n = macro_frames.len();
        for (idx, &(name, call_site)) in macro_frames.iter().enumerate() {
            let msg = format!("in expansion of macro `{name}`");
            if n <= 3 || idx == 0 || idx == n - 1 {
                call_site.emit_single(&msg, Level::Note, max_width);
            } else {
                call_site.emit_header(&msg, Level::Note);
            }
        }

        // Include stack as compact one-liners.
        for site in include_frames {
            site.emit_header("included from here", Level::Note);
        }
    }

    pub fn emit_fatal(self, message: &str) -> ! {
        self.emit_msg(message, Level::Error);
        exit()
    }

    pub fn emit_err(self, message: &str) {
        self.emit_msg(message, Level::Error);
    }

    pub fn emit_warn(self, message: &str) {
        self.emit_msg(message, Level::Warning);
    }

    pub fn emit_note(self, message: &str) {
        self.emit_msg(message, Level::Note);
    }
}

struct WindowedLine {
    before: String,
    highlighted: String,
    after: String,
    left_dots: bool,
    right_dots: bool,
    pad: usize,
    caret_len: usize,
}

fn push_segment(s: &str, chars: &mut Vec<char>, cols: &mut Vec<usize>, cur_col: &mut usize) {
    for ch in s.chars() {
        if ch == '\t' {
            let spaces = 4 - (*cur_col % 4);
            for _ in 0..spaces {
                chars.push(' ');
                *cur_col += 1;
                cols.push(*cur_col);
            }
        } else if !ch.is_control() {
            chars.push(ch);
            *cur_col += ch.width().unwrap_or(0);
            cols.push(*cur_col);
        }
    }
}

fn format_windowed_line(
    before: &str,
    highlighted: &str,
    after: &str,
    gutter_width: usize,
    max_width: usize,
) -> WindowedLine {
    let mut chars = Vec::with_capacity(before.len() + highlighted.len() + after.len());
    let mut cols = Vec::with_capacity(chars.capacity() + 1);
    cols.push(0);
    let mut cur_col = 0;

    push_segment(before, &mut chars, &mut cols, &mut cur_col);
    let hl_char_start = chars.len();
    let span_start = cur_col;

    push_segment(highlighted, &mut chars, &mut cols, &mut cur_col);
    let hl_char_end = chars.len();
    let span_end = cur_col;

    push_segment(after, &mut chars, &mut cols, &mut cur_col);
    let total_w = cur_col;

    let avail = max_width.saturating_sub(gutter_width).max(20);
    let (win_start, win_end, left_dots, right_dots) = if total_w <= avail {
        (0, chars.len(), false, false)
    } else {
        let snap_start = |target_col: usize| {
            let mut i = cols.partition_point(|&c| c < target_col);
            while i < chars.len() && cols[i + 1] == cols[i] {
                i += 1;
            }
            i
        };

        let ctx = avail / 4;
        let (mut ws, ld) = if span_start <= ctx {
            (0, false)
        } else {
            (snap_start(span_start - ctx), true)
        };
        let left_pad = if ld { 3 } else { 0 };

        if total_w - cols[ws] + left_pad <= avail {
            if ld {
                ws = snap_start(total_w.saturating_sub(avail - 3));
            }
            (ws, chars.len(), ld, false)
        } else {
            let max_end_col = cols[ws] + (avail - left_pad - 3);
            let we = cols
                .partition_point(|&c| c <= max_end_col)
                .saturating_sub(1);
            (ws, we, ld, true)
        }
    };

    let hl_s = hl_char_start.clamp(win_start, win_end);
    let hl_e = hl_char_end.clamp(win_start, win_end);
    let left_pad = if left_dots { 3 } else { 0 };

    WindowedLine {
        before: chars[win_start..hl_s].iter().collect(),
        highlighted: chars[hl_s..hl_e].iter().collect(),
        after: chars[hl_e..win_end].iter().collect(),
        left_dots,
        right_dots,
        pad: left_pad + span_start.saturating_sub(cols[win_start]),
        caret_len: span_end
            .min(cols[win_end])
            .saturating_sub(span_start)
            .max(1),
    }
}

fn collect_paste_operands(span: Span, frame: Expansion, out: &mut Vec<Span>) {
    if let Some(exp) = span.parent
        && let ExpansionData::Paste {
            lhs,
            rhs,
            macro_frame,
        } = *exp.0
        && macro_frame == frame
    {
        collect_paste_operands(lhs, frame, out);
        collect_paste_operands(rhs, frame, out);
    } else {
        out.push(span);
    }
}

fn emit_operand_note(msg: &str, span: Span, enclosing_call: Option<Span>, max_width: usize) {
    let same_line = enclosing_call
        .is_some_and(|call| call.start.src == span.start.src && call.start.line == span.start.line);
    if same_line {
        span.emit_header(msg, Level::Note);
    } else {
        span.emit_single(msg, Level::Note, max_width);
    }
}

static TERMINAL_WIDTH: LazyLock<usize> = LazyLock::new(|| {
    if let Some((Width(w), _)) = terminal_size::terminal_size_of(io::stderr())
        && w > 0
    {
        return usize::from(w);
    }
    env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|&w| w > 0)
        .unwrap_or(100)
});

pub fn exit() -> ! {
    panic::resume_unwind(Box::new(FatalError))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatalError;
