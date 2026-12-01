use std::fmt::Debug;
use std::hash::Hash;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io, iter, panic, ptr};

use anstyle::{AnsiColor, Color, Style};
use fxhash::FxBuildHasher;
use hashbrown::HashMap;
use parking_lot::RwLock;
use unicode_width::UnicodeWidthStr;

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

static FILE_CACHE: LazyLock<RwLock<HashMap<PathBuf, SourceFile, FxBuildHasher>>> =
    LazyLock::new(RwLock::default);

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
pub struct Expansion {
    pub macro_name: Ident,
    pub call_site: Span,
}

#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub start: Location,
    pub len: usize,
    pub parent: Option<&'static Expansion>,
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
    pub fn enter_macro(self, macro_name: Ident) -> &'static Expansion {
        Box::leak(Box::new(Expansion {
            macro_name,
            call_site: self,
        }))
    }

    /// Attaches a macro expansion frame to this span.
    pub fn with_parent(mut self, parent: &'static Expansion) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn ancestors(self) -> impl FusedIterator<Item = &'static Expansion> {
        iter::successors(self.parent, |exp| exp.call_site.parent)
    }

    /// Outermost call-site span (needed for `__LINE__` and `__FILE__` inside macros).
    pub fn root(mut self) -> Self {
        while let Some(exp) = self.parent {
            self = exp.call_site;
        }
        self
    }

    pub fn line(self) -> usize {
        self.start.line
    }

    pub fn file(self) -> QuotedData {
        self.start.file
    }

    fn emit_single(self, message: &str, level: Level) {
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

        let column = span_start - line_starts[start_idx];
        let style = level.style();
        let file_display = String::from_utf8_lossy(self.start.file.as_bytes());

        eprintln!(
            "{file_display}:{}:{}: {style}{}{style:#}: {message}",
            self.start.line,
            column + 1,
            level.desc(),
        );

        for idx in start_idx..=end_idx {
            let line_start = line_starts[idx];
            let line_end = line_starts[idx + 1] - 1;
            let line_bytes = file_bytes[line_start..line_end].trim_suffix(b"\r");

            let hl_start = span_start.saturating_sub(line_start).min(line_bytes.len());
            let hl_end = (span_end.min(line_end) - line_start).min(line_bytes.len());

            let before = String::from_utf8_lossy(&line_bytes[..hl_start]);
            let highlighted = String::from_utf8_lossy(&line_bytes[hl_start..hl_end]);
            let after = String::from_utf8_lossy(&line_bytes[hl_end..]);

            let pad = before.width();
            let caret_len = highlighted.width().max(1);
            let line = self.start.line + (idx - start_idx);

            eprintln!("{line:>width$} | {before}{style}{highlighted}{style:#}{after}");
            eprintln!(
                "{:width$} | {:pad$}{style}{:^<caret_len$}{style:#}",
                "", "", ""
            );
        }
    }

    fn emit_msg(self, message: &str, level: Level) {
        self.emit_single(message, level);

        for exp in self.ancestors() {
            exp.call_site.emit_single(
                &format!("in expansion of macro `{}`", exp.macro_name),
                Level::Note,
            );
        }
    }

    pub fn emit_fatal(self, message: &str) -> ! {
        self.emit_msg(message, Level::Error);
        panic::resume_unwind(Box::new(FatalError))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatalError;
