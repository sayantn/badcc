// Non-fatal preprocessor errors: all should be reported without aborting early
#define CAT(a, b) a ## b
#define CAT3(a, b, c) a ## b ## c
#define TWO_PASTES(a, b, c, d) a ## b c ## d
#define S(x) #x
#define XS(x) S(x)
#define F(x) x
#define PAIR(a, b) a b
#define DUP(x) x x

// Invalid token paste, invalid stringification, and arity mismatch
CAT(+, -)
S(\)
F(1, 2)

// Scoped poisoning: arg error after `\` must not cascade into a stringify error
XS(\ F(1, 2))
// Scoped poisoning: parallel arg errors both report; reused param reports once
PAIR(F(1, 2), F(3, 4))
DUP(F(1, 2))
// Scoped poisoning: failed `##` poisons its chain, not independent chains
CAT3(+, -, x)
TWO_PASTES(+, -, *, /)

// Directive errors and stray #endif
#error stop here
#undef 123
#line 0
#bogus
#endif
#elifdef F
#elifndef F

// Unterminated string literal recovers at newline; subsequent tokens still lex
const char *s = "unterminated
int ok;

// Variadic arity check and __VA_ARGS__ warning in non-variadic macro
#define VREQ(a, b, ...) a b __VA_ARGS__
VREQ(1)
#define WARN_VA(x) __VA_ARGS__

// Empty #include (direct and macro-expanded, quoted and angled) — non-fatal
#define EMPTY_Q ""
#define EMPTY_A <>
#include ""
#include <>
#include EMPTY_Q
#include EMPTY_A
int ok_after_empty_include;

// Invalid paste onto an already-prefixed literal
CAT(L, u"x")
CAT(u8, L'a')

const char *s8 = u8"unterminated
int ok_u8;
int c32 = U'a
int ok_u32;

// Invalid pastes involving Unicode pp-numbers and non-XID_Start code points
CAT(foo, 1.é)
CAT(e, ́)
