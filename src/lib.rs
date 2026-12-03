#![warn(
    unreachable_pub,
    unused_macro_rules,
    unused_qualifications,
    clippy::arbitrary_source_item_ordering,
    clippy::pedantic,
    clippy::allow_attributes,
    clippy::clone_on_ref_ptr,
    clippy::dbg_macro,
    clippy::infinite_loop,
    clippy::lossy_float_literal,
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
    clippy::too_many_lines
)]

mod lexer;
mod preprocessor;
mod span;
mod types;

pub use lexer::*;
pub use preprocessor::*;
pub use span::*;
pub use types::*;
