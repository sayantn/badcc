// Macro-expanded `__has_include` errors on one `#if` line: all report in Pass 2,
// then abort before expression evaluation (no `/ 0` cascade).
#define EMPTY_Q ""
#define EMPTY_A <>
#define EXTRA "abc.h" extra
#define NOT_HDR 123
#define UNCLOSED_ANG <abc.h
#define H __has_include

#if __has_include(EMPTY_Q) \
    && __has_include(EMPTY_A) \
    && __has_include(EXTRA) \
    && __has_include(NOT_HDR) \
    && __has_include(UNCLOSED_ANG) \
    && (1 / 0) \
    && H 1 \
    && H("a.h"
#endif
