// Batches `#if` constant-expression errors (prefixed/UCN char literals, digit separators, and `/ 0`)
#if u8'é' + u'😀' + L'ab' + u8'ab' + '\u0041' + '\uD800' + '\u123' + 0x'1 + 0b'1 + 1'u + 0'LL + 0'8 + 0b1'2 + (1 / 0)
#endif
