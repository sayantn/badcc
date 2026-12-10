#define STR(x) #x
#define XSTR(x) STR(x)
#define VAL 123
#define CAT(a, b) a ## b
#define XCAT(a, b) CAT(a, b)
#define CAT3(a, b, c) a ## b ## c

STR(a   "b"   \c)
STR(VAL)
XSTR(VAL)
CAT(foo, 1)
XCAT(foo, VAL)
CAT(, x)
CAT(x, )
CAT(, )
CAT(V, AL)
CAT3(fo, , o)
CAT(L, "hi")
