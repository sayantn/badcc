#define INNER(x) (1 / (x))
#define OUTER(x) INNER(x)
#if OUTER(0)
#endif
