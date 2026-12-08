#define STR(x) #x
#define XSTR(x) STR(x)
#define VAL 123
#define CAT(a, b) a ## b
#define XCAT(a, b) CAT(a, b)

STR(a   "b"   \c)
STR(VAL)
XSTR(VAL)
CAT(foo, 1)
XCAT(foo, VAL)
CAT(, x)
CAT(x, )
CAT(, )
CAT(V, AL)
