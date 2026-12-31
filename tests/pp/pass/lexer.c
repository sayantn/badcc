// --- Trigraphs & Line Splices (Phase 1–2) ---

// Trigraphs: ??= -> #, ??( -> [, ??) -> ], ??< -> {, ??> -> }, ??/ -> `\`
??=define X 42
int arr??(1??) = ??< 1 ??>;
int a??/
b = 1;

// Backslash-newline splicing across identifiers and comments
int fo\
o = X; // line comment \
still in comment
/* block
   comment */

// --- Numeric Literals ---

// Hexadecimal float pp-number (C99)
double d = 0x1.fp-4;

// --- Raw UTF-8 Identifiers (C23) ---

int α = 1;
int café = 2;
int Lα = 3;
int u8β = 4;
int caf\
é = 5;
