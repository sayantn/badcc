// Mutual recursion stops via hidesets
#define A B
#define B A
A

// Basic function-like macros, empty args, higher-order calls, and 0-arg macros
#define ID(x) x
#define ADD(a, b) ((a) + (b))
#define CALL(f, x) f(x)
#define Z() 42
ID()
ADD(1, 2)
CALL(ID, 99)
Z()
Z(  )

// Multiline macro invocation
ADD(
    1,
    2
)

// Function-like macro without `(` is not expanded
#define F(x) (x + 1)
int F = F(2);

// #undef removes the macro; B still expands to A, which now stops
#undef A
A

// Dave Prosser / hideset intersection test: f(2)(9) -> 2 * f(9) -> 2 * 9 * g
#define f(a) a * g
#define g(a) f(a)
f(2)(9)

// Direct self-recursion inside an argument
#define R(x) (1 + R(x))
R(R(2))

// Object-like macro expanding to a function-like macro name
#define G F
G(2)

// Parenthesized comma inside a macro argument is not an argument separator
ADD((1, 2), 3)

// `#` in an object-like macro is a literal token, not stringify
#define HASH #
HASH

// Adjacent expansions preserve whitespace so `+ +` does not merge into `++`
#define PLUS +
PLUS PLUS

// C99 variadic macros: empty, single, multiple, and parenthesized args
#define VA(...) [__VA_ARGS__]
VA()
VA(1)
VA(1, 2, 3)
VA((1, 2), 3)

// GNU `, ## __VA_ARGS__` comma elision when __VA_ARGS__ is empty or omitted
#define LOG(fmt, ...) printf(fmt, ##__VA_ARGS__)
LOG("hi")
LOG("hi",)
LOG("hi", Z(), 2)

// Forwarding __VA_ARGS__ through a wrapper macro
#define LOG2(fmt, ...) LOG(fmt, __VA_ARGS__)
LOG2("hi")
LOG2("hi", 1, 2)

// `, ## __VA_ARGS__` with no named parameters
#define ONLY_VA(...) fn(, ##__VA_ARGS__)
ONLY_VA()
ONLY_VA(1, 2)

// Stringifying __VA_ARGS__
#define VSTR(...) #__VA_ARGS__
VSTR()
VSTR(a, b, c)

// Pasting into __VA_ARGS__
#define VCAT(a, ...) a ## __VA_ARGS__
VCAT(foo)
VCAT(foo, bar, baz)

// `, ## __VA_ARGS__` chained with a trailing `##`
#define VCHAIN(a, ...) a, ## __VA_ARGS__ ## _end
VCHAIN(1)
VCHAIN(1, foo)
