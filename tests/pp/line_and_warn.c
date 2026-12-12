// Identical macro redefinition is allowed without diagnostics
#define M 1
#define M 1

// #warning emits a diagnostic and continues preprocessing
#warning heads up

// #line with line number and virtual filename
#line 100 "virtual.c"
int a = __LINE__;
const char *f = __FILE__;

// #line with line number only preserves the virtual filename
#line 200
int b = __LINE__;

// Null directive
#

// Macro-expanded #line directive
#define LINE_NO 300
#line LINE_NO
int c = __LINE__;

// __COUNTER__ increments on each expansion; __INCLUDE_LEVEL__ is 0 in the main file
int ctr0 = __COUNTER__;
int ctr1 = __COUNTER__;
int lvl = __INCLUDE_LEVEL__;

// #line with a trailing multiline block comment: next line is 200, not 203
#line 200 /*
spanning
multiple
lines
*/
int after_multiline_comment = __LINE__;

// #line with a trailing line splice: next line is 300, not 301
#line 300 \

int after_line_splice = __LINE__;
