// Directory path must not count as a header file (GCC returns 1 on Linux via open(), Clang/badcc return 0)
#if !__has_include("foo")
int dir_not_header = 1;
#endif
