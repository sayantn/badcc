#![warn(
    unreachable_pub,
    unused_macro_rules,
    unused_qualifications,
    clippy::cognitive_complexity,
    clippy::pedantic,
    clippy::allow_attributes,
    clippy::clone_on_ref_ptr,
    clippy::dbg_macro,
    clippy::infinite_loop,
    clippy::items_after_statements,
    clippy::lossy_float_literal,
    clippy::multiple_inherent_impl,
    clippy::needless_pass_by_ref_mut,
    clippy::redundant_clone,
    clippy::rest_pat_in_fully_bound_structs,
    clippy::undocumented_unsafe_blocks,
    clippy::use_self
)]
#![allow(
    clippy::enum_glob_use,
    clippy::missing_errors_doc,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    clippy::return_self_not_must_use,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::doc_markdown
)]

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
pub use lexer::Lexer;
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
        Location,
        Expansion,
        Span,
        PpToken,
        PpTokenKind,
        Lexer,
        Preprocessor,
    );
};
