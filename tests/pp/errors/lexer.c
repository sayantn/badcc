// Unterminated string/char literals recover at newline; subsequent tokens still lex
const char *s = "unterminated
int ok_str;

int c = 'a
int ok_char;

const char *s8 = u8"unterminated
int ok_u8;

int c32 = U'a
int ok_u32;
