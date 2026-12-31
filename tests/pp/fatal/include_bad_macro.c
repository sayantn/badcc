// Fatal: macro-expanded `#include` does not produce a valid header name
#define BAD 123
#include BAD
