// `#` stringification (raw vs. pre-expanded via XSTR) and `##` token pasting
#define STR(x) #x
#define XSTR(x) STR(x)
#define VAL 123
#define CAT(a, b) a ## b
#define XCAT(a, b) CAT(a, b)
#define CAT3(a, b, c) a ## b ## c

// Whitespace collapsing and escaping quotes/backslashes
STR(a   "b"   \c)
// `#` does not pre-expand its argument; XSTR does
STR(VAL)
XSTR(VAL)
// `##` does not pre-expand its operands; XCAT does
CAT(foo, 1)
XCAT(foo, VAL)
// Empty operands act as placemarkers in `##`
CAT(, x)
CAT(x, )
CAT(, )
// Pasted result is rescanned as a macro (`VAL` -> `123`)
CAT(V, AL)
// 3-way paste with empty middle operand
CAT3(fo, , o)
// Pasting `L` with a string literal forms a wide string literal
CAT(L, "hi")

// Unicode identifiers: paste + macro rescan, Ident ## Unicode pp-number, and stringify
#define αβ 42
#define foo123é 99
CAT(α, β)
CAT(foo, 123é)
STR(café €)
