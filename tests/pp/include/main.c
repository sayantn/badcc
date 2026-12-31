// Root-relative quoted include, nested subdir include, and angled -I include
int main_lvl_start = __INCLUDE_LEVEL__;
#include "abc.h"
#include "foo/def.h"
#include <sys.h>

// Macro-expanded quoted include + #pragma once deduplication (already included via foo/def.h)
#define ONCE_HDR "once.h"
#include ONCE_HDR
#include "once.h"

// Macro-expanded angled include
#define SYS_HDR <sys.h>
#include SYS_HDR

// __INCLUDE_LEVEL__ returns to 0 after all includes pop
int main_lvl_end = __INCLUDE_LEVEL__;

// __has_include feature check (defined / #ifdef)
#if defined(__has_include) && defined __has_include
int has_inc_defined = 1;
#endif

// Direct quoted and angled __has_include (existing vs missing)
#if __has_include("abc.h") && __has_include(<sys.h>) && !__has_include("nope.h") && !__has_include(<nope.h>)
int has_inc_direct = 1;
#endif

// Macro-expanded quoted and angled __has_include
#define MISSING_HDR "nope.h"
#if __has_include(ONCE_HDR) && __has_include(SYS_HDR) && !__has_include(MISSING_HDR)
int has_inc_macro = 1;
#endif

// Weird header-name edge cases:
// - trailing backslash does NOT escape the closing `"` in direct header-name lexing
// - directory path ("foo") is not a file
// - empty header names and comment-like sequences inside header names
#if !__has_include("abc\") \
    && !__has_include("foo") \
    && !__has_include("a/*b.h") \
    && !__has_include(<a//b.h>)
int has_inc_weird = 1;
#endif

// Macro-expanded angled header with `/` and `.` tokens
#define SUB foo
#if !__has_include(<SUB/does_not_exist.h>)
int has_inc_macro_angled = 1;
#endif
