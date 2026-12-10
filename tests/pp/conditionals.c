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

#if 1
ok_skip_elif
#elif 1 / 0
bad_eval_elif
#endif

#if 0 && (1 / 0)
bad_short_circuit
#elif (1LL << 62) == 0x4000000000000000ULL && 0x1e == 30 && 010 == 8
ok_arith
#else
bad_else
#endif

#if 'a' == 97 && L'\x41' == 65 && (-1 > 0U)
ok_chars_and_sign
#endif

#if 0
// don't trip on apostrophe or /* inside inactive branch
#if 1
nested_dead
#endif
#endif

#if (1 ? -1 : 0U) > 0
ok_ternary_sign
#endif

#if (0 ? 1 : 0 ? 2 : 3) == 3
ok_ternary_assoc
#endif

#if 0 && (1LL << 64)
bad_dead_shift
#elif 1 ? 1 : ((-9223372036854775807LL - 1) / -1)
ok_dead_overflow
#endif

#if defined FLAG && !defined NOPE
ok_defined_noparen
#endif

#if '\377' == -1 && '\x41' == 'A'
ok_escapes
#endif

#define EMPTY
#if EMPTY + 1
ok_empty_macro
#endif
