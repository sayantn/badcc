use std::borrow::Cow;
use std::io::{self, IsTerminal as _, Write};
use std::ops::Range;
use std::sync::LazyLock;
use std::{env, fmt};

use anstyle::{AnsiColor, Color, Style};
use terminal_size::Width;
use unicode_width::UnicodeWidthChar as _;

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
        if !*USE_COLOR {
            return Style::new();
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Mark {
    None,
    Secondary,
    Primary,
}

pub(super) fn write_summary(
    out: &mut impl Write,
    warnings: usize,
    errors: usize,
) -> io::Result<()> {
    let w_word = if warnings == 1 { "warning" } else { "warnings" };
    let e_word = if errors == 1 { "error" } else { "errors" };
    match (warnings, errors) {
        (0, 0) => Ok(()),
        (w, 0) => writeln!(out, "{w} {w_word} generated."),
        (0, e) => writeln!(out, "{e} {e_word} generated."),
        (w, e) => writeln!(out, "{w} {w_word} and {e} {e_word} generated."),
    }
}

pub(super) fn write_diag(
    out: &mut impl Write,
    span: Span,
    secondary: &[Span],
    message: fmt::Arguments<'_>,
    level: Level,
) -> io::Result<()> {
    let max_width = *TERMINAL_WIDTH;
    write_single(out, span, secondary, message, level, max_width)?;

    let mut macro_frames = Vec::new();
    let mut include_frames = Vec::new();
    for exp in span.ancestors() {
        match *exp.0 {
            ExpansionData::Macro { name, call_site } => macro_frames.push((name, call_site)),
            ExpansionData::Include { include_site } => include_frames.push(include_site),
            ExpansionData::Paste { .. } | ExpansionData::Stringify { .. } => unreachable!(),
        }
    }

    // Macro expansion stack: full snippets up to depth 3; collapse middle frames beyond that.
    let n = macro_frames.len();
    for (idx, &(name, call_site)) in macro_frames.iter().enumerate() {
        if n <= 3 || idx == 0 || idx == n - 1 {
            write_single(
                out,
                call_site,
                &[],
                format_args!("in expansion of macro `{name}`"),
                Level::Note,
                max_width,
            )?;
        } else {
            write_header(
                out,
                call_site,
                format_args!("in expansion of macro `{name}`"),
                Level::Note,
            )?;
        }
    }

    // Token-synthesis operand notes, skipping operands already visible in the snippets above.
    let already_shown = |op: Span| {
        lines_cover(span, op)
            || macro_frames
                .iter()
                .enumerate()
                .filter(|&(idx, _)| n <= 3 || idx == 0 || idx == n - 1)
                .any(|(_, &(_, site))| lines_cover(site, op))
    };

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
                    if !already_shown(op) {
                        write_single(
                            out,
                            op,
                            &[],
                            format_args!("pasted operand here"),
                            Level::Note,
                            max_width,
                        )?;
                    }
                }
            }
            ExpansionData::Stringify {
                arg: Some(arg_span),
                ..
            } if !already_shown(arg_span) => {
                write_single(
                    out,
                    arg_span,
                    &[],
                    format_args!("stringified from here"),
                    Level::Note,
                    max_width,
                )?;
            }
            _ => {}
        }
    }

    // Include stack as compact one-liners.
    for site in include_frames {
        write_header(out, site, format_args!("included from here"), Level::Note)?;
    }

    Ok(())
}

fn write_header(
    out: &mut impl Write,
    span: Span,
    message: fmt::Arguments<'_>,
    level: Level,
) -> io::Result<()> {
    let line_starts = span.start.src.line_starts();
    let (start_idx, _) = physical_line_range(span);
    let column = span.start.offset - line_starts[start_idx];

    let style = level.style();

    write_filename(out, span.start.file.as_bytes())?;
    writeln!(
        out,
        ":{}:{}: {style}{}{style:#}: {message}",
        span.start.line,
        column + 1,
        level.desc(),
    )
}

fn write_filename(out: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let unescaped = if bytes.contains(&b'\\') {
        let mut buf = Vec::with_capacity(bytes.len());
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'\\'
                && let Some(&next @ (b'\\' | b'"')) = bytes.get(i + 1)
            {
                buf.push(next);
                i += 2;
            } else {
                buf.push(bytes[i]);
                i += 1;
            }
        }
        Cow::Owned(buf)
    } else {
        Cow::Borrowed(bytes)
    };

    for ch in String::from_utf8_lossy(&unescaped).chars() {
        if ch.is_control() {
            write!(out, "{}", ch.escape_default())?;
        } else {
            write!(out, "{ch}")?;
        }
    }
    Ok(())
}

