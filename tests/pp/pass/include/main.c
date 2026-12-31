// --- Direct Includes & `__INCLUDE_LEVEL__` ---

// Root-relative quoted include, nested subdir include, angled `-I` include,
// and quoted include falling back to `-I`
int main_lvl_start = __INCLUDE_LEVEL__;
#include "abc.h"
#include "foo/def.h"
#include <sys.h>
#include "sys.h"

// --- Macro-Expanded Includes & `#pragma once` ---

// `once.h` was already included via `foo/def.h` (`../once.h`)
#define ONCE_HDR "once.h"
#include ONCE_HDR
#include "once.h"

// Whole-token and multi-token macro-expanded angled includes
#define SYS_HDR <sys.h>
#define SYS sys
#define ANGLED(x) <x>
#include SYS_HDR
#include ANGLED(SYS.h)

// `__INCLUDE_LEVEL__` returns to 0 after all includes pop
int main_lvl_end = __INCLUDE_LEVEL__;

// --- `__has_include` ---

// Feature check via `defined`
#if defined(__has_include) && defined __has_include
int has_inc_defined = 1;
#endif

// Direct quoted (including `-I` fallback) and angled lookups
#if __has_include("abc.h") \
    && __has_include("sys.h") \
    && __has_include(<sys.h>) \
    && !__has_include("nope.h") \
    && !__has_include(<nope.h>)
int has_inc_direct = 1;
#endif

// Macro-expanded quoted and angled lookups (whole-token and multi-token)
#define MISSING_HDR "nope.h"
#define SUB foo
#if __has_include(ONCE_HDR) \
    && __has_include(SYS_HDR) \
    && __has_include(ANGLED(SYS.h)) \
    && !__has_include(MISSING_HDR) \
    && !__has_include(ANGLED(SUB/does_not_exist.h))
int has_inc_macro = 1;
#endif

// Header-name edge cases:
// - trailing backslash does NOT escape the closing `"` in direct header-name lexing
// - directory path (`"foo"`) is not a file
// - comment-like sequences inside header names are literal characters
#if !__has_include("abc\") \
    && !__has_include("foo") \
    && !__has_include("a/*b.h") \
    && !__has_include(<a//b.h>)
int has_inc_weird = 1;
#endif
