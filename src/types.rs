use std::cell::RefCell;
use std::cmp::Ordering;
use std::fmt::{self, Debug, Display, Formatter, Write};
use std::hash::Hash;
use std::marker::PhantomData;
use std::ops::{BitAnd, BitAndAssign, BitOr, BitOrAssign, Index};
use std::{mem, slice};

use indexmap::IndexSet;

use crate::Span;

type FastIndexSet<T> = IndexSet<T, hashbrown::DefaultHashBuilder>;

struct Interner {
    idents: FastIndexSet<&'static str>,
    numbers: FastIndexSet<&'static str>,
    quoted: FastIndexSet<&'static [u8]>,
}

impl Interner {
    fn new() -> Self {
        Self {
            idents: FastIndexSet::from_iter(PREINTERNED_IDENTS.iter().copied()),
            numbers: FastIndexSet::from_iter(PREINTERNED_NUMBERS.iter().copied()),
            quoted: FastIndexSet::from_iter([b"".as_slice()]),
        }
    }

    fn intern_str(set: &mut FastIndexSet<&'static str>, s: &str) -> usize {
        if let Some(idx) = set.get_index_of(s) {
            return idx;
        }
        let leaked = Box::leak(s.to_string().into_boxed_str());
        let (idx, _) = set.insert_full(leaked);
        idx
    }

    fn intern_bytes(set: &mut FastIndexSet<&'static [u8]>, bytes: &[u8]) -> usize {
        if let Some(idx) = set.get_index_of(bytes) {
            return idx;
        }
        let leaked = Box::leak(bytes.to_vec().into_boxed_slice());
        let (idx, _) = set.insert_full(leaked);
        idx
    }

    fn intern<T: Hash + Eq>(set: &mut FastIndexSet<T>, s: T) -> usize {
        set.insert_full(s).0
    }
}

thread_local! {
    static INTERNER: RefCell<Interner> = RefCell::new(Interner::new());
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ident(usize, PhantomData<*const ()>);

impl Ident {
    pub fn intern(s: &str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_str(&mut i.idents, s));
        Self(idx, PhantomData)
    }

    pub fn intern_static(s: &'static str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.idents, s));
        Self(idx, PhantomData)
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.with_borrow(|i| i.idents[self.0])
    }

    pub fn is_keyword(self) -> bool {
        // all 32 keywords are interned as the first entries in the interner
        matches!(self.0, 0..32)
    }
}

impl Debug for Ident {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Display for Ident {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PpNumber(usize, PhantomData<*const ()>);

impl PpNumber {
    pub fn intern(s: &str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_str(&mut i.numbers, s));
        Self(idx, PhantomData)
    }

    pub fn intern_static(s: &'static str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.numbers, s));
        Self(idx, PhantomData)
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.with_borrow(|i| i.numbers[self.0])
    }
}

impl Debug for PpNumber {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Display for PpNumber {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuotedData(usize, PhantomData<*const ()>);

impl QuotedData {
    pub const EMPTY: Self = Self(0, PhantomData);

    pub fn intern(bytes: &[u8]) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_bytes(&mut i.quoted, bytes));
        Self(idx, PhantomData)
    }

    pub fn intern_static(bytes: &'static [u8]) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.quoted, bytes));
        Self(idx, PhantomData)
    }

    pub fn as_bytes(self) -> &'static [u8] {
        INTERNER.with_borrow(|i| i.quoted[self.0])
    }
}

impl Debug for QuotedData {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "b\"{}\"", self.as_bytes().escape_ascii())
    }
}

macro_rules! preintern {
    ($($const_name:ident = $ty:ident { $($name:ident => $str:literal),* $(,)? })*) => {$(
        const $const_name: &[&str] = &[$($str,)*];

        impl $ty {
            preintern!(@consts 0usize, $($name),*);
        }
    )*};
    (@consts $idx:expr,) => {};
    (@consts $idx:expr, $head:ident $(, $tail:ident)*) => {
        pub const $head: Self = Self($idx, PhantomData);
        preintern!(@consts $idx + 1, $($tail),*);
    };
}

