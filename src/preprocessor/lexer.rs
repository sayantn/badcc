use std::path::Path;
use std::{hint, io};

use super::{HeaderKind, PpToken, PpTokenKind, QuotedDelim, QuotedKind, QuotedPrefix, Whitespace};
use crate::{Edit, Ident, PpNumber, QuotedData, SourceInstance, Span};

pub(crate) fn preprocess_phase12(raw: &[u8]) -> (Option<Box<[u8]>>, Box<[Edit]>) {
    let mut logical = Vec::new();
    let mut edits = Vec::<Edit>::new();
    let mut copy_from = 0;
    let mut i = 0;
    let mut phys_delta = 0;

    while let Some(rel) = memchr::memchr2(b'\\', b'?', &raw[i..]) {
        i += rel;
        let Some((consumed, replacement)) = match_phase12_edit(raw, i) else {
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

        let logical_offset = logical.len();
        if let Some(last) = edits.last_mut()
            && last.logical_offset == logical_offset
        {
            last.phys_delta = phys_delta;
        } else {
            edits.push(Edit {
                logical_offset,
                phys_delta,
                prev_was_trigraph: is_trigraph,
            });
        }

        i += consumed;
        copy_from = i;
    }

    if edits.is_empty() {
        return (None, Box::default());
    }

    log::debug!("phase 1/2: {} edit(s)", edits.len());

    logical.extend_from_slice(&raw[copy_from..]);
    (Some(logical.into_boxed_slice()), edits.into_boxed_slice())
}

fn match_phase12_edit(raw: &[u8], i: usize) -> Option<(usize, Option<u8>)> {
    match raw[i] {
        b'\\' => match_newline(raw, i + 1).map(|nl| (1 + nl, None)),
        b'?' => {
            if raw.get(i + 1) != Some(&b'?') {
                return None;
            }
            let rep = trigraph(*raw.get(i + 2)?)?;
            if rep == b'\\'
                && let Some(nl) = match_newline(raw, i + 3)
            {
                Some((3 + nl, None))
            } else {
                Some((3, Some(rep)))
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

    source: SourceInstance,
    offset: usize,
    start_offset: usize,
    start_phys: usize,

    phys_delta: usize,
    edit_idx: usize,
    next_edit_offset: usize,

    at_bol: bool,
}

impl Lexer {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        Ok(Self::new(SourceInstance::open(path)?))
    }

    pub fn from_bytes(path: impl AsRef<Path>, bytes: Vec<u8>) -> Self {
        Self::new(SourceInstance::from_bytes(path, bytes))
    }

    fn new(source: SourceInstance) -> Self {
        let data = source.file();

        let next_edit_offset = data
            .edits()
            .first()
            .map_or(usize::MAX, |e| e.logical_offset);

        Self {
            bytes: data.logical_bytes(),
            source,
            offset: 0,
            start_offset: 0,
            start_phys: 0,
            phys_delta: 0,
            edit_idx: 0,
            next_edit_offset,
            at_bol: true,
        }
    }

    pub fn source(&self) -> SourceInstance {
        self.source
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
        let edits = self.source.file().edits();

        while let Some(&edit) = edits.get(self.edit_idx)
            && pred(edit)
        {
            self.phys_delta = edit.phys_delta;
            self.edit_idx += 1;
        }

        self.next_edit_offset = edits
            .get(self.edit_idx)
            .map_or(usize::MAX, |e| e.logical_offset);
    }

    #[inline]
    fn mark_start(&mut self) {
        self.sync_edits();
        self.start_offset = self.offset;
        self.start_phys = self.offset + self.phys_delta;
    }

    fn token_span(&self, phys_end: usize) -> Span {
        Span::new(self.source, self.start_phys, phys_end - self.start_phys)
    }

    #[inline]
    fn finish_span(&mut self) -> Span {
        if self.offset < self.next_edit_offset {
            self.token_span(self.offset + self.phys_delta)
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
            let edits = self.source.file().edits();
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

        let span = self.token_span(phys_end);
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

    pub(super) fn last_line_end_phys(&mut self) -> usize {
        if self.at_bol && self.offset > 0 && self.bytes[self.offset - 1] == b'\n' {
            let nl = self.offset - 1;
            self.advance_edits_while(|e| e.logical_offset <= nl);
            nl + self.phys_delta
        } else {
            debug_assert_eq!(self.offset, self.bytes.len());
            self.source.file().bytes().len() - 1
        }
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
                let &b = self.bytes.get(self.offset)?;
                match b {
                    b' ' | b'\t' | b'\r' | 0x0b | 0x0c | b'\n' => self.offset += 1,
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
        }
    }

    fn lex(&mut self, whitespace: Whitespace) -> Option<PpToken> {
        use crate::Punct::*;
        use PpTokenKind::*;

        let &first = self.bytes.get(self.offset)?;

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
                let kind = self.quoted(QuotedKind::CHAR);
                return Some(self.finish_token(kind, whitespace));
            }
            b'"' => {
                let kind = self.quoted(QuotedKind::STRING);
                return Some(self.finish_token(kind, whitespace));
            }
            b'L' | b'U' => {
                let prefix = if first == b'L' {
                    QuotedPrefix::Wide
                } else {
                    QuotedPrefix::Utf32
                };
                let kind = self.prefixed_quoted_or_ident(prefix);
                return Some(self.finish_token(kind, whitespace));
            }
            b'u' => {
                let prefix = if self.bytes.get(self.offset) == Some(&b'8') {
                    self.offset += 1;
                    QuotedPrefix::Utf8
                } else {
                    QuotedPrefix::Utf16
                };
                let kind = self.prefixed_quoted_or_ident(prefix);
                return Some(self.finish_token(kind, whitespace));
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let kind = self.ident();
                return Some(self.finish_token(kind, whitespace));
            }
            other => {
                if !other.is_ascii() {
                    hint::cold_path();
                    if let Some(ch) = decode_utf8_char(&self.bytes[self.start_offset..])
                        && unicode_ident::is_xid_start(ch)
                    {
                        self.offset = self.start_offset + ch.len_utf8();
                        let kind = self.ident();
                        return Some(self.finish_token(kind, whitespace));
                    }
                }
                return Some(self.finish_token(Misc(other), whitespace));
            }
        };

        Some(self.finish_token(Punct(punct), whitespace))
    }

    fn prefixed_quoted_or_ident(&mut self, prefix: QuotedPrefix) -> PpTokenKind {
        match self.bytes.get(self.offset) {
            Some(&b'\'') => {
                self.offset += 1;
                self.quoted(QuotedKind::new(prefix, QuotedDelim::Char))
            }
            Some(&b'"') => {
                self.offset += 1;
                self.quoted(QuotedKind::new(prefix, QuotedDelim::String))
            }
            _ => self.ident(),
        }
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
                    self.offset += 1;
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

        None
    }

    fn block_comment(&mut self) {
        let open_span = self.finish_span();

        while let Some(rel) = memchr::memchr(b'*', &self.bytes[self.offset..]) {
            self.offset += rel + 1;
            if self.eat(b'/') {
                return;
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
        self.scan_ident();

        // SAFETY: start..self.offset consists solely of ASCII and decoded valid UTF-8 characters.
        let s = unsafe { str::from_utf8_unchecked(&self.bytes[start..self.offset]) };
        PpTokenKind::Ident(Ident::intern_static(s))
    }

    fn scan_ident(&mut self) {
        let mut i = self.offset;
        while let Some(len) = xid_continue_len(&self.bytes[i..]) {
            i += len;
        }

        self.offset = i;
    }

    fn number(&mut self) -> PpTokenKind {
        let start = self.start_offset;
        self.scan_number();

        // SAFETY: start..self.offset consists solely of ASCII and decoded valid UTF-8 characters.
        let s = unsafe { str::from_utf8_unchecked(&self.bytes[start..self.offset]) };
        PpTokenKind::Number(PpNumber::intern_static(s))
    }

    fn scan_number(&mut self) {
        let mut i = self.offset;
        while let Some(&b) = self.bytes.get(i) {
            match b {
                b'e' | b'E' | b'p' | b'P' => {
                    i += 1;
                    if matches!(self.bytes.get(i), Some(b'+' | b'-')) {
                        i += 1;
                    }
                }
                b'\''
                    if self
                        .bytes
                        .get(i + 1)
                        .is_some_and(|&n| n.is_ascii_alphanumeric() || n == b'_') =>
                {
                    i += 2;
                }
                b'.' => i += 1,
                _ => {
                    let Some(len) = xid_continue_len(&self.bytes[i..]) else {
                        break;
                    };
                    i += len;
                }
            }
        }
        self.offset = i;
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
                        emit_err!(self.finish_span(), "newline in {kind} literal");
                        return &self.bytes[content_start..i];
                    }
                    Some(_) => i += 2,
                    None => break,
                },
                b'\n' => {
                    self.offset = i;
                    emit_err!(self.finish_span(), "newline in {kind} literal");
                    return &self.bytes[content_start..i];
                }
                _ => unreachable!(),
            }
        }

        self.offset = self.bytes.len();
        emit_fatal!(self.finish_span(), "unterminated {kind} literal")
    }

    fn skip_inactive_line(&mut self) -> Option<()> {
        while let Some(&b) = self.bytes.get(self.offset) {
            match b {
                b'\n' => {
                    self.offset += 1;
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
                        QuotedKind::STRING
                    } else {
                        QuotedKind::CHAR
                    };
                    self.scan_quoted(kind);
                }
                b'0'..=b'9' => {
                    self.offset += 1;
                    self.scan_number();
                }
                b'.' if self
                    .bytes
                    .get(self.offset + 1)
                    .is_some_and(u8::is_ascii_digit) =>
                {
                    self.offset += 2;
                    self.scan_number();
                }
                b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                    self.offset += 1;
                    self.scan_ident();
                }
                other if !other.is_ascii() => {
                    hint::cold_path();
                    if let Some(ch) = decode_utf8_char(&self.bytes[self.offset..])
                        && unicode_ident::is_xid_start(ch)
                    {
                        self.offset += ch.len_utf8();
                        self.scan_ident();
                    } else {
                        self.offset += 1;
                    }
                }
                _ => self.offset += 1,
            }
        }
        None
    }
}

