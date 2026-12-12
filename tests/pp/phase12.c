// Phase 1–2: trigraphs (??= -> #, ??( -> [, ??) -> ], ??< -> {, ??> -> }, ??/ -> \)
// and backslash-newline line splicing across identifiers and comments
??=define X 42
int fo\
o = X; // line comment \
still in comment
/* block
   comment */
// Hexadecimal float pp-number (C99)
double d = 0x1.fp-4;
int arr??(1??) = ??< 1 ??>;
int a??/
b = 1;
