// --- Null Directive & `#warning` ---

#
#warning heads up
#warning

// --- `#line` Overrides ---

// Line number + virtual filename
#line 100 "virtual.c"
int a = __LINE__;
const char *f = __FILE__;

// Line number only preserves the virtual filename
#line 200
int b = __LINE__;

// Macro-expanded `#line`
#define LINE_NO 300
#line LINE_NO
int c = __LINE__;

// Trailing multiline block comment: next line is 200, not 203
#line 200 /*
spanning
multiple
lines
*/
int after_multiline_comment = __LINE__;

// Trailing line splice: next line is 300, not 301
#line 300 \

int after_line_splice = __LINE__;

// C23 digit separators, leading-zero decimal warning, and no space before filename
#line 1'000
int after_sep_line = __LINE__;

#line 010
int after_oct_like_line = __LINE__;

#line 400"compact.c"
int compact_line = __LINE__;
const char *compact_file = __FILE__;

// --- Builtin Macros ---

// `__COUNTER__` increments on each expansion; `__INCLUDE_LEVEL__` is 0 in main file
int ctr0 = __COUNTER__;
int ctr1 = __COUNTER__;
int lvl = __INCLUDE_LEVEL__;
