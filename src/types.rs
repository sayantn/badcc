use std::fmt::{Debug, Display};
use std::sync::LazyLock;

use fxhash::FxBuildHasher;
use indexmap::IndexSet;
use parking_lot::RwLock;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Ident(usize);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PpNumber(usize);

static INTERNER: LazyLock<RwLock<IndexSet<&'static str, FxBuildHasher>>> =
    LazyLock::new(|| RwLock::new(IndexSet::from_iter(PREINTERNED.iter().copied())));

fn intern_string(s: &str) -> usize {
    // fast path: check if already present
    if let Some(idx) = INTERNER.read().get_index_of(s) {
        return idx;
    }

    // obtain the exclusive lock
    let mut interner = INTERNER.write();

    // check again if present, possible in multithreaded scenarios
    if let Some(idx) = interner.get_index_of(s) {
        return idx;
    }

    let leaked = Box::leak(s.to_owned().into_boxed_str());
    let (idx, _) = interner.insert_full(leaked);
    idx
}

impl Ident {
    pub fn intern(s: &str) -> Self {
        Self(intern_string(s))
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.read()[self.0]
    }

    pub fn is_keyword(self) -> bool {
        // all 32 keywords are interned as the first entries in the interner
        matches!(self.0, 0..32)
    }
}

impl Debug for Ident {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Display for Ident {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl PpNumber {
    pub fn intern(s: &str) -> Self {
        Self(intern_string(s))
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.read()[self.0]
    }
}

impl Debug for PpNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Display for PpNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuotedData(usize);

static BYTE_INTERNER: LazyLock<RwLock<IndexSet<&'static [u8], FxBuildHasher>>> =
    LazyLock::new(RwLock::default);

fn intern_literal(s: &[u8]) -> usize {
    // fast path: check if already present
    if let Some(idx) = BYTE_INTERNER.read().get_index_of(s) {
        return idx;
    }

    // obtain the exclusive lock
    let mut interner = BYTE_INTERNER.write();

    // check again if present, possible in multithreaded scenarios
    if let Some(idx) = interner.get_index_of(s) {
        return idx;
    }

    let leaked = Box::leak(s.to_owned().into_boxed_slice());
    let (idx, _) = interner.insert_full(leaked);
    idx
}

impl QuotedData {
    pub fn intern(s: &[u8]) -> Self {
        Self(intern_literal(s))
    }

    pub fn as_bytes(self) -> &'static [u8] {
        BYTE_INTERNER.read()[self.0]
    }
}

impl Debug for QuotedData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "b\"{}\"", self.as_bytes().escape_ascii())
    }
}

macro_rules! preintern {
    ($($ty:ident { $($name:ident => $str:literal),* $(,)? })*) => {
        const PREINTERNED: &[&str] = &[$($($str,)*)*];
        preintern!(@groups 0usize, $($ty { $($name => $str),* })*);
    };
    (@groups $idx:expr,) => {};
    (@groups $idx:expr, $ty:ident { $($name:ident => $str:literal),* } $($rest:tt)*) => {
        impl $ty {
            preintern!(@consts $idx, $($name),*);
        }
        preintern!(@groups $idx + [$($str),*].len(), $($rest)*);
    };
    (@consts $idx:expr,) => {};
    (@consts $idx:expr, $head:ident $(, $tail:ident)*) => {
        pub const $head: Self = Self($idx);
        preintern!(@consts $idx + 1, $($tail),*);
    };
}

preintern! {
    Ident {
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

    PpNumber {
    // --- Common Preprocessing Numbers ---
        ZERO  => "0",
        ONE   => "1",
    }
}
