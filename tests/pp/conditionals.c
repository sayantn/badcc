#define FLAG 1
#if defined(FLAG) && !defined(NOPE)
ok_defined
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
