// --- `#define` ---

#define
#define 123
#define defined 1
#define __LINE__ 1
#define NO_WS+1

// Non-identical redefinition emits error + previous-definition note
#define REDEF 1
#define REDEF 2

// --- `#undef` ---

#undef
#undef 123
#undef defined
#undef __LINE__
#undef REDEF extra

// --- `#error` ---

#error stop here
#error

// --- `#line` ---

#line
#line 0
#line 0'0
#line foo
#line 100u
#line 0x10
#line 1'a
#line 1'u
#line 1''0
#line 99999999999999999999999
#line 340282366920938463463374607431768211456
#line 10 123
#line 10 "virt.c" extra

// --- `#pragma` ---

#pragma once
#pragma once extra

// --- Invalid & Stray Directives ---

#bogus
#123
#else
#endif
#elifdef REDEF
#elifndef REDEF

// --- Trailing Tokens on Conditionals ---

#ifdef REDEF extra
#else extra
#endif extra

#ifndef NOPE extra
#endif
