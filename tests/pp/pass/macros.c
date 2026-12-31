// --- Object-Like Macros & Redefinition ---

// Identical macro redefinition is allowed without diagnostics
#define M 1
#define M 1

// `#` in an object-like macro is a literal token, not stringify
#define HASH #
HASH

// Adjacent expansions preserve whitespace so `+ +` does not merge into `++`
#define PLUS +
PLUS PLUS

// --- Function-Like Macros ---

#define ID(x) x
#define ADD(a, b) ((a) + (b))
#define CALL(f, x) f(x)
#define Z() 42
#define F(x) (x + 1)
#define G F

// Basic calls, empty args, higher-order calls, and 0-arg macros
ID()
ADD(1, 2)
CALL(ID, 99)
Z()
Z(  )

// Multiline invocation and parenthesized commas inside arguments
ADD(
    1,
    2
)
ADD((1, 2), 3)

// Function-like macro without `(` is not expanded; object-like alias expands to it
int F = F(2);
G(2)

// --- Hidesets, Recursion & `#undef` ---

// Mutual recursion stops via hidesets
#define A B
#define B A
A

// `#undef` removes `A`; `B` still expands to `A`, which now stops
#undef A
A

// Dave Prosser hideset intersection: f(2)(9) -> 2 * f(9) -> 2 * 9 * g
#define f(a) a * g
#define g(a) f(a)
f(2)(9)

// Direct self-recursion inside an argument
#define R(x) (1 + R(x))
R(R(2))

// --- Stringification (`#`) & Token Pasting (`##`) ---

#define STR(x) #x
#define XSTR(x) STR(x)
#define VAL 123
#define CAT(a, b) a ## b
#define XCAT(a, b) CAT(a, b)
#define CAT3(a, b, c) a ## b ## c

// Whitespace collapsing and escaping quotes/backslashes inside quoted literals
STR(a   "b\\c"   '\n'   \d)

// `#` does not pre-expand its argument; `XSTR` does
STR(VAL)
XSTR(VAL)

// `##` does not pre-expand its operands; `XCAT` does
CAT(foo, 1)
XCAT(foo, VAL)

// Empty operands act as placemarkers in `##`
CAT(, x)
CAT(x, )
CAT(, )
CAT3(fo, , o)

// Pasted result is rescanned as a macro (`VAL` -> `123`)
CAT(V, AL)

// Pasting a prefix with a string literal forms a prefixed literal
CAT(L, "hi")

// Unicode identifiers: paste + rescan, Ident ## Unicode pp-number, and stringify
#define αβ 42
CAT(α, β)
CAT(foo, 123é)
STR(café €)

// --- Variadic Macros (C99) ---

#define VA(...) [__VA_ARGS__]
#define LOG(fmt, ...) printf(fmt, __VA_ARGS__)
#define VSTR(...) #__VA_ARGS__
#define VCAT(a, ...) a ## __VA_ARGS__

VA()
VA(1)
VA(1, 2, 3)
VA((1, 2), 3)

LOG("hi")
LOG("hi", 1, 2)

VSTR()
VSTR(a, b, c)

VCAT(foo)
VCAT(foo, bar, baz)
