use std::sync::LazyLock;
use std::{env, io};

use anstyle::{AnsiColor, Color, Style};
use terminal_size::Width;
use unicode_width::UnicodeWidthChar;

use super::{Expansion, ExpansionData, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Level {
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

pub(super) fn emit_msg(span: Span, message: &str, level: Level) {
    let max_width = *TERMINAL_WIDTH;
    emit_single(span, message, level, max_width);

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
            emit_single(call_site, &msg, Level::Note, max_width);
        } else {
            emit_header(call_site, &msg, Level::Note);
        }
    }

    // Include stack as compact one-liners.
    for site in include_frames {
        emit_header(site, "included from here", Level::Note);
    }
}

fn emit_single(span: Span, message: &str, level: Level, max_width: usize) {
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

    emit_header(span, message, level);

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

fn emit_header(span: Span, message: &str, level: Level) {
    let line_starts = span.start.src.line_starts();
    let last_line = line_starts.len() - 2;
    let start_idx = (line_starts.partition_point(|&s| s <= span.start.offset) - 1).min(last_line);
    let column = span.start.offset - line_starts[start_idx];

    let style = level.style();
    let file_display = String::from_utf8_lossy(span.start.file.as_bytes());

    eprintln!(
        "{file_display}:{}:{}: {style}{}{style:#}: {message}",
        span.start.line,
        column + 1,
        level.desc(),
    );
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
        emit_header(span, msg, Level::Note);
    } else {
        emit_single(span, msg, Level::Note, max_width);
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
