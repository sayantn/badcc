use std::fmt::{self, Debug, Display, Formatter, Write as _};
use std::hash::Hash;
use std::mem;
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

use crate::{Ident, PpNumber, Punct, QuotedData, Span};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuotedPrefix {
    None,
    Wide,
    Utf8,
    Utf16,
    Utf32,
}

impl QuotedPrefix {
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "" => Self::None,
            "L" => Self::Wide,
            "u8" => Self::Utf8,
            "u" => Self::Utf16,
            "U" => Self::Utf32,
            _ => return None,
        })
    }

    pub fn prefix(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Wide => "L",
            Self::Utf8 => "u8",
            Self::Utf16 => "u",
            Self::Utf32 => "U",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Wide => "wide",
            Self::Utf8 => "UTF-8",
            Self::Utf16 => "UTF-16",
            Self::Utf32 => "UTF-32",
        }
    }

    pub fn type_name(self) -> &'static str {
        match self {
            Self::None => "char",
            Self::Wide => "wchar_t",
            Self::Utf8 => "char8_t",
            Self::Utf16 => "char16_t",
            Self::Utf32 => "char32_t",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuotedDelim {
    Char,
    String,
}

impl QuotedDelim {
    pub fn terminator(self) -> u8 {
        match self {
            Self::Char => b'\'',
            Self::String => b'"',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuotedKind {
    pub prefix: QuotedPrefix,
    pub delim: QuotedDelim,
}

impl QuotedKind {
    pub const CHAR: Self = Self::new(QuotedPrefix::None, QuotedDelim::Char);
    pub const STRING: Self = Self::new(QuotedPrefix::None, QuotedDelim::String);

    pub const fn new(prefix: QuotedPrefix, delim: QuotedDelim) -> Self {
        Self { prefix, delim }
    }

    pub fn is_char(self) -> bool {
        self.delim == QuotedDelim::Char
    }

    pub fn is_string(self) -> bool {
        self.delim == QuotedDelim::String
    }

    pub fn terminator(self) -> u8 {
        self.delim.terminator()
    }
}

impl Display for QuotedKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let prefix = self.prefix.as_str();
        let name = match self.delim {
            QuotedDelim::Char => "character",
            QuotedDelim::String => "string",
        };
        write!(
            f,
            "{prefix}{}{name}",
            if prefix.is_empty() { "" } else { " " }
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PpTokenKind {
    Ident(Ident),
    Number(PpNumber),
    Quoted(QuotedKind, QuotedData),
    Punct(Punct),
    Pound,
    DoublePound,
    Misc(u8),
}

impl PpTokenKind {
    pub fn write_bytes(self, out: &mut Vec<u8>) {
        let bytes = match self {
            Self::Ident(ident) => ident.as_str().as_bytes(),
            Self::Number(number) => number.as_str().as_bytes(),
            Self::Quoted(kind, data) => {
                out.extend_from_slice(kind.prefix.prefix().as_bytes());
                out.push(kind.terminator());
                out.extend_from_slice(data.as_bytes());
                out.push(kind.terminator());
                return;
            }
            Self::Punct(punct) => punct.as_str().as_bytes(),
            Self::Pound => b"#",
            Self::DoublePound => b"##",
            Self::Misc(byte) => {
                out.push(byte);
                return;
            }
        };

        out.extend_from_slice(bytes);
    }
}

impl Display for PpTokenKind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match *self {
            Self::Ident(ident) => f.write_str(ident.as_str()),
            Self::Number(number) => f.write_str(number.as_str()),
            Self::Punct(punct) => f.write_str(punct.as_str()),
            Self::Pound => f.write_char('#'),
            Self::DoublePound => f.write_str("##"),
            Self::Quoted(kind, data) => {
                f.write_str(kind.prefix.prefix())?;
                let term = char::from(kind.terminator());
                f.write_char(term)?;
                for chunk in data.as_bytes().utf8_chunks() {
                    f.write_str(chunk.valid())?;
                    if !chunk.invalid().is_empty() {
                        f.write_char('\u{FFFD}')?;
                    }
                }
                f.write_char(term)
            }
            Self::Misc(b) => {
                if b.is_ascii_graphic() {
                    f.write_char(char::from(b))
                } else {
                    write!(f, "{}", b.escape_ascii())
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Whitespace {
    None,
    Space,
    Newline,
}

impl Whitespace {
    pub fn is_space(self) -> bool {
        self != Self::None
    }

    pub fn take(&mut self) -> Self {
        mem::replace(self, Self::None)
    }
}

impl BitOr for Whitespace {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.max(rhs)
    }
}

impl BitOrAssign for Whitespace {
    fn bitor_assign(&mut self, rhs: Self) {
        *self = *self | rhs;
    }
}

impl BitAnd for Whitespace {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        self.min(rhs)
    }
}

impl BitAndAssign for Whitespace {
    fn bitand_assign(&mut self, rhs: Self) {
        *self = *self & rhs;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PpToken {
    pub kind: PpTokenKind,
    pub whitespace: Whitespace,
    pub span: Span,
}

impl Display for PpToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.kind, f)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderKind {
    Quoted,
    Angled,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whitespace_lattice_and_take() {
        let mut ws = Whitespace::None;
        ws |= Whitespace::Space;
        assert_eq!(ws, Whitespace::Space);
        ws |= Whitespace::Newline;
        assert_eq!(ws, Whitespace::Newline);
        assert_eq!(ws & Whitespace::Space, Whitespace::Space);
        assert_eq!(ws.take(), Whitespace::Newline);
        assert_eq!(ws, Whitespace::None);
    }

    #[test]
    fn write_bytes_and_display() {
        let mut buf = Vec::new();
        let wide = PpTokenKind::Quoted(
            QuotedKind::new(QuotedPrefix::Wide, QuotedDelim::String),
            QuotedData::intern(b"hi\\n"),
        );
        wide.write_bytes(&mut buf);
        assert_eq!(buf, b"L\"hi\\n\"");
        assert_eq!(wide.to_string(), "L\"hi\\n\"");
        assert_eq!(PpTokenKind::Misc(0x01).to_string(), "\\x01");
    }
}
