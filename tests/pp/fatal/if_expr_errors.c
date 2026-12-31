// Batches `#if` constant-expression errors (prefixed/UCN char literals and `/ 0`)
#if u8'é' + u'😀' + L'ab' + u8'ab' + '\u0041' + '\uD800' + '\u123' + (1 / 0)
#endif
