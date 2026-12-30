// Basic defined(), #ifdef, #ifndef
#define FLAG 1
#if defined(FLAG) && !defined(NOPE)
ok_defined
#endif

#ifdef FLAG
ok_ifdef
#endif

#ifndef NOPE
ok_ifndef
#endif

// #elif in an already-taken branch must not be evaluated (avoids 1 / 0)
#if 1
ok_skip_elif
#elif 1 / 0
bad_eval_elif
#endif

// Short-circuit &&, 64-bit shifts, hex/octal/binary literals
#if 0 && (1 / 0)
bad_short_circuit
#elif (1LL << 62) == 0x4000000000000000ULL && 0x1e == 30 && 010 == 8 && 0b1010 == 10 && 0B1111u == 15
ok_arith
#else
bad_else
#endif

// Character literals, wide char hex escape, and signed/unsigned promotion
#if 'a' == 97 && L'\x41' == 65 && (-1 > 0U)
ok_chars_and_sign
#endif

// Inactive branch: ignore unmatched quotes, comments, and nested #if blocks
#if 0
// don't trip on apostrophe or /* inside inactive branch
#if 1
nested_dead
#endif
#endif

// Ternary usual arithmetic conversions (unsigned wins) and right-associativity
#if (1 ? -1 : 0U) > 0
ok_ternary_sign
#endif

#if (0 ? 1 : 0 ? 2 : 3) == 3
ok_ternary_assoc
#endif

// Overflow/UB in unevaluated branches must not warn or error
#if 0 && (1LL << 64)
bad_dead_shift
#elif 1 ? 1 : ((-9223372036854775807LL - 1) / -1)
ok_dead_overflow
#endif

// `defined` without parentheses
#if defined FLAG && !defined NOPE
ok_defined_noparen
#endif

// Octal and hex escapes in narrow char literals
#if '\377' == -1 && '\x41' == 'A'
ok_escapes
#endif

// Empty object-like macro expands to nothing before expression parsing
#define EMPTY
#if EMPTY + 1
ok_empty_macro
#endif

// C23 #elifdef / #elifndef: taking #elifdef and skipping trailing branches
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

// C23 #elifndef: taking #elifndef and skipping trailing #elifdef with invalid operand
#ifdef NOPE
bad_elifndef_ifdef
#elifndef NOPE
ok_elifndef
#elifdef 123
bad_elifndef_dead_operand
#endif

// #elifdef / #elifndef inside an inactive outer #if must be ignored
#if 0
#if 1
#elifdef FLAG
#elifndef NOPE
#endif
#endif

// C23 UTF-8 / UTF-16 / UTF-32 character constants, unsigned promotion, and raw hex escapes
#if u8'a' == 97 && u8'\xff' > 0 && u'é' == 0xE9 && u'\xd800' == 0xD800 && u'\xffff' > 0 && U'😀' == 0x1F600 && U'\x110000' == 0x110000 && U'\xffffffff' > 0
ok_utf_chars
#endif

// Universal character names (allowed < 0xA0 exceptions, BMP, and non-BMP)
#if '\u0024' == '$' && u8'\u0040' == '@' && u8'\u0060' == '`' && u'\u00e9' == 0xE9 && U'\U0001F600' == 0x1F600
ok_ucn_chars
#endif
