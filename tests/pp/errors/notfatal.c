#define CAT(a, b) a ## b
#define S(x) #x
#define F(x) x

CAT(+, -)
S(\)
F(1, 2)
#error stop here
#undef 123
#line 0
#bogus
#endif
const char *s = "unterminated
int ok;
