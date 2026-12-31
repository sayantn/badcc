// Empty `#include` (direct and macro-expanded, quoted and angled) and trailing tokens
#define EMPTY_Q ""
#define EMPTY_A <>

#include ""
#include "" extra
#include <>
#include EMPTY_Q
#include EMPTY_A

int ok_after_empty_include;
