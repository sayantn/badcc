// Direct `__has_include` errors on one `#if` line: all report in Pass 1,
// then abort before Pass 2 / expression evaluation (no `/ 0` cascade).
#if __has_include("") \
    && __has_include(<>) \
    && __has_include("abc.h" extra) \
    && (1 / 0) \
    && __has_include("unclosed.h"
#endif