fn decode_utf8_char(bytes: &[u8]) -> Option<char> {
    let prefix = &bytes[..bytes.len().min(4)];
    prefix.utf8_chunks().next()?.valid().chars().next()
}

fn xid_continue_len(bytes: &[u8]) -> Option<usize> {
    let &b = bytes.first()?;
    if b.is_ascii() {
        (b.is_ascii_alphanumeric() || b == b'_').then_some(1)
    } else {
        hint::cold_path();
        decode_utf8_char(bytes)
            .filter(|&ch| unicode_ident::is_xid_continue(ch))
            .map(char::len_utf8)
    }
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
        assert_eq!((edits[0].logical_offset, edits[0].phys_delta), (1, 2));
        assert_eq!((edits[1].logical_offset, edits[1].phys_delta), (2, 5));
        assert_eq!((edits[2].logical_offset, edits[2].phys_delta), (3, 9));

        // Adjacent trigraph + splice (`??=\\\n`) merges at logical_offset 1 while keeping prev_was_trigraph.
        let (logical, edits) = preprocess_phase12(b"??=\\\nx\n");
        assert_eq!(logical.as_deref(), Some(b"#x\n".as_slice()));
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].logical_offset, 1);
        assert_eq!(edits[0].phys_delta, 4);
        assert!(edits[0].prev_was_trigraph);

        // Splice before trigraph (`\\\n??=`) stays two distinct edits (offsets 0 and 1).
        let (logical, edits) = preprocess_phase12(b"\\\n??=\n");
        assert_eq!(logical.as_deref(), Some(b"#\n".as_slice()));
        assert_eq!(edits.len(), 2);
        assert!(!edits[0].prev_was_trigraph);
        assert!(edits[1].prev_was_trigraph);
    }

    fn lex_all(src: &[u8]) -> Vec<PpToken> {
        let mut lexer = Lexer::from_bytes("test.c", src.to_vec());
        let mut toks = Vec::new();
        while let Some(tok) = lexer.next_token() {
            toks.push(tok);
        }
        toks
    }

    #[test]
    fn lexer_spans_comments_and_hex_floats() {
        // Spliced identifier `fo\\\no`, `//` comment with splice, hex float `0x1.fp-4`.
        let toks = lex_all(b"fo\\\no // skip \\\nstill comment\n0x1.fp-4\n");
        assert_eq!(toks.len(), 2);

        assert_eq!(toks[0].kind, PpTokenKind::Ident(Ident::intern("foo")));
        assert_eq!(
            (
                toks[0].span.offset(),
                toks[0].span.len(),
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

    #[test]
    fn newline_in_quoted_recovers() {
        let mut lex = Lexer::from_bytes("t.c", b"\"abc\nint\n".to_vec());
        let first = lex.next_token().unwrap();
        assert!(matches!(
            first.kind,
            PpTokenKind::Quoted(QuotedKind::STRING, _)
        ));

        let second = lex.next_token().unwrap();
        assert_eq!(second.kind, PpTokenKind::Ident(Ident::intern("int")));
        assert_eq!(second.whitespace, Whitespace::Newline);
    }

    #[test]
    fn unicode_idents_and_pp_numbers() {
        let toks = lex_all("α café 日本語 Lα u8β 123é caf\\\né €\n".as_bytes());
        let kinds: Vec<_> = toks.iter().map(|t| t.kind).collect();
        let id = |s| PpTokenKind::Ident(Ident::intern(s));

        assert_eq!(
            kinds,
            [
                id("α"),
                id("café"),
                id("日本語"),
                id("Lα"),
                id("u8β"),
                PpTokenKind::Number(PpNumber::intern("123é")),
                id("café"),
                // `€` (U+20AC) is not XID_Start -> 3 raw UTF-8 `Misc` bytes.
                PpTokenKind::Misc(0xE2),
                PpTokenKind::Misc(0x82),
                PpTokenKind::Misc(0xAC),
            ]
        );
        // `caf\\\né` = 3 + 2 (splice) + 2 (`é`) = 7 physical bytes.
        assert_eq!(toks[6].span.len(), 7);

        // Combining mark (U+0301): XID_Continue only, not XID_Start.
        let comb = lex_all("e\u{0301} \u{0301}\n".as_bytes());
        assert_eq!(comb[0].kind, id("e\u{0301}"));
        assert_eq!(comb[1].kind, PpTokenKind::Misc(0xCC));
        assert_eq!(comb[2].kind, PpTokenKind::Misc(0x81));

        // Invalid UTF-8 falls back to `Misc`.
        let bad = lex_all(b"\xff\n");
        assert_eq!(bad.len(), 1);
        assert_eq!(bad[0].kind, PpTokenKind::Misc(0xFF));
    }

    #[test]
    fn digit_separators_and_inactive_skip() {
        let num = |s| PpTokenKind::Number(PpNumber::intern(s));
        let chr = |b: &[u8]| PpTokenKind::Quoted(QuotedKind::CHAR, QuotedData::intern(b));

        // Valid C23 pp-numbers with digit separators (including `1e+'1`, which is a
        // valid pp-number even though it fails literal parsing later).
        let toks = lex_all(
            b"1'000'000 0xDEAD'BEEF 0b1010'0101 0'777 .5'0 1'234.5'6e+1'0 0x1'ep+2 1e+'1\n",
        );
        let kinds: Vec<_> = toks.iter().map(|t| t.kind).collect();
        assert_eq!(
            kinds,
            [
                num("1'000'000"),
                num("0xDEAD'BEEF"),
                num("0b1010'0101"),
                num("0'777"),
                num(".5'0"),
                num("1'234.5'6e+1'0"),
                num("0x1'ep+2"),
                num("1e+'1"),
            ]
        );

        // `'` only joins with ASCII [0-9a-zA-Z_]; `'e` does not trigger `e sign`.
        let split = lex_all("1'e+1 0x1'e+2 1'+'2 1''2 1'é'\n".as_bytes());
        let split_kinds: Vec<_> = split.iter().map(|t| t.kind).collect();
        assert_eq!(
            split_kinds,
            [
                num("1'e"),
                PpTokenKind::Punct(crate::Punct::Plus),
                num("1"),
                num("0x1'e"),
                PpTokenKind::Punct(crate::Punct::Plus),
                num("2"),
                num("1"),
                chr(b"+"),
                num("2"),
                num("1"),
                chr(b""),
                num("2"),
                num("1"),
                chr("é".as_bytes()),
            ]
        );

        // Inactive-branch skipping must not confuse digit separators or ident-adjacent
        // char literals with unterminated quotes (both at BOL and mid-line).
        let src = "1'000\n.5'0 u8'a' x1'a' α1'a'\n#endif\n".as_bytes();
        let mut lex = Lexer::from_bytes("inactive.c", src.to_vec());
        let (hash, had_err) = crate::check_errors(|| lex.skip_to_next_directive());
        assert!(!had_err);
        assert_eq!(hash.unwrap().line(), 3);
        assert_eq!(
            lex.next_in_line().unwrap().kind,
            PpTokenKind::Ident(Ident::intern("endif"))
        );
    }
}