fn project_to_frame(mut sec: Span, target: Span) -> Option<Span> {
    let target_frame = target.parent.map(Expansion::frame);
    while sec.parent.map(Expansion::frame) != target_frame {
        sec = sec.parent?.parent_site();
    }
    (sec.start.src == target.start.src).then_some(sec)
}

fn write_single(
    out: &mut impl Write,
    span: Span,
    secondary: &[Span],
    message: fmt::Arguments<'_>,
    level: Level,
    max_width: usize,
) -> io::Result<()> {
    let file_bytes = span.start.src.bytes();
    let line_starts = span.start.src.line_starts();

    let span_start = span.start.offset;
    let span_end = span_start + span.len;

    let (start_idx, end_idx) = physical_line_range(span);

    let projected: Vec<Span> = secondary
        .iter()
        .filter_map(|&s| project_to_frame(s, span))
        .collect();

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

        let clamp_range = |s: usize, e: usize| {
            let a = s.saturating_sub(line_start).min(line_bytes.len());
            let b = e
                .min(line_end)
                .saturating_sub(line_start)
                .min(line_bytes.len());
            a..b
        };

        let primary = clamp_range(span_start, span_end);
        let sec_ranges: Vec<_> = projected
            .iter()
            .filter_map(|s| {
                let s_start = s.start.offset;
                let s_end = s_start + s.len;
                (s_end > line_start && s_start < line_end).then(|| clamp_range(s_start, s_end))
            })
            .collect();

        let win = format_windowed_line(line_bytes, primary, &sec_ranges, gutter_width, max_width);
        let left = if win.left_dots { "..." } else { "" };
        let right = if win.right_dots { "..." } else { "" };
        let line = span.start.line + (idx - start_idx);

        write!(out, "{line:>width$} | {left}")?;
        write_styled_source(out, &win.chars, &win.char_marks, style)?;
        writeln!(out, "{right}")?;

        write!(out, "{:width$} | ", "")?;
        write_underline(out, &win.col_marks, style)?;
        writeln!(out)?;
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

fn physical_line_range(span: Span) -> (usize, usize) {
    let line_starts = span.start.src.line_starts();
    let last_line = line_starts.len() - 2;
    let start = (line_starts.partition_point(|&s| s <= span.start.offset) - 1).min(last_line);
    let end = if span.len == 0 {
        start
    } else {
        let span_end = span.start.offset + span.len;
        (line_starts.partition_point(|&s| s < span_end) - 1).min(last_line)
    };
    (start, end)
}

fn lines_cover(outer: Span, inner: Span) -> bool {
    if outer.start.src != inner.start.src {
        return false;
    }
    let (o_start, o_end) = physical_line_range(outer);
    let (i_start, i_end) = physical_line_range(inner);
    i_start >= o_start && i_end <= o_end
}

struct WindowedLine {
    chars: Vec<char>,
    char_marks: Vec<Mark>,
    col_marks: Vec<Mark>,
    left_dots: bool,
    right_dots: bool,
}

fn format_windowed_line(
    line_bytes: &[u8],
    primary: Range<usize>,
    secondary: &[Range<usize>],
    gutter_width: usize,
    max_width: usize,
) -> WindowedLine {
    let line = String::from_utf8_lossy(line_bytes);
    let mut chars = Vec::with_capacity(line.len());
    let mut char_marks = Vec::with_capacity(line.len());
    let mut cols = Vec::with_capacity(line.len() + 1);
    cols.push(0);
    let mut cur_col = 0;

    let mut primary_col_start = None;

    for (byte_idx, ch) in line.char_indices() {
        let mark = if primary.contains(&byte_idx) {
            Mark::Primary
        } else if secondary.iter().any(|r| r.contains(&byte_idx)) {
            Mark::Secondary
        } else {
            Mark::None
        };

        if mark == Mark::Primary {
            primary_col_start.get_or_insert(cur_col);
        }

        if ch == '\t' {
            let spaces = 4 - (cur_col % 4);
            for _ in 0..spaces {
                chars.push(' ');
                char_marks.push(mark);
                cur_col += 1;
                cols.push(cur_col);
            }
        } else if !ch.is_control() {
            chars.push(ch);
            char_marks.push(mark);
            cur_col += ch.width().unwrap_or(0);
            cols.push(cur_col);
        }
    }

    let total_w = cur_col;
    let span_start = primary_col_start.unwrap_or(total_w);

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

    let left_pad = if left_dots { 3 } else { 0 };
    let win_col_start = cols[win_start];
    let win_col_end = cols[win_end];
    let mut col_marks = vec![Mark::None; left_pad + (win_col_end - win_col_start)];

    for i in win_start..win_end {
        let m = char_marks[i];
        if m == Mark::None {
            continue;
        }
        let c0 = left_pad + (cols[i] - win_col_start);
        let c1 = left_pad + (cols[i + 1] - win_col_start);
        for slot in &mut col_marks[c0..c1] {
            *slot = (*slot).max(m);
        }
    }

    // Zero-length or EOL primary span still gets a single `^`.
    if !col_marks.contains(&Mark::Primary) {
        let pos = left_pad + span_start.saturating_sub(win_col_start);
        if pos < col_marks.len() {
            col_marks[pos] = Mark::Primary;
        } else {
            col_marks.resize(pos + 1, Mark::None);
            col_marks[pos] = Mark::Primary;
        }
    }

    // Trim trailing unmarked columns.
    while col_marks.last() == Some(&Mark::None) {
        col_marks.pop();
    }

    WindowedLine {
        chars: chars[win_start..win_end].to_vec(),
        char_marks: char_marks[win_start..win_end].to_vec(),
        col_marks,
        left_dots,
        right_dots,
    }
}

fn write_styled_source(
    out: &mut impl Write,
    chars: &[char],
    marks: &[Mark],
    style: Style,
) -> io::Result<()> {
    let mut active = false;
    for (&ch, &m) in chars.iter().zip(marks) {
        let want = m == Mark::Primary;
        if want != active {
            if want {
                write!(out, "{style}")?;
            } else {
                write!(out, "{style:#}")?;
            }
            active = want;
        }
        write!(out, "{ch}")?;
    }
    if active {
        write!(out, "{style:#}")?;
    }
    Ok(())
}

fn write_underline(out: &mut impl Write, col_marks: &[Mark], style: Style) -> io::Result<()> {
    let mut active = false;
    for &m in col_marks {
        let want = m != Mark::None;
        if want != active {
            if want {
                write!(out, "{style}")?;
            } else {
                write!(out, "{style:#}")?;
            }
            active = want;
        }
        let ch = match m {
            Mark::None => ' ',
            Mark::Secondary => '~',
            Mark::Primary => '^',
        };
        write!(out, "{ch}")?;
    }
    if active {
        write!(out, "{style:#}")?;
    }
    Ok(())
}

static USE_COLOR: LazyLock<bool> = LazyLock::new(|| {
    io::stderr().is_terminal() && env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
});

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Location, QuotedData, SourceFile};
    use std::path::Path;

    fn render_underline(marks: &[Mark]) -> String {
        let mut out = Vec::new();
        write_underline(&mut out, marks, Style::new()).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn filename_unescaping_and_sanitizing() {
        let mut out = Vec::new();
        write_filename(&mut out, br#"C:\\dir\\\"a\"\x01"#).unwrap();
        assert_eq!(String::from_utf8(out).unwrap(), r#"C:\dir\"a"\x01"#);

        let mut ctrl = Vec::new();
        write_filename(&mut ctrl, b"a\nb\x1bc").unwrap();
        assert_eq!(String::from_utf8(ctrl).unwrap(), r"a\nb\u{1b}c");
    }

    #[test]
    fn windowed_line_tabs_ellipsis_and_secondary() {
        let win = format_windowed_line(b"\tx", 1..2, &[], 4, 80);
        assert_eq!(win.chars.iter().collect::<String>(), "    x");
        assert_eq!(render_underline(&win.col_marks), "    ^");

        let line = format!("{}ERR{}", "a".repeat(60), "b".repeat(60));
        let win = format_windowed_line(line.as_bytes(), 60..63, &[], 4, 40);
        assert!(win.left_dots && win.right_dots);
        assert_eq!(
            win.col_marks
                .iter()
                .filter(|&&m| m == Mark::Primary)
                .count(),
            3
        );

        let win = format_windowed_line(b"1 * 2 / 0", 6..7, &[0..5, 8..9], 4, 80);
        assert_eq!(render_underline(&win.col_marks), "~~~~~ ^ ~");
    }

    #[test]
    fn lines_cover_ignores_logical_line_collisions() {
        let src = SourceFile::from_bytes(Box::from(Path::new("t.c")), b"aaa\nbbb\n".to_vec());
        let file = QuotedData::intern(b"t.c");
        // Different physical lines, same logical line (e.g. after `#line 1`).
        let line1 = Span::new(
            Location {
                src,
                offset: 0,
                file,
                line: 1,
            },
            3,
        );
        let line2 = Span::new(
            Location {
                src,
                offset: 4,
                file,
                line: 1,
            },
            3,
        );
        assert!(!lines_cover(line1, line2));
        assert!(lines_cover(
            line1,
            Span::new(
                Location {
                    src,
                    offset: 1,
                    file,
                    line: 1
                },
                1
            )
        ));
    }
}
