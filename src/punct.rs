use std::fmt::{self, Display, Formatter};

macro_rules! define_punct {
    ($($variant:ident => $str:literal),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum Punct {
            $($variant,)*
        }

        impl Punct {
            pub fn as_str(self) -> &'static str {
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
