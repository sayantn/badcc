#define CAT(a, b) a ## b
#define CAT3(a, b, c) a ## b ## c
#define TWO_PASTES(a, b, c, d) a ## b c ## d
#define S(x) #x
#define XS(x) S(x)
#define F(x) x
#define PAIR(a, b) a b
#define DUP(x) x x
#define VREQ(a, b, ...) a b __VA_ARGS__

// --- Arity, Paste & Stringification ---

CAT(+, -)
S(\)
F(1, 2)
PAIR(1)
VREQ(1)

// --- Scoped Poisoning ---

// Arg error after `\` must not cascade into a stringify error
XS(\ F(1, 2))
// Parallel arg errors both report; reused param reports once
PAIR(F(1, 2), F(3, 4))
DUP(F(1, 2))
// Failed `##` poisons its chain, not independent chains
CAT3(+, -, x)
TWO_PASTES(+, -, *, /)

// --- `__VA_ARGS__` Outside Variadic Macro ---

#define WARN_VA(x) __VA_ARGS__

// --- Prefixed & Unicode Paste Errors ---

CAT(L, u"x")
CAT(u8, L'a')
CAT(foo, 1.é)
CAT(e, ́)
CAT(foo, 1'000)
CAT(1'e, +)
