use std::cell::RefCell;
use std::fmt::{self, Debug, Display, Formatter};
use std::hash::Hash;
use std::marker::PhantomData;
use std::num::NonZeroU32;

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

    fn to_id(idx: usize) -> NonZeroU32 {
        let raw = u32::try_from(idx + 1).expect("interner overflow");
        NonZeroU32::new(raw).unwrap()
    }

    fn intern_ref<T: ?Sized + Hash + Eq>(set: &mut FastIndexSet<&'static T>, s: &T) -> NonZeroU32
    where
        Box<T>: for<'a> From<&'a T>,
    {
        let idx = set.get_index_of(s).unwrap_or_else(|| {
            let leaked = Box::leak(Box::from(s));
            set.insert_full(leaked).0
        });
        Self::to_id(idx)
    }

    fn intern<T: Hash + Eq>(set: &mut FastIndexSet<T>, s: T) -> NonZeroU32 {
        Self::to_id(set.insert_full(s).0)
    }

    fn get<T: Copy>(set: &FastIndexSet<T>, idx: NonZeroU32) -> T {
        set[(idx.get() - 1) as usize]
    }
}

thread_local! {
    static INTERNER: RefCell<Interner> = RefCell::new(Interner::new());
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Ident(NonZeroU32, PhantomData<*const ()>);

impl Ident {
    pub fn intern(s: &str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_ref(&mut i.idents, s));
        Self(idx, PhantomData)
    }

    pub fn intern_static(s: &'static str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.idents, s));
        Self(idx, PhantomData)
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.with_borrow(|i| Interner::get(&i.idents, self.0))
    }

    pub fn is_keyword(self) -> bool {
        // all keywords are interned as the first entries in the interner
        self <= Self::WHILE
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
pub struct PpNumber(NonZeroU32, PhantomData<*const ()>);

impl PpNumber {
    pub fn intern(s: &str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_ref(&mut i.numbers, s));
        Self(idx, PhantomData)
    }

    pub fn intern_static(s: &'static str) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.numbers, s));
        Self(idx, PhantomData)
    }

    pub fn as_str(self) -> &'static str {
        INTERNER.with_borrow(|i| Interner::get(&i.numbers, self.0))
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
pub struct QuotedData(NonZeroU32, PhantomData<*const ()>);

impl QuotedData {
    pub fn intern(bytes: &[u8]) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern_ref(&mut i.quoted, bytes));
        Self(idx, PhantomData)
    }

    pub fn intern_static(bytes: &'static [u8]) -> Self {
        let idx = INTERNER.with_borrow_mut(|i| Interner::intern(&mut i.quoted, bytes));
        Self(idx, PhantomData)
    }

    pub fn as_bytes(self) -> &'static [u8] {
        INTERNER.with_borrow(|i| Interner::get(&i.quoted, self.0))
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
            preintern!(@consts 1u32, $($name),*);
        }
    )*};
    (@consts $idx:expr,) => {};
    (@consts $idx:expr, $head:ident $(, $tail:ident)*) => {
        pub const $head: Self = Self(NonZeroU32::new($idx).unwrap(), PhantomData);
        preintern!(@consts $idx + 1, $($tail),*);
    };
}

preintern! {
    PREINTERNED_IDENTS = Ident(&str) {
        // --- C89 Keywords (indices 1..=32) ---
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
        FALSE    => "false",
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
        TRUE     => "true",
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
        ELIFDEF  => "elifdef",
        ELIFNDEF => "elifndef",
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
        __STDC_UTF_16__   => "__STDC_UTF_16__",
        __STDC_UTF_32__   => "__STDC_UTF_32__",
        __VA_ARGS__       => "__VA_ARGS__",
        __COUNTER__       => "__COUNTER__",
        __INCLUDE_LEVEL__ => "__INCLUDE_LEVEL__",
        __HAS_INCLUDE     => "__has_include",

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
