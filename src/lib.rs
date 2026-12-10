// this has to be first because everything else uses the `emit_*` macros
#[macro_use]
mod span;

mod int;
mod intern;
mod lexer;
mod preprocessor;
mod target;
mod token;

pub use int::*;
pub use intern::*;
pub use lexer::*;
pub use preprocessor::*;
pub use span::*;
pub use target::*;
pub use token::*;

type FastIndexSet<T> = indexmap::IndexSet<T, hashbrown::DefaultHashBuilder>;

#[cfg(test)]
const _: () = {
    trait NotSendSync<A> {
        const OK: () = ();
    }
    impl<T: ?Sized> NotSendSync<()> for T {}
    impl<T: ?Sized + Send> NotSendSync<[(); 1]> for T {}
    impl<T: ?Sized + Sync> NotSendSync<[(); 2]> for T {}

    macro_rules! assert_not_send_sync {
        ($($ty:ty),* $(,)?) => {
            $(let _ = <$ty as NotSendSync<_>>::OK;)*
        };
    }

    // if any is Send/Sync then more than one impl matches and it errors out
    assert_not_send_sync!(
        Ident,
        PpNumber,
        QuotedData,
        SourceFile,
        SourceInstance,
        Expansion,
        Span,
        PpToken,
        PpTokenKind,
        Lexer,
        Preprocessor,
    );
};
