// GNU `, ## __VA_ARGS__` chained with trailing `##` (GCC and Clang disagree and both reject VCHAIN(1))
#define VCHAIN(a, ...) a, ## __VA_ARGS__ ## _end
VCHAIN(1)
VCHAIN(1, foo)
