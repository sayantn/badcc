// Subdirectory header shadowing root abc.h when included from foo/def.h (depth 2)
const char *foo_abc = __FILE__;
int foo_abc_lvl = __INCLUDE_LEVEL__;
