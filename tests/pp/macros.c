#define A B
#define B A
A

#define ID(x) x
#define ADD(a, b) ((a) + (b))
#define CALL(f, x) f(x)
ID()
ADD(1, 2)
CALL(ID, 99)

#define F(x) (x + 1)
int F = F(2);

#undef A
A
