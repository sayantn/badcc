use std::fmt::{self, Debug, Display, Formatter, Write as _};
use std::hash::Hash;
use std::mem;
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign};

use crate::{Ident, PpNumber, QuotedData, Span};

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum QuotedKind {
    Char,
    WideChar,
    String,
    WideString,
}

impl QuotedKind {
    pub const fn is_string(self) -> bool {
        matches!(self, Self::String | Self::WideString)
    }

    pub const fn is_char(self) -> bool {
        matches!(self, Self::Char | Self::WideChar)
    }

    pub const fn is_wide(self) -> bool {
        matches!(self, Self::WideChar | Self::WideString)
    }

    pub const fn terminator(self) -> u8 {
        if self.is_char() { b'\'' } else { b'"' }
    }

    pub const fn prefix(self) -> &'static [u8] {
        if self.is_wide() { b"L" } else { b"" }
    }

    pub const fn desc(self) -> &'static str {
        match self {
            Self::Char => "character",
            Self::WideChar => "wide character",
            Self::String => "string",
            Self::WideString => "wide string",
        }
    }
}

macro_rules! define_punct {
    ($($variant:ident => $str:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Punct {
            $($variant,)*
        }

        impl Punct {
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $str,)*
                }
            }
        }
    };
}

define_punct! {
    // Delimiters
    LParen    => "(",
    RParen    => ")",
    LBracket  => "[",
    RBracket  => "]",
    LBrace    => "{",
    RBrace    => "}",

    // Separators & member access
    Dot       => ".",
    Arrow     => "->",
    Ellipsis  => "...",
    Comma     => ",",
    Colon     => ":",
    Semicolon => ";",
    Question  => "?",

    // Arithmetic & bitwise
    Plus      => "+",
    Minus     => "-",
    Star      => "*",
    Slash     => "/",
    Percent   => "%",
    PlusPlus  => "++",
    MinusMinus => "--",
    Amp       => "&",
    Pipe      => "|",
    Caret     => "^",
    Tilde     => "~",
    Bang      => "!",
    Shl       => "<<",
    Shr       => ">>",

    // Logical & relational
    AmpAmp    => "&&",
    PipePipe  => "||",
    EqEq      => "==",
    BangEq    => "!=",
    Lt        => "<",
    Gt        => ">",
    Le        => "<=",
    Ge        => ">=",

    // Assignment
    Eq        => "=",
    PlusEq    => "+=",
    MinusEq   => "-=",
    StarEq    => "*=",
    SlashEq   => "/=",
    PercentEq => "%=",
    ShlEq     => "<<=",
    ShrEq     => ">>=",
    AmpEq     => "&=",
    CaretEq   => "^=",
    PipeEq    => "|=",
}

impl Display for Punct {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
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
                out.extend_from_slice(kind.prefix());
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
                if kind.is_wide() {
                    f.write_char('L')?;
                }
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
        !matches!(self, Self::None)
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
        let wide = PpTokenKind::Quoted(QuotedKind::WideString, QuotedData::intern(b"hi\\n"));
        wide.write_bytes(&mut buf);
        assert_eq!(buf, b"L\"hi\\n\"");
        assert_eq!(wide.to_string(), "L\"hi\\n\"");
        assert_eq!(PpTokenKind::Misc(0x01).to_string(), "\\x01");
    }
}
