#define A B
#define B A
A

#define ID(x) x
#define ADD(a, b) ((a) + (b))
#define CALL(f, x) f(x)
#define Z() 42
ID()
ADD(1, 2)
CALL(ID, 99)
Z()
Z(  )

ADD(
    1,
    2
)

#define F(x) (x + 1)
int F = F(2);

#undef A
A

#define f(a) a * g
#define g(a) f(a)
f(2)(9)

#define R(x) (1 + R(x))
R(R(2))

#define G F
G(2)

ADD((1, 2), 3)

#define HASH #
HASH

#define PLUS +
PLUS PLUS
