// --- `#ifdef`, `#ifndef` & `defined` ---

#define FLAG 1

#ifdef FLAG
ok_ifdef
#endif

#ifndef NOPE
ok_ifndef
#endif

#if defined(FLAG) && !defined(NOPE)
ok_defined
#endif

#if defined FLAG && !defined NOPE
ok_defined_noparen
#endif

// Empty object-like macro expands to nothing before expression parsing
#define EMPTY
#if EMPTY + 1
ok_empty_macro
#endif

// --- C23 `#elifdef` & `#elifndef` ---

#if 0
bad_elifdef_if
#elifdef NOPE
bad_elifdef_nope
#elifdef FLAG
ok_elifdef
#elifndef NOPE
bad_elifdef_after_taken
#else
bad_elifdef_else
#endif

// Trailing `#elifdef` after a taken branch is skipped without validating its operand
#ifdef NOPE
bad_elifndef_ifdef
#elifndef NOPE
ok_elifndef
#elifdef 123
bad_elifndef_dead_operand
#endif

// --- Arithmetic, Integer Literals, Booleans & Predefined Macros ---

// Short-circuit `&&`, 64-bit shifts, hex/octal/binary literals
#if 0 && (1 / 0)
bad_short_circuit
#elif (1LL << 62) == 0x4000000000000000ULL && 0x1e == 30 && 010 == 8 && 0b1010 == 10 && 0B1111u == 15
ok_arith
#else
bad_else
#endif

// C23 `true`/`false` and UTF predefined macros
#if true && !false && (true + true == 2) && __STDC__ == 1 && __STDC_UTF_16__ == 1 && __STDC_UTF_32__ == 1
ok_c23_bool_and_utf_macros
#endif

// Ternary usual arithmetic conversions (unsigned wins) and right-associativity
#if (1 ? -1 : 0U) > 0
ok_ternary_sign
#endif

#if (0 ? 1 : 0 ? 2 : 3) == 3
ok_ternary_assoc
#endif

// C23 digit separators in `#if`
#if 1'000 == 1000 && 0xDE'AD == 0xDEAD && 0b1010'0101 == 0xA5 && 0'77 == 63 && 0'0 == 0 && 0x1'e+2 == 32
ok_digit_seps
#endif

// --- Character Constants & UCNs ---

// Narrow, wide, escapes, and signed/unsigned promotion
#if 'a' == 97 && L'\x41' == 65 && (-1 > 0U) && '\377' == -1 && '\x41' == 'A'
ok_chars_and_escapes
#endif

// C23 UTF-8 / UTF-16 / UTF-32 character constants, unsigned promotion, and raw hex escapes
#if u8'a' == 97 && u8'\xff' > 0 && u'é' == 0xE9 && u'\xd800' == 0xD800 && u'\xffff' > 0 && U'😀' == 0x1F600 && U'\x110000' == 0x110000 && U'\xffffffff' > 0
ok_utf_chars
#endif

// Universal character names (allowed < 0xA0 exceptions, BMP, and non-BMP)
#if '\u0024' == '$' && u8'\u0040' == '@' && u8'\u0060' == '`' && u'\u00e9' == 0xE9 && U'\U0001F600' == 0x1F600
ok_ucn_chars
#endif

// --- Dead-Branch Skipping & Unevaluated Expressions ---

// `#elif` in an already-taken branch must not be evaluated
#if 1
ok_skip_elif
#elif 1 / 0
bad_eval_elif
#endif

// Overflow/UB in unevaluated subexpressions must not warn or error
#if 0 && (1LL << 64)
bad_dead_shift
#elif 1 ? 1 : ((-9223372036854775807LL - 1) / -1)
ok_dead_overflow
#endif

// Inactive branches ignore unmatched quotes, comments, and nested conditionals
#if 0
// don't trip on apostrophe or /* inside inactive branch
#if 1
nested_dead
#elifdef FLAG
#elifndef NOPE
#endif

1'000
int dead_sep = .5'0;
char dead_adj = u8'a' + x1'b' + α1'c';
#endif
