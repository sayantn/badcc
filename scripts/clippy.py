#!/usr/bin/env python3
import os
import sys

WARN = [
    # Base group (must stay first)
    "pedantic",
    ########################################
    "allow_attributes",
    "allow_attributes_without_reason",
    "as_pointer_underscore",
    "as_underscore",
    "empty_enum_variants_with_brackets",
    "empty_structs_with_brackets",
    "format_push_string",
    "if_then_some_else_none",
    "mod_module_files",
    "multiple_inherent_impl",
    "pub_without_shorthand",
    "ref_patterns",
    "rest_pat_in_fully_bound_structs",
    "semicolon_inside_block",
    "separated_literal_suffix",
    "string_add",
    "tests_outside_test_module",
    "try_err",
    "unnecessary_self_imports",
    "unneeded_field_pattern",
    "unused_result_ok",
    "unused_trait_names",
    "verbose_file_reads",
    ########################################
    "assertions_on_result_states",
    "dbg_macro",
    "get_unwrap",
    "infinite_loop",
    "lossy_float_literal",
    "precedence_bits",
    "shadow_same",
    "undocumented_unsafe_blocks",
    "unnecessary_safety_doc",
    ########################################
    "clear_with_drain",
    "collection_is_never_read",
    "debug_assert_with_mut_call",
    "derive_partial_eq_without_eq",
    "equatable_if_let",
    "needless_collect",
    "needless_pass_by_ref_mut",
    "or_fun_call",
    "pathbuf_init_then_push",
    "redundant_clone",
    "set_contains_or_insert",
    "string_lit_as_bytes",
    "trait_duplication_in_bounds",
    "unused_peekable",
    "use_self",
    "useless_let_if_seq",
]

ALLOW = [
    "doc_markdown",
    "enum_glob_use",
    "missing_errors_doc",
    "missing_panics_doc",
    "must_use_candidate",
    "return_self_not_must_use",
    "struct_excessive_bools",
    "too_many_lines",
]

argv = sys.argv[1:]
if "--" in argv:
    i = argv.index("--")
    cargo_args, rustc_args = argv[:i], argv[i + 1 :]
else:
    cargo_args, rustc_args = argv, []

args = ["cargo", "clippy", "--all-targets", *cargo_args, "--"]
args += [f"-Wclippy::{lint}" for lint in WARN]
args += [f"-Aclippy::{lint}" for lint in ALLOW]
args += rustc_args

os.execvp("cargo", args)
