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
