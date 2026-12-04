use std::cell::RefCell;
use std::io::{self, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::LazyLock;
use std::{env, mem};

use anstyle::{AnsiColor, Color, Style};
use terminal_size::Width;
use unicode_width::UnicodeWidthChar;

use super::{Expansion, ExpansionData, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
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

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub span: Span,
    pub level: Level,
    pub message: String,
}

#[derive(Debug, Default)]
pub struct Diagnostics {
    items: Vec<Diagnostic>,
    errors: usize,
    warnings: usize,
}

impl Diagnostics {
    pub fn items(&self) -> &[Diagnostic] {
        &self.items
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn error_count(&self) -> usize {
        self.errors
    }

    pub fn warning_count(&self) -> usize {
        self.warnings
    }

    pub fn has_errors(&self) -> bool {
        self.errors > 0
    }

    fn push(&mut self, diag: Diagnostic) {
        match diag.level {
            Level::Error => self.errors += 1,
            Level::Warning => self.warnings += 1,
            Level::Note => {}
        }
        self.items.push(diag);
    }

    /// Renders all accumulated diagnostics and an optional summary line into `out`.
    pub fn write_to(&self, out: &mut impl Write, label: Option<&str>) -> io::Result<()> {
        let max_width = *TERMINAL_WIDTH;
        for diag in &self.items {
            write_diag(out, diag.span, &diag.message, diag.level, max_width)?;
        }
        write_summary(out, self.warnings, self.errors, label)
    }

    /// Flushes all accumulated diagnostics to `stderr` under a single lock.
    pub fn emit_stderr(&self, label: Option<&str>) {
        if self.items.is_empty() {
            return;
        }
        let mut out = BufWriter::new(io::stderr().lock());
        let _ = self.write_to(&mut out, label);
        let _ = out.flush();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatalError;

pub fn exit() -> ! {
    panic::resume_unwind(Box::new(FatalError))
}

/// Runs `f` while batching all emitted diagnostics on the current thread, catching `FatalError`.
pub fn collect<T>(f: impl FnOnce() -> T) -> (Result<T, FatalError>, Diagnostics) {
    let guard = SinkGuard::enter();

    let res = match panic::catch_unwind(AssertUnwindSafe(f)) {
        Ok(val) => Ok(val),
        Err(payload) if payload.is::<FatalError>() => Err(FatalError),
        Err(payload) => panic::resume_unwind(payload), // `guard` restores previous sink on drop
    };

    (res, guard.finish())
}

pub(super) fn record(span: Span, level: Level, message: &str) {
    let batched = DIAG_SINK.with_borrow_mut(|slot| {
        if let Some(diags) = slot {
            diags.push(Diagnostic {
                span,
                level,
                message: message.to_owned(),
            });
            true
        } else {
            false
        }
    });

    if !batched {
        let mut out = BufWriter::new(io::stderr().lock());
        let _ = write_diag(&mut out, span, message, level, *TERMINAL_WIDTH);
        let _ = out.flush();
    }
}

thread_local! {
    static DIAG_SINK: RefCell<Option<Diagnostics>> = const { RefCell::new(None) };
}

struct SinkGuard {
    prev: Option<Diagnostics>,
    active: bool,
}

impl SinkGuard {
    fn enter() -> Self {
        let prev = DIAG_SINK.with_borrow_mut(|slot| slot.replace(Diagnostics::default()));
        Self { prev, active: true }
    }

    fn finish(mut self) -> Diagnostics {
        self.active = false;
        let prev = self.prev.take();
        DIAG_SINK
            .with_borrow_mut(|slot| mem::replace(slot, prev))
            .unwrap_or_default()
    }
}

impl Drop for SinkGuard {
    fn drop(&mut self) {
        if self.active {
            let prev = self.prev.take();
            DIAG_SINK.with_borrow_mut(|slot| *slot = prev);
        }
    }
}

fn write_summary(
    out: &mut impl Write,
    warnings: usize,
    errors: usize,
    label: Option<&str>,
) -> io::Result<()> {
    if warnings == 0 && errors == 0 {
        return Ok(());
    }
    if let Some(label) = label {
        write!(out, "{label}: ")?;
    }
    let w_word = if warnings == 1 { "warning" } else { "warnings" };
    let e_word = if errors == 1 { "error" } else { "errors" };
    match (warnings, errors) {
        (0, 0) => Ok(()),
        (w, 0) => writeln!(out, "{w} {w_word} generated."),
        (0, e) => writeln!(out, "{e} {e_word} generated."),
        (w, e) => writeln!(out, "{w} {w_word} and {e} {e_word} generated."),
    }
}

fn write_header(out: &mut impl Write, span: Span, message: &str, level: Level) -> io::Result<()> {
    let line_starts = span.start.src.line_starts();
    let last_line = line_starts.len() - 2;
    let start_idx = (line_starts.partition_point(|&s| s <= span.start.offset) - 1).min(last_line);
    let column = span.start.offset - line_starts[start_idx];

    let style = level.style();
    let file_display = String::from_utf8_lossy(span.start.file.as_bytes());

    writeln!(
        out,
        "{file_display}:{}:{}: {style}{}{style:#}: {message}",
        span.start.line,
        column + 1,
        level.desc(),
    )
}

fn write_single(
    out: &mut impl Write,
    span: Span,
    message: &str,
    level: Level,
    max_width: usize,
) -> io::Result<()> {
    let file_bytes = span.start.src.bytes();
    let line_starts = span.start.src.line_starts();

    let span_start = span.start.offset;
    let span_end = span_start + span.len;

    let last_line = line_starts.len() - 2;
    let start_idx = (line_starts.partition_point(|&s| s <= span_start) - 1).min(last_line);
    let end_idx = if span.len == 0 {
        start_idx
    } else {
        (line_starts.partition_point(|&s| s < span_end) - 1).min(last_line)
    };

    let width = (span.start.line + (end_idx - start_idx))
        .checked_ilog10()
        .unwrap_or(0) as usize
        + 1;
    let gutter_width = width + 3; // "{line:>width$} | "
    let style = level.style();

    write_header(out, span, message, level)?;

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
        let line = span.start.line + (idx - start_idx);

        writeln!(
            out,
            "{line:>width$} | {left}{}{style}{}{style:#}{}{right}",
            win.before, win.highlighted, win.after,
        )?;
        writeln!(
            out,
            "{:width$} | {:pad$}{style}{:^<caret_len$}{style:#}",
            "",
            "",
            "",
            pad = win.pad,
            caret_len = win.caret_len,
        )?;
    }

    Ok(())
}

fn write_diag(
    out: &mut impl Write,
    span: Span,
    message: &str,
    level: Level,
    max_width: usize,
) -> io::Result<()> {
    write_single(out, span, message, level, max_width)?;

    let mut macro_frames = Vec::new();
    let mut include_frames = Vec::new();
    for exp in span.ancestors() {
        match *exp.0 {
            ExpansionData::Macro { name, call_site } => macro_frames.push((name, call_site)),
            ExpansionData::Include { include_site } => include_frames.push(include_site),
            ExpansionData::Paste { .. } | ExpansionData::Stringify { .. } => unreachable!(),
        }
    }

    // Token-synthesis operand notes (non-recursive so traces stay compact).
    let enclosing_call = macro_frames.first().map(|&(_, site)| site);
    if let Some(parent) = span.parent {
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
                    write_operand_note(out, "pasted operand here", op, enclosing_call, max_width)?;
                }
            }
            ExpansionData::Stringify {
                arg: Some(arg_span),
                ..
            } => {
                write_operand_note(
                    out,
                    "stringified from here",
                    arg_span,
                    enclosing_call,
                    max_width,
                )?;
            }
            _ => {}
        }
    }

    // Macro expansion stack: full snippets up to depth 3; collapse middle frames beyond that.
    let n = macro_frames.len();
    for (idx, &(name, call_site)) in macro_frames.iter().enumerate() {
        let msg = format!("in expansion of macro `{name}`");
        if n <= 3 || idx == 0 || idx == n - 1 {
            write_single(out, call_site, &msg, Level::Note, max_width)?;
        } else {
            write_header(out, call_site, &msg, Level::Note)?;
        }
    }

    // Include stack as compact one-liners.
    for site in include_frames {
        write_header(out, site, "included from here", Level::Note)?;
    }

    Ok(())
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

fn write_operand_note(
    out: &mut impl Write,
    msg: &str,
    span: Span,
    enclosing_call: Option<Span>,
    max_width: usize,
) -> io::Result<()> {
    let same_line = enclosing_call
        .is_some_and(|call| call.start.src == span.start.src && call.start.line == span.start.line);
    if same_line {
        write_header(out, span, msg, Level::Note)
    } else {
        write_single(out, span, msg, Level::Note, max_width)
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
