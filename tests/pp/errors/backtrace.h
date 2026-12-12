// Nested macro expansion inside #if causing division by zero (tests include + macro backtrace)
#define INNER(x) (1 / (x))
#define OUTER(x) INNER(x)
#if OUTER(0)
#endif
