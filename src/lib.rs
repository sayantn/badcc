// this has to be first because everything else uses the `emit_*` macros
#[macro_use]
mod span;

mod int;
mod intern;
mod literal;
pub mod preprocessor;
mod punct;
mod target;

pub use int::*;
pub use intern::*;
pub use punct::*;
pub use span::*;
pub use target::*;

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
    assert_not_send_sync!(Ident, PpNumber, QuotedData, SourceFile);
};
