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

// C23 digit separators (int, float, and non-joining splits)
int dec = 1'000'000;
int hex = 0xDEAD'BEEF;
int bin = 0b1010'0101;
int oct = 0'777;
double flt = 1'234.5'6e+1'0;
double hflt = 0x1'a.b'cp-1'0;
int split_exp = 0x1'e+2;
int split_chr = 1'+'2;

// --- Raw UTF-8 Identifiers (C23) ---

int α = 1;
int café = 2;
int Lα = 3;
int u8β = 4;
int caf\
é = 5;