preintern! {
    PREINTERNED_IDENTS = Ident {
        // --- C89 Keywords (indices 0..32) ---
        AUTO     => "auto",
        BREAK    => "break",
        CASE     => "case",
        CHAR     => "char",
        CONST    => "const",
        CONTINUE => "continue",
        DEFAULT  => "default",
        DO       => "do",
        DOUBLE   => "double",
        ELSE     => "else",     // also a directive
        ENUM     => "enum",
        EXTERN   => "extern",
        FLOAT    => "float",
        FOR      => "for",
        GOTO     => "goto",
        IF       => "if",       // also a directive
        INT      => "int",
        LONG     => "long",
        REGISTER => "register",
        RETURN   => "return",
        SHORT    => "short",
        SIGNED   => "signed",
        SIZEOF   => "sizeof",
        STATIC   => "static",
        STRUCT   => "struct",
        SWITCH   => "switch",
        TYPEDEF  => "typedef",
        UNION    => "union",
        UNSIGNED => "unsigned",
        VOID     => "void",
        VOLATILE => "volatile",
        WHILE    => "while",

        // --- Remaining Directives ---
        IFDEF    => "ifdef",
        IFNDEF   => "ifndef",
        ELIF     => "elif",
        ENDIF    => "endif",
        INCLUDE  => "include",
        DEFINE   => "define",
        UNDEF    => "undef",
        LINE     => "line",
        ERROR    => "error",
        PRAGMA   => "pragma",

        // --- Special Preprocessor Identifiers ---
        DEFINED  => "defined",
        __LINE__ => "__LINE__",
        __FILE__ => "__FILE__",
        __DATE__ => "__DATE__",
        __TIME__ => "__TIME__",
        __STDC__ => "__STDC__",

        // --- Useful Later (Sema / Codegen) ---
        MAIN     => "main",
    }

    PREINTERNED_NUMBERS = PpNumber {
    // --- Common Preprocessing Numbers ---
        ZERO  => "0",
        ONE   => "1",
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub enum QuotedKind {
    Char,
    WideChar,
    String,
    WideString,
}

impl QuotedKind {
    pub fn is_string(self) -> bool {
        matches!(self, Self::String | Self::WideString)
    }

    pub fn is_char(self) -> bool {
        matches!(self, Self::Char | Self::WideChar)
    }

    pub fn is_wide(self) -> bool {
        matches!(self, Self::WideChar | Self::WideString)
    }

    pub fn terminator(self) -> u8 {
        if self.is_char() { b'\'' } else { b'"' }
    }

    pub fn prefix(self) -> &'static [u8] {
        if self.is_wide() { b"L" } else { b"" }
    }

    pub fn desc(self) -> &'static str {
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
        let bytes = match &self {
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
            Self::Misc(byte) => slice::from_ref(byte),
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
                    f.write_str("L")?;
                }
                let term = kind.terminator() as char;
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
                    f.write_char(b as char)
                } else {
                    write!(f, "{}", b.escape_ascii())
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Hideset(usize);

impl Hideset {
    pub const EMPTY: Self = Self(0);

    pub fn is_empty(self) -> bool {
        self == Self::EMPTY
    }
}

#[derive(Debug)]
pub struct HidesetTable {
    sets: FastIndexSet<Box<[Ident]>>,
    scratch: Vec<Ident>,
}

impl Default for HidesetTable {
    fn default() -> Self {
        Self::new()
    }
}

impl Index<Hideset> for HidesetTable {
    type Output = [Ident];

    fn index(&self, index: Hideset) -> &Self::Output {
        &self.sets[index.0]
    }
}

impl HidesetTable {
    pub fn new() -> Self {
        let mut sets = IndexSet::default();
        sets.insert(Box::from([]));
        Self {
            sets,
            scratch: Vec::new(),
        }
    }

    pub fn contains(&self, hs: Hideset, ident: Ident) -> bool {
        self[hs].contains(&ident)
    }

    fn intern_scratch(&mut self) -> Hideset {
        if let Some(idx) = self.sets.get_index_of(self.scratch.as_slice()) {
            return Hideset(idx);
        }
        let (idx, _) = self.sets.insert_full(Box::from(self.scratch.as_slice()));
        Hideset(idx)
    }

    pub fn insert(&mut self, hs: Hideset, ident: Ident) -> Hideset {
        let slice = &self.sets[hs.0];
        let Err(idx) = slice.binary_search(&ident) else {
            return hs;
        };

        self.scratch.clear();
        self.scratch.extend_from_slice(&slice[..idx]);
        self.scratch.push(ident);
        self.scratch.extend_from_slice(&slice[idx..]);
        self.intern_scratch()
    }

    pub fn union(&mut self, a: Hideset, b: Hideset) -> Hideset {
        if a.is_empty() || a == b {
            return b;
        }
        if b.is_empty() {
            return a;
        }

        let lhs = &self.sets[a.0];
        let rhs = &self.sets[b.0];

        self.scratch.clear();
        let (mut i, mut j) = (0, 0);
        while i < lhs.len() && j < rhs.len() {
            match lhs[i].cmp(&rhs[j]) {
                Ordering::Less => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                }
                Ordering::Greater => {
                    self.scratch.push(rhs[j]);
                    j += 1;
                }
                Ordering::Equal => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        self.scratch.extend_from_slice(&lhs[i..]);
        self.scratch.extend_from_slice(&rhs[j..]);
        self.intern_scratch()
    }

    pub fn intersection(&mut self, a: Hideset, b: Hideset) -> Hideset {
        if a.is_empty() || b.is_empty() {
            return Hideset::EMPTY;
        }
        if a == b {
            return a;
        }

        let lhs = &self.sets[a.0];
        let rhs = &self.sets[b.0];

        self.scratch.clear();
        let (mut i, mut j) = (0, 0);
        while i < lhs.len() && j < rhs.len() {
            match lhs[i].cmp(&rhs[j]) {
                Ordering::Less => i += 1,
                Ordering::Greater => j += 1,
                Ordering::Equal => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        self.intern_scratch()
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
    pub hideset: Hideset,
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
