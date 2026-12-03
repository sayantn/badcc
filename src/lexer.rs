use std::io;
use std::path::Path;

use crate::{
    HeaderKind, Hideset, Ident, Location, PpNumber, PpToken, PpTokenKind, Punct, QuotedData,
    QuotedKind, SourceFile, Span, Whitespace,
};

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

    source: SourceFile,
    offset: usize,
    start_offset: usize,

    file: QuotedData,
    line: usize,
    start_line: usize,

    at_bol: bool,

    scratch: Vec<u8>,
}

impl Lexer {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref();
        let source = SourceFile::open(path)?;
        let file = QuotedData::intern(path.as_os_str().as_encoded_bytes());
        Ok(Self::new(source, file))
    }

    pub fn new(source: SourceFile, file: QuotedData) -> Self {
        Self {
            bytes: source.bytes(),

            source,
            offset: 0,
            start_offset: 0,

            file,
            line: 1,
            start_line: 1,

            at_bol: true,

            scratch: Vec::new(),
        }
    }

    pub fn source(&self) -> SourceFile {
        self.source
    }

    pub fn line(&self) -> usize {
        self.line
    }

    pub fn set_line(&mut self, line: usize) {
        self.line = line;
    }

    pub fn file(&self) -> QuotedData {
        self.file
    }

    pub fn set_file(&mut self, file: QuotedData) {
        self.file = file;
    }

    fn token_location(&self) -> Location {
        Location {
            src: self.source,
            offset: self.start_offset,
            file: self.file,
            line: self.start_line,
        }
    }

    fn token_span(&self) -> Span {
        Span::new(self.token_location(), self.offset - self.start_offset)
    }

    /// Returns `(logical_byte, start_offset, end_offset, skipped_lines)`
    #[inline]
    fn read_at(&self, offset: usize) -> Option<(u8, usize, usize, usize)> {
        let &b = self.bytes.get(offset)?;
        if b != b'\\' && b != b'?' {
            return Some((b, offset, offset + 1, 0));
        }
        self.read_at_slow(offset)
    }

    #[cold]
    fn read_at_slow(&self, mut offset: usize) -> Option<(u8, usize, usize, usize)> {
        let mut lines = 0;
        loop {
            let &b = self.bytes.get(offset)?;
            // Physical line splice: '\\' + '\n' (or '\r\n')
            if b == b'\\' {
                if self.bytes.get(offset + 1) == Some(&b'\n') {
                    offset += 2;
                    lines += 1;
                    continue;
                }
                if self.bytes.get(offset + 1..offset + 3) == Some(b"\r\n") {
                    offset += 3;
                    lines += 1;
                    continue;
                }
                return Some((b'\\', offset, offset + 1, lines));
            }

            // Trigraphs
            if b == b'?'
                && self.bytes.get(offset + 1) == Some(&b'?')
                && let Some(&third) = self.bytes.get(offset + 2)
                && let Some(rep) = trigraph(third)
            {
                // Trigraph '??/' followed by a newline is a line splice
                if rep == b'\\' {
                    if self.bytes.get(offset + 3) == Some(&b'\n') {
                        offset += 4;
                        lines += 1;
                        continue;
                    }
                    if self.bytes.get(offset + 3..offset + 5) == Some(b"\r\n") {
                        offset += 5;
                        lines += 1;
                        continue;
                    }
                }
                return Some((rep, offset, offset + 3, lines));
            }

            return Some((b, offset, offset + 1, lines));
        }
    }

    #[inline]
    fn advance(&mut self, end: usize, skipped_lines: usize) {
        self.offset = end;
        self.line += skipped_lines;
    }

    /// Consumes the next logical byte if it equals `expected` (must not be `b'\n'`).
    #[inline]
    fn eat(&mut self, expected: u8) -> bool {
        self.eat_map(false, |b| (b == expected).then_some(true))
    }

    #[inline]
    fn eat_map<T>(&mut self, default: T, f: impl FnOnce(u8) -> Option<T>) -> T {
        if let Some((b, _, end, skipped)) = self.read_at(self.offset)
            && let Some(val) = f(b)
        {
            self.advance(end, skipped);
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

    pub fn next_header_name(&mut self) -> Option<(HeaderKind, QuotedData, Span)> {
        self.skip_horizontal_whitespace()?;

        let (first, start, end, skipped) = self.read_at(self.offset)?;
        let (kind, terminator) = match first {
            b'"' => (HeaderKind::Quoted, b'"'),
            b'<' => (HeaderKind::Angled, b'>'),
            _ => return None,
        };

        self.offset = end;
        self.start_offset = start;

        self.line += skipped;
        self.start_line = self.line;

        self.at_bol = false;

        self.scratch.clear();
        while let Some((next, _, end, skipped)) = self.read_at(self.offset) {
            if next == b'\n' {
                break;
            }
            self.advance(end, skipped);

            if next == terminator {
                return Some((kind, QuotedData::intern(&self.scratch), self.token_span()));
            }
            self.scratch.push(next);
        }

        self.token_span().emit_fatal(&format!(
            "missing terminating `{}` character",
            terminator as char
        ));
    }

    fn lex(&mut self, whitespace: Whitespace) -> Option<PpToken> {
        use PpTokenKind::{DoublePound, Misc, Pound};
        use Punct::*;

        let (first, start, end, skipped) = self.read_at(self.offset)?;

        self.offset = end;
        self.start_offset = start;

        self.line += skipped;
        self.start_line = self.line;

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

            b'!' => {
                if self.eat(b'=') {
                    BangEq
                } else {
                    Bang
                }
            }
            b'%' => {
                if self.eat(b'=') {
                    PercentEq
                } else {
                    Percent
                }
            }
            b'*' => {
                if self.eat(b'=') {
                    StarEq
                } else {
                    Star
                }
            }
            b'/' => {
                if self.eat(b'=') {
                    SlashEq
                } else {
                    Slash
                }
            }
            b'=' => {
                if self.eat(b'=') {
                    EqEq
                } else {
                    Eq
                }
            }
            b'^' => {
                if self.eat(b'=') {
                    CaretEq
                } else {
                    Caret
                }
            }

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
            b'.' => match self.read_at(self.offset) {
                Some((b'.', _, end, s1)) => {
                    if let Some((b'.', _, end, s2)) = self.read_at(end) {
                        self.advance(end, s1 + s2);
                        Ellipsis
                    } else {
                        Dot
                    }
                }
                Some((digit @ b'0'..=b'9', _, end, s)) => {
                    self.advance(end, s);
                    let kind = self.number(&[b'.', digit]);
                    return Some(self.finish_token(kind, whitespace));
                }
                _ => Dot,
            },

            b'#' => {
                let kind = if self.eat(b'#') { DoublePound } else { Pound };
                return Some(self.finish_token(kind, whitespace));
            }
            b'0'..=b'9' => {
                let kind = self.number(&[first]);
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
                let kind = match self.read_at(self.offset) {
                    Some((b'\'', _, end, s)) => {
                        self.advance(end, s);
                        self.quoted(QuotedKind::WideChar)
                    }
                    Some((b'"', _, end, s)) => {
                        self.advance(end, s);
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

        Some(self.finish_token(PpTokenKind::Punct(punct), whitespace))
    }

    fn finish_token(&self, kind: PpTokenKind, whitespace: Whitespace) -> PpToken {
        PpToken {
            kind,
            whitespace,
            hideset: Hideset::EMPTY,
            span: self.token_span(),
        }
    }

    fn skip_whitespace(&mut self) -> Whitespace {
        let mut ws = if self.at_bol {
            Whitespace::Newline
        } else {
            Whitespace::None
        };

        while let Some((b, start, end, skipped)) = self.read_at(self.offset) {
            match b {
                b'\n' => {
                    self.advance(end, skipped + 1);
                    ws = Whitespace::Newline;
                    self.at_bol = true;
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {
                    self.advance(end, skipped);
                    ws |= Whitespace::Space;
                }
                b'/' if let Some((b'*', _, end, skipped2)) = self.read_at(end) => {
                    self.start_offset = start;
                    self.start_line = self.line + skipped;
                    self.advance(end, skipped + skipped2);

                    self.block_comment();
                    ws |= Whitespace::Space;
                }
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
        while let Some((b, start, end, skipped)) = self.read_at(self.offset) {
            match b {
                b'\n' => {
                    self.advance(end, skipped + 1);
                    self.at_bol = true;
                    return None; // end of logical line
                }
                b' ' | b'\t' | b'\r' | 0x0b | 0x0c => {
                    self.advance(end, skipped);
                    ws = Whitespace::Space;
                }
                b'/' if let Some((b'*', _, end, skipped2)) = self.read_at(end) => {
                    self.start_offset = start;
                    self.start_line = self.line + skipped;
                    self.advance(end, skipped + skipped2);

                    self.block_comment();
                    ws = Whitespace::Space;
                }
                _ => return Some(ws),
            }
        }

        None // EOF
    }

    fn block_comment(&mut self) {
        // Trigraphs can never produce `*`, `/`, or `\n`, and every physical `\n`
        // increments `self.line` even inside a line splice. The only splice that
        // affects comment termination is `*\<newline>/`, which still starts at `*`.
        while let Some(rel) = memchr::memchr2(b'*', b'\n', &self.bytes[self.offset..]) {
            self.offset += rel;
            if self.bytes[self.offset] == b'\n' {
                self.offset += 1;
                self.line += 1;
                continue;
            }

            self.offset += 1;
            while let Some((next, _, end, skipped)) = self.read_at(self.offset) {
                match next {
                    b'/' => {
                        self.advance(end, skipped);
                        return;
                    }
                    b'*' => self.advance(end, skipped),
                    _ => break,
                }
            }
        }

        Span::new(self.token_location(), 2).emit_fatal("unterminated block comment")
    }

    fn ident(&mut self) -> PpTokenKind {
        let start = self.start_offset;
        let mut i = self.offset;
        while let Some(&b) = self.bytes.get(i) {
            if b.is_ascii_alphanumeric() || b == b'_' {
                i += 1;
            } else if b == b'\\' || (b == b'?' && self.bytes.get(i + 1) == Some(&b'?')) {
                self.scratch.clear();
                self.scratch.extend_from_slice(&self.bytes[start..i]);
                self.offset = i;
                return self.ident_slow();
            } else {
                break;
            }
        }

        self.offset = i;
        let s = str::from_utf8(&self.bytes[start..i]).unwrap();
        PpTokenKind::Ident(Ident::intern_static(s))
    }

    #[cold]
    fn ident_slow(&mut self) -> PpTokenKind {
        while let Some((next, _, end, skipped)) = self.read_at(self.offset)
            && (next.is_ascii_alphanumeric() || next == b'_')
        {
            self.advance(end, skipped);
            self.scratch.push(next);
        }

        let s = str::from_utf8(&self.scratch).unwrap();
        PpTokenKind::Ident(Ident::intern(s))
    }

    fn number(&mut self, prefix: &[u8]) -> PpTokenKind {
        // If a splice already occurred between `.` and the first digit, use the slow path.
        if self.offset - self.start_offset != prefix.len() {
            self.scratch.clear();
            self.scratch.extend_from_slice(prefix);
            return self.number_slow();
        }

        let start = self.start_offset;
        let mut i = self.offset;
        while let Some(&b) = self.bytes.get(i) {
            if b.is_ascii_alphanumeric()
                || matches!(b, b'_' | b'.')
                || (matches!(b, b'+' | b'-') && matches!(self.bytes[i - 1], b'e' | b'E'))
            {
                i += 1;
            } else if b == b'\\' || (b == b'?' && self.bytes.get(i + 1) == Some(&b'?')) {
                self.scratch.clear();
                self.scratch.extend_from_slice(&self.bytes[start..i]);
                self.offset = i;
                return self.number_slow();
            } else {
                break;
            }
        }

        self.offset = i;
        let s = str::from_utf8(&self.bytes[start..i]).unwrap();
        PpTokenKind::Number(PpNumber::intern_static(s))
    }

    #[cold]
    fn number_slow(&mut self) -> PpTokenKind {
        while let Some((next, _, end, skipped)) = self.read_at(self.offset)
            && (next.is_ascii_alphanumeric()
                || matches!(next, b'_' | b'.')
                || (matches!(next, b'+' | b'-')
                    && matches!(self.scratch.last(), Some(b'e' | b'E'))))
        {
            self.advance(end, skipped);
            self.scratch.push(next);
        }

        let s = str::from_utf8(&self.scratch).unwrap();
        PpTokenKind::Number(PpNumber::intern(s))
    }

    fn quoted(&mut self, kind: QuotedKind) -> PpTokenKind {
        let terminator = kind.terminator();
        let content_start = self.offset;
        let mut i = content_start;

        while let Some(&b) = self.bytes.get(i) {
            if b == terminator {
                self.offset = i + 1;
                return PpTokenKind::Quoted(
                    kind,
                    QuotedData::intern_static(&self.bytes[content_start..i]),
                );
            }
            if b == b'\n' {
                self.offset = i;
                self.token_span()
                    .emit_fatal(&format!("newline in {} literal", kind.desc()));
            }
            if b == b'\\' {
                // Keep ordinary escapes (`\"`, `\n`, `\t`, ...) on the fast path;
                // fall back only for line splices, `\\` (could precede a splice), or `\?`.
                if let Some(&next) = self.bytes.get(i + 1)
                    && !matches!(next, b'\n' | b'\r' | b'\\' | b'?')
                {
                    i += 2;
                    continue;
                }
                self.scratch.clear();
                self.scratch
                    .extend_from_slice(&self.bytes[content_start..i]);
                self.offset = i;
                return self.quoted_slow(kind);
            }
            if b == b'?' && self.bytes.get(i + 1) == Some(&b'?') {
                self.scratch.clear();
                self.scratch
                    .extend_from_slice(&self.bytes[content_start..i]);
                self.offset = i;
                return self.quoted_slow(kind);
            }
            i += 1;
        }

        self.offset = i;
        self.token_span()
            .emit_fatal(&format!("unterminated {} literal", kind.desc()))
    }

    #[cold]
    fn quoted_slow(&mut self, kind: QuotedKind) -> PpTokenKind {
        let terminator = kind.terminator();
        let mut escaped = false;

        while let Some((next, _, end, skipped)) = self.read_at(self.offset) {
            if next == b'\n' {
                self.token_span()
                    .emit_fatal(&format!("newline in {} literal", kind.desc()));
            }
            self.advance(end, skipped);

            if next == terminator && !escaped {
                return PpTokenKind::Quoted(kind, QuotedData::intern(&self.scratch));
            }
            escaped = !escaped && next == b'\\';
            self.scratch.push(next);
        }

        self.token_span()
            .emit_fatal(&format!("unterminated {} literal", kind.desc()))
    }

    /// Skips tokens in an inactive `#if` branch until the next `#` at the start of a
    /// logical line, returning its `Span` (or `None` at EOF).
    pub fn skip_to_next_directive(&mut self) -> Option<Span> {
        loop {
            if self.at_bol {
                let (b, start, end, skipped) = self.read_at(self.offset)?;
                match b {
                    b'\n' => self.advance(end, skipped + 1),
                    b' ' | b'\t' | b'\r' | 0x0b | 0x0c => self.advance(end, skipped),
                    b'/' if let Some((b'*', _, end2, skipped2)) = self.read_at(end) => {
                        self.start_offset = start;
                        self.start_line = self.line + skipped;
                        self.advance(end2, skipped + skipped2);
                        self.block_comment();
                    }
                    b'#' => {
                        self.start_offset = start;
                        self.start_line = self.line + skipped;
                        self.advance(end, skipped);
                        self.at_bol = false;
                        // `##` at BOL is not a directive.
                        if !self.eat(b'#') {
                            return Some(self.token_span());
                        }
                    }
                    _ => self.at_bol = false,
                }
            } else {
                self.skip_inactive_line()?;
            }
        }
    }

    fn skip_inactive_line(&mut self) -> Option<()> {
        loop {
            while let Some(&b) = self.bytes.get(self.offset) {
                if matches!(b, b'\n' | b'/' | b'"' | b'\'' | b'\\' | b'?') {
                    break;
                }
                self.offset += 1;
            }

            let (b, start, end, skipped) = self.read_at(self.offset)?;
            match b {
                b'\n' => {
                    self.advance(end, skipped + 1);
                    self.at_bol = true;
                    return Some(());
                }
                b'/' if let Some((b'*', _, end2, skipped2)) = self.read_at(end) => {
                    self.start_offset = start;
                    self.start_line = self.line + skipped;
                    self.advance(end2, skipped + skipped2);
                    self.block_comment();
                }
                b'"' | b'\'' => {
                    self.start_offset = start;
                    self.start_line = self.line + skipped;
                    self.advance(end, skipped);
                    let kind = if b == b'"' {
                        QuotedKind::String
                    } else {
                        QuotedKind::Char
                    };
                    self.skip_quoted(kind);
                }
                _ => self.advance(end, skipped),
            }
        }
    }

    fn skip_quoted(&mut self, kind: QuotedKind) {
        let terminator = kind.terminator();
        let mut escaped = false;

        while let Some((next, _, end, skipped)) = self.read_at(self.offset) {
            if next == b'\n' {
                self.token_span()
                    .emit_fatal(&format!("newline in {} literal", kind.desc()));
            }
            self.advance(end, skipped);

            if next == terminator && !escaped {
                return;
            }
            escaped = !escaped && next == b'\\';
        }

        self.token_span()
            .emit_fatal(&format!("unterminated {} literal", kind.desc()))
    }

    pub fn skip_line(&mut self) {
        if !self.at_bol {
            self.skip_inactive_line();
        }
    }
}
