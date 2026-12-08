use std::cell::RefCell;
use std::fmt::{self, Debug, Display, Formatter};
use std::hash::Hash;
use std::marker::PhantomData;

use crate::FastIndexSet;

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
            quoted: FastIndexSet::from_iter(PREINTERNED_QUOTED.iter().copied()),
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
    ($($const_name:ident = $ty:ident ($wrapped:ty) { $($name:ident => $str:literal),* $(,)? })*) => {$(
        const $const_name: &[$wrapped] = &[$($str,)*];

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
    PREINTERNED_IDENTS = Ident(&str) {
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
        WARNING  => "warning",
        ERROR    => "error",
        PRAGMA   => "pragma",

        // --- Special Preprocessor Identifiers ---
        DEFINED  => "defined",
        ONCE     => "once",
        __LINE__ => "__LINE__",
        __FILE__ => "__FILE__",
        __DATE__ => "__DATE__",
        __TIME__ => "__TIME__",
        __STDC__ => "__STDC__",

        // --- Useful Later (Sema / Codegen) ---
        MAIN     => "main",
    }

    PREINTERNED_NUMBERS = PpNumber(&str) {
        ZERO  => "0",
        ONE   => "1",
    }

    PREINTERNED_QUOTED = QuotedData(&[u8]) {
        EMPTY => b"",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keywords_and_dedup() {
        assert!(Ident::AUTO.is_keyword());
        assert!(Ident::WHILE.is_keyword());
        assert!(!Ident::IFDEF.is_keyword());
        assert!(!Ident::MAIN.is_keyword());
        assert!(!Ident::intern("my_var").is_keyword());

        assert_eq!(Ident::intern("while"), Ident::WHILE);
        assert_eq!(Ident::intern("foo_bar"), Ident::intern_static("foo_bar"));
        assert_eq!(PpNumber::intern("0"), PpNumber::ZERO);
        assert_eq!(
            QuotedData::intern(b"abc"),
            QuotedData::intern_static(b"abc")
        );
    }
}
