use std::io;
use std::path::Path;

use crate::{
    Edit, HeaderKind, Ident, Location, PpNumber, PpToken, PpTokenKind, QuotedData, QuotedKind,
    SourceFile, Span, Whitespace,
};

pub(crate) fn preprocess_phase12(raw: &[u8]) -> (Option<Box<[u8]>>, Box<[Edit]>) {
    let mut logical = Vec::new();
    let mut edits: Vec<Edit> = Vec::new();
    let mut copy_from = 0;
    let mut i = 0;
    let mut phys_delta = 0;
    let mut line_delta = 0;

    while let Some(rel) = memchr::memchr2(b'\\', b'?', &raw[i..]) {
        i += rel;
        let Some((consumed, replacement, spliced_line)) = match_phase12_edit(raw, i) else {
            i += 1;
            continue;
        };

        if edits.is_empty() {
            logical.reserve(raw.len());
        }
        logical.extend_from_slice(&raw[copy_from..i]);
        if let Some(rep) = replacement {
            logical.push(rep);
        }

        let is_trigraph = replacement.is_some();
        phys_delta += consumed - usize::from(is_trigraph);
        line_delta += usize::from(spliced_line);

        let logical_offset = logical.len();
        if let Some(last) = edits.last_mut()
            && last.logical_offset == logical_offset
        {
            last.phys_delta = phys_delta;
            last.line_delta = line_delta;
        } else {
            edits.push(Edit {
                logical_offset,
                phys_delta,
                line_delta,
                prev_was_trigraph: is_trigraph,
            });
        }

        i += consumed;
        copy_from = i;
    }

    if edits.is_empty() {
        return (None, Box::default());
    }

    logical.extend_from_slice(&raw[copy_from..]);
    (Some(logical.into_boxed_slice()), edits.into_boxed_slice())
}

fn match_phase12_edit(raw: &[u8], i: usize) -> Option<(usize, Option<u8>, bool)> {
    match raw[i] {
        b'\\' => match_newline(raw, i + 1).map(|nl| (1 + nl, None, true)),
        b'?' => {
            if raw.get(i + 1) != Some(&b'?') {
                return None;
            }
            let rep = trigraph(*raw.get(i + 2)?)?;
            if rep == b'\\'
                && let Some(nl) = match_newline(raw, i + 3)
            {
                Some((3 + nl, None, true))
            } else {
                Some((3, Some(rep), false))
            }
        }
        _ => unreachable!(),
    }
}

fn match_newline(raw: &[u8], i: usize) -> Option<usize> {
    match raw.get(i) {
        Some(&b'\n') => Some(1),
        Some(&b'\r') if raw.get(i + 1) == Some(&b'\n') => Some(2),
        _ => None,
    }
}

fn trigraph(byte: u8) -> Option<u8> {
    Some(match byte {
        b'<' => b'{',
        b'>' => b'}',
        b'(' => b'[',
        b')' => b']',
        b'=' => b'#',
        b'/' => b'\\',
        b'\'' => b'^',
        b'!' => b'|',
        b'-' => b'~',
        _ => return None,
    })
}

#[derive(Debug)]
pub struct Lexer {
    bytes: &'static [u8],

    path: Box<Path>,
    source: SourceFile,
    offset: usize,
    start_offset: usize,
    start_phys: usize,

    file: QuotedData,
    line: usize,
    start_line: usize,

    phys_delta: usize,
    edit_idx: usize,
    next_edit_offset: usize,

    at_bol: bool,
}

