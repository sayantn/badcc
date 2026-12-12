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

#define VA(...) [__VA_ARGS__]
VA()
VA(1)
VA(1, 2, 3)
VA((1, 2), 3)

#define LOG(fmt, ...) printf(fmt, ##__VA_ARGS__)
LOG("hi")
LOG("hi",)
LOG("hi", Z(), 2)

#define LOG2(fmt, ...) LOG(fmt, __VA_ARGS__)
LOG2("hi")
LOG2("hi", 1, 2)

#define ONLY_VA(...) fn(, ##__VA_ARGS__)
ONLY_VA()
ONLY_VA(1, 2)

#define VSTR(...) #__VA_ARGS__
VSTR()
VSTR(a, b, c)

#define VCAT(a, ...) a ## __VA_ARGS__
VCAT(foo)
VCAT(foo, bar, baz)

#define VCHAIN(a, ...) a, ## __VA_ARGS__ ## _end
VCHAIN(1)
VCHAIN(1, foo)