impl Lexer {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = Box::from(path.as_ref());
        let source = SourceFile::open(&path)?;
        Ok(Self::new(path, source))
    }

    pub fn from_bytes(path: &Path, bytes: Vec<u8>) -> Self {
        let path: Box<Path> = path.into();
        let source = SourceFile::from_bytes(path.clone(), bytes);
        Self::new(path, source)
    }

    fn new(path: Box<Path>, source: SourceFile) -> Self {
        let file = intern_filename(path.as_os_str().as_encoded_bytes());

        let next_edit_offset = source
            .edits()
            .first()
            .map_or(usize::MAX, |e| e.logical_offset);

        Self {
            bytes: source.logical_bytes(),
            path,
            source,
            offset: 0,
            start_offset: 0,
            start_phys: 0,
            file,
            line: 1,
            start_line: 1,
            phys_delta: 0,
            edit_idx: 0,
            next_edit_offset,
            at_bol: true,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn source(&self) -> SourceFile {
        self.source
    }

    pub fn set_line(&mut self, line: usize) {
        self.line = line;
    }

    pub fn file(&self) -> QuotedData {
        self.file
    }

    pub fn set_file(&mut self, file: QuotedData) {
        debug_assert!(self.at_bol || self.offset == self.bytes.len());
        self.file = file;
    }

    #[inline]
    fn sync_edits(&mut self) {
        if self.offset >= self.next_edit_offset {
            self.sync_edits_slow();
        }
    }

    #[cold]
    fn sync_edits_slow(&mut self) {
        let offset = self.offset;
        self.advance_edits_while(|e| e.logical_offset <= offset);
    }

    fn advance_edits_while(&mut self, pred: impl Fn(Edit) -> bool) {
        let edits = self.source.edits();
        let prev_lines = self
            .edit_idx
            .checked_sub(1)
            .map_or(0, |i| edits[i].line_delta);

        while let Some(&edit) = edits.get(self.edit_idx)
            && pred(edit)
        {
            self.phys_delta = edit.phys_delta;
            self.edit_idx += 1;
        }

        let curr_lines = self
            .edit_idx
            .checked_sub(1)
            .map_or(0, |i| edits[i].line_delta);
        self.line += curr_lines - prev_lines;
        self.next_edit_offset = edits
            .get(self.edit_idx)
            .map_or(usize::MAX, |e| e.logical_offset);
    }

    #[inline]
    fn mark_start(&mut self) {
        self.sync_edits();
        self.start_offset = self.offset;
        self.start_phys = self.offset + self.phys_delta;
        self.start_line = self.line;
    }

    fn token_location(&self) -> Location {
        Location {
            src: self.source,
            offset: self.start_phys,
            file: self.file,
            line: self.start_line,
        }
    }

    #[inline]
    fn finish_span(&mut self) -> Span {
        if self.offset < self.next_edit_offset {
            Span::new(self.token_location(), self.offset - self.start_offset)
        } else {
            self.finish_span_slow()
        }
    }

    #[cold]
    fn finish_span_slow(&mut self) -> Span {
        let offset = self.offset;

        // Advance only through edits strictly inside the token so a splice immediately
        // after the token is not swallowed into its span.
        self.advance_edits_while(|e| e.logical_offset < offset);

        let phys_end = if offset == self.start_offset {
            self.start_phys
        } else {
            let edits = self.source.edits();
            let last_phys_len = if edits
                .get(self.edit_idx)
                .is_some_and(|e| e.logical_offset == offset && e.prev_was_trigraph)
            {
                3
            } else {
                1
            };
            (offset - 1) + self.phys_delta + last_phys_len
        };

        let span = Span::new(self.token_location(), phys_end - self.start_phys);
        self.sync_edits();
        span
    }

    #[inline]
    fn eat(&mut self, expected: u8) -> bool {
        if self.bytes.get(self.offset) == Some(&expected) {
            self.offset += 1;
            true
        } else {
            false
        }
    }

    #[inline]
    fn eat_or<T>(&mut self, expected: u8, matched: T, default: T) -> T {
        if self.eat(expected) { matched } else { default }
    }

    #[inline]
    fn eat_map<T>(&mut self, default: T, f: impl FnOnce(u8) -> Option<T>) -> T {
        if let Some(&b) = self.bytes.get(self.offset)
            && let Some(val) = f(b)
        {
            self.offset += 1;
            val
        } else {
            default
        }
    }

    pub fn next_token(&mut self) -> Option<PpToken> {
        let whitespace = self.skip_whitespace();
        self.lex(whitespace)
    }

    pub fn next_in_line(&mut self) -> Option<PpToken> {
        let whitespace = self.skip_horizontal_whitespace()?;
        self.lex(whitespace)
    }

    pub fn next_header_name(&mut self) -> Option<(HeaderKind, &'static [u8], Span)> {
        self.skip_horizontal_whitespace()?;

        let &first = self.bytes.get(self.offset)?;
        let (kind, term) = match first {
            b'"' => (HeaderKind::Quoted, b'"'),
            b'<' => (HeaderKind::Angled, b'>'),
            _ => return None,
        };

        self.mark_start();
        self.at_bol = false;

        let content_start = self.offset + 1;
        match memchr::memchr2(term, b'\n', &self.bytes[content_start..]) {
            Some(rel) if self.bytes[content_start + rel] == term => {
                let end = content_start + rel;
                self.offset = end + 1;
                let span = self.finish_span();
                Some((kind, &self.bytes[content_start..end], span))
            }
            rel => {
                self.offset = rel.map_or(self.bytes.len(), |rel| content_start + rel);
                emit_fatal!(
                    self.finish_span(),
                    "missing terminating `{}` character",
                    char::from(term)
                );
            }
        }
    }

    /// Skips tokens in an inactive `#if` branch until the next `#` at the start of a
    /// logical line, returning its `Span` (or `None` at EOF).
    pub fn skip_to_next_directive(&mut self) -> Option<Span> {
        loop {
            if self.at_bol {
                let Some(&b) = self.bytes.get(self.offset) else {
                    self.sync_edits();
                    return None;
                };
                match b {
                    b'\n' => {
                        self.offset += 1;
                        self.line += 1;
                    }
                    b' ' | b'\t' | b'\r' | 0x0b | 0x0c => self.offset += 1,
                    b'/' => match self.bytes.get(self.offset + 1) {
                        Some(&b'*') => {
                            self.mark_start();
                            self.offset += 2;
                            self.block_comment();
                        }
                        Some(&b'/') => {
                            self.offset += 2;
                            self.line_comment();
                        }
                        _ => self.at_bol = false,
                    },
                    b'#' => {
                        self.mark_start();
                        self.offset += 1;
                        self.at_bol = false;
                        // `##` at BOL is not a directive.
                        if !self.eat(b'#') {
                            return Some(self.finish_span());
                        }
                    }
                    _ => self.at_bol = false,
                }
            } else {
                self.skip_inactive_line()?;
            }
        }
    }

    pub fn skip_line(&mut self) {
        if !self.at_bol {
            self.skip_inactive_line();
            self.sync_edits();
        }
    }

    fn lex(&mut self, whitespace: Whitespace) -> Option<PpToken> {
        use crate::Punct::*;
        use PpTokenKind::*;

        let Some(&first) = self.bytes.get(self.offset) else {
            self.sync_edits();
            return None;
        };

        self.mark_start();
        self.offset += 1;
        self.at_bol = false;

        let punct = match first {
            b'(' => LParen,
            b')' => RParen,
            b'[' => LBracket,
            b']' => RBracket,
            b'{' => LBrace,
            b'}' => RBrace,
            b',' => Comma,
            b':' => Colon,
            b';' => Semicolon,
            b'?' => Question,
            b'~' => Tilde,

            b'!' => self.eat_or(b'=', BangEq, Bang),
            b'%' => self.eat_or(b'=', PercentEq, Percent),
            b'*' => self.eat_or(b'=', StarEq, Star),
            b'/' => self.eat_or(b'=', SlashEq, Slash),
            b'=' => self.eat_or(b'=', EqEq, Eq),
            b'^' => self.eat_or(b'=', CaretEq, Caret),

            b'&' => self.eat_map(Amp, |b| match b {
                b'&' => Some(AmpAmp),
                b'=' => Some(AmpEq),
                _ => None,
            }),
            b'|' => self.eat_map(Pipe, |b| match b {
                b'|' => Some(PipePipe),
                b'=' => Some(PipeEq),
                _ => None,
            }),
            b'+' => self.eat_map(Plus, |b| match b {
                b'+' => Some(PlusPlus),
                b'=' => Some(PlusEq),
                _ => None,
            }),
            b'-' => self.eat_map(Minus, |b| match b {
                b'-' => Some(MinusMinus),
                b'=' => Some(MinusEq),
                b'>' => Some(Arrow),
                _ => None,
            }),
            b'<' => match self.eat_map(Lt, |b| match b {
                b'<' => Some(Shl),
                b'=' => Some(Le),
                _ => None,
            }) {
                Shl if self.eat(b'=') => ShlEq,
                p => p,
            },
            b'>' => match self.eat_map(Gt, |b| match b {
                b'>' => Some(Shr),
                b'=' => Some(Ge),
                _ => None,
            }) {
                Shr if self.eat(b'=') => ShrEq,
                p => p,
            },
            b'.' => match self.bytes.get(self.offset) {
                Some(&b'.') if self.bytes.get(self.offset + 1) == Some(&b'.') => {
                    self.offset += 2;
                    Ellipsis
                }
                Some(b'0'..=b'9') => {
                    self.offset += 1;
                    let kind = self.number();
                    return Some(self.finish_token(kind, whitespace));
                }
                _ => Dot,
            },

            b'#' => {
                let kind = self.eat_or(b'#', DoublePound, Pound);
                return Some(self.finish_token(kind, whitespace));
            }
            b'0'..=b'9' => {
                let kind = self.number();
                return Some(self.finish_token(kind, whitespace));
            }
            b'\'' => {
                let kind = self.quoted(QuotedKind::Char);
                return Some(self.finish_token(kind, whitespace));
            }
            b'"' => {
                let kind = self.quoted(QuotedKind::String);
                return Some(self.finish_token(kind, whitespace));
            }
            b'L' => {
                let kind = match self.bytes.get(self.offset) {
                    Some(&b'\'') => {
                        self.offset += 1;
                        self.quoted(QuotedKind::WideChar)
                    }
                    Some(&b'"') => {
                        self.offset += 1;
                        self.quoted(QuotedKind::WideString)
                    }
                    _ => self.ident(),
                };
                return Some(self.finish_token(kind, whitespace));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let kind = self.ident();
                return Some(self.finish_token(kind, whitespace));
            }
            other => return Some(self.finish_token(Misc(other), whitespace)),
        };

        Some(self.finish_token(Punct(punct), whitespace))
    }

    fn finish_token(&mut self, kind: PpTokenKind, whitespace: Whitespace) -> PpToken {
        PpToken {
            kind,
            whitespace,
            span: self.finish_span(),
        }
    }

    fn skip_whitespace(&mut self) -> Whitespace {
        let mut ws = if self.at_bol {
            Whitespace::Newline
        } else {
            Whitespace::None
        };

        while let Some(&b) = self.bytes.get(self.offset) {
            match b {
                b'\n' => {
                    self.offset += 1;
                    self.line += 1;
                    ws = Whitespace::Newline;
                    self.at_bol = true;
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {
                    self.offset += 1;
                    ws |= Whitespace::Space;
                }
                b'/' => match self.bytes.get(self.offset + 1) {
                    Some(&b'*') => {
                        self.mark_start();
                        self.offset += 2;
                        self.block_comment();
                        ws |= Whitespace::Space;
                    }
                    Some(&b'/') => {
                        self.offset += 2;
                        self.line_comment();
                        ws |= Whitespace::Space;
                    }
                    _ => break,
                },
                _ => break,
            }
        }

        ws
    }

    fn skip_horizontal_whitespace(&mut self) -> Option<Whitespace> {
        if self.at_bol {
            return None;
        }

        let mut ws = Whitespace::None;
        while let Some(&b) = self.bytes.get(self.offset) {
            match b {
                b'\n' => {
                    // Sync edits belonging to this line before advancing past `\n` so
                    // `#line` does not lose a splice at the start of the following line.
                    self.sync_edits();
                    self.offset += 1;
                    self.line += 1;
                    self.at_bol = true;
                    return None;
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {
                    self.offset += 1;
                    ws = Whitespace::Space;
                }
                b'/' => match self.bytes.get(self.offset + 1) {
                    Some(&b'*') => {
                        self.mark_start();
                        self.offset += 2;
                        self.block_comment();
                        ws = Whitespace::Space;
                    }
                    Some(&b'/') => {
                        self.offset += 2;
                        self.line_comment();
                        ws = Whitespace::Space;
                    }
                    _ => return Some(ws),
                },
                _ => return Some(ws),
            }
        }

        self.sync_edits();
        None
    }

    fn block_comment(&mut self) {
        let open_span = self.finish_span();

        while let Some(rel) = memchr::memchr2(b'*', b'\n', &self.bytes[self.offset..]) {
            self.offset += rel;
            if self.bytes[self.offset] == b'\n' {
                self.offset += 1;
                self.line += 1;
            } else if self.bytes.get(self.offset + 1) == Some(&b'/') {
                self.offset += 2;
                return;
            } else {
                self.offset += 1;
            }
        }

        emit_fatal!(open_span, "unterminated block comment")
    }

    fn line_comment(&mut self) {
        match memchr::memchr(b'\n', &self.bytes[self.offset..]) {
            Some(rel) => self.offset += rel,
            None => self.offset = self.bytes.len(),
        }
    }

    fn ident(&mut self) -> PpTokenKind {
        let start = self.start_offset;
        let mut i = self.offset;
        while let Some(&b) = self.bytes.get(i)
            && (b.is_ascii_alphanumeric() || b == b'_')
        {
            i += 1;
        }

        self.offset = i;

        // SAFETY: we ensured that this slice is completely ascii
        let s = unsafe { str::from_utf8_unchecked(&self.bytes[start..i]) };
        PpTokenKind::Ident(Ident::intern_static(s))
    }

    fn number(&mut self) -> PpTokenKind {
        let start = self.start_offset;
        let mut i = self.offset;
        while let Some(&b) = self.bytes.get(i)
            && (b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'.')
                || (matches!(b, b'+' | b'-')
                    && matches!(self.bytes[i - 1], b'e' | b'E' | b'p' | b'P')))
        {
            i += 1;
        }

        self.offset = i;

        // SAFETY: we ensured that this slice is completely ascii
        let s = unsafe { str::from_utf8_unchecked(&self.bytes[start..i]) };
        PpTokenKind::Number(PpNumber::intern_static(s))
    }

    fn quoted(&mut self, kind: QuotedKind) -> PpTokenKind {
        let content = self.scan_quoted(kind);
        PpTokenKind::Quoted(kind, QuotedData::intern_static(content))
    }

    fn scan_quoted(&mut self, kind: QuotedKind) -> &'static [u8] {
        let term = kind.terminator();
        let content_start = self.offset;
        let mut i = content_start;

        while let Some(rel) = memchr::memchr3(term, b'\\', b'\n', &self.bytes[i..]) {
            i += rel;
            match self.bytes[i] {
                b if b == term => {
                    self.offset = i + 1;
                    return &self.bytes[content_start..i];
                }
                b'\\' => match self.bytes.get(i + 1) {
                    Some(&b'\n') => {
                        self.offset = i + 1;
                        emit_fatal!(self.finish_span(), "newline in {} literal", kind.desc());
                    }
                    Some(_) => i += 2,
                    None => break,
                },
                b'\n' => {
                    self.offset = i;
                    emit_fatal!(self.finish_span(), "newline in {} literal", kind.desc());
                }
                _ => unreachable!(),
            }
        }

        self.offset = self.bytes.len();
        emit_fatal!(self.finish_span(), "unterminated {} literal", kind.desc())
    }

    fn skip_inactive_line(&mut self) -> Option<()> {
        while let Some(&b) = self.bytes.get(self.offset) {
            match b {
                b'\n' => {
                    self.offset += 1;
                    self.line += 1;
                    self.at_bol = true;
                    return Some(());
                }
                b'/' => match self.bytes.get(self.offset + 1) {
                    Some(&b'*') => {
                        self.mark_start();
                        self.offset += 2;
                        self.block_comment();
                    }
                    Some(&b'/') => {
                        self.offset += 2;
                        self.line_comment();
                    }
                    _ => self.offset += 1,
                },
                b'"' | b'\'' => {
                    self.mark_start();
                    self.offset += 1;
                    let kind = if b == b'"' {
                        QuotedKind::String
                    } else {
                        QuotedKind::Char
                    };
                    self.scan_quoted(kind);
                }
                _ => self.offset += 1,
            }
        }
        self.sync_edits();
        None
    }
}

fn intern_filename(raw: &[u8]) -> QuotedData {
    if !raw.iter().any(|&b| matches!(b, b'\\' | b'"' | b'\n')) {
        return QuotedData::intern(raw);
    }

    let mut buf = Vec::with_capacity(raw.len() + 4);
    for &b in raw {
        match b {
            b'\\' => buf.extend_from_slice(b"\\\\"),
            b'"' => buf.extend_from_slice(b"\\\""),
            b'\n' => buf.extend_from_slice(b"\\n"),
            _ => buf.push(b),
        }
    }
    QuotedData::intern(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phase12_clean_is_zero_copy() {
        let (logical, edits) = preprocess_phase12(b"int x = 1;\n");
        assert!(logical.is_none());
        assert!(edits.is_empty());
    }

    #[test]
    fn phase12_splices_and_trigraphs() {
        // Basic splice (LF + CRLF) and trigraph splice `??/\n`.
        let (logical, edits) = preprocess_phase12(b"a\\\nb\\\r\nc??/\nd\n");
        assert_eq!(logical.as_deref(), Some(b"abcd\n".as_slice()));
        assert_eq!(edits.len(), 3);
        assert_eq!(
            (
                edits[0].logical_offset,
                edits[0].phys_delta,
                edits[0].line_delta
            ),
            (1, 2, 1)
        );
        assert_eq!(
            (
                edits[1].logical_offset,
                edits[1].phys_delta,
                edits[1].line_delta
            ),
            (2, 5, 2)
        );
        assert_eq!(
            (
                edits[2].logical_offset,
                edits[2].phys_delta,
                edits[2].line_delta
            ),
            (3, 9, 3)
        );

        // Adjacent trigraph + splice (`??=\\\n`) merges at logical_offset 1 while keeping prev_was_trigraph.
        let (logical, edits) = preprocess_phase12(b"??=\\\nx\n");
        assert_eq!(logical.as_deref(), Some(b"#x\n".as_slice()));
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].logical_offset, 1);
        assert_eq!(edits[0].phys_delta, 4);
        assert_eq!(edits[0].line_delta, 1);
        assert!(edits[0].prev_was_trigraph);

        // Splice before trigraph (`\\\n??=`) stays two distinct edits (offsets 0 and 1).
        let (logical, edits) = preprocess_phase12(b"\\\n??=\n");
        assert_eq!(logical.as_deref(), Some(b"#\n".as_slice()));
        assert_eq!(edits.len(), 2);
        assert!(!edits[0].prev_was_trigraph);
        assert!(edits[1].prev_was_trigraph);
    }

    fn lex_all(src: &[u8]) -> Vec<PpToken> {
        let mut lexer = Lexer::from_bytes(Path::new("test.c"), src.to_vec());
        let mut toks = Vec::new();
        while let Some(tok) = lexer.next_token() {
            toks.push(tok);
        }
        toks
    }

    #[test]
    fn intern_filename_escaping() {
        assert_eq!(intern_filename(b"a/b.c").as_bytes(), b"a/b.c");
        assert_eq!(intern_filename(b"a\\b\"c\nd").as_bytes(), br#"a\\b\"c\nd"#);
    }

    #[test]
    fn lexer_spans_comments_and_hex_floats() {
        // Spliced identifier `fo\\\no`, `//` comment with splice, hex float `0x1.fp-4`.
        let toks = lex_all(b"fo\\\no // skip \\\nstill comment\n0x1.fp-4\n");
        assert_eq!(toks.len(), 2);

        assert_eq!(toks[0].kind, PpTokenKind::Ident(Ident::intern("foo")));
        assert_eq!(
            (
                toks[0].span.start.offset,
                toks[0].span.len,
                toks[0].span.line()
            ),
            (0, 5, 1)
        );

        assert_eq!(
            toks[1].kind,
            PpTokenKind::Number(PpNumber::intern("0x1.fp-4"))
        );
        assert_eq!(toks[1].span.line(), 4);
        assert_eq!(toks[1].whitespace, Whitespace::Newline);
    }
}
