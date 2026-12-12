use crate::{IntRank, Size, Span, TargetInt, TargetOptions, TypeLayout};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParsedInt {
    pub(crate) value: u128,
    pub(crate) radix: u8,
    pub(crate) unsigned: bool,
    pub(crate) min_rank: IntRank,
    pub(crate) overflowed: bool,
}

/// Returns `true` if `number` has floating-point syntax (`.` or exponent `e`/`E`/`p`/`P`).
pub(crate) fn is_float_number(number: &[u8]) -> bool {
    if let Some(rest) = number
        .strip_prefix(b"0x")
        .or_else(|| number.strip_prefix(b"0X"))
    {
        rest.iter().any(|&b| matches!(b, b'.' | b'p' | b'P'))
    } else if number.starts_with(b"0b") || number.starts_with(b"0B") {
        false
    } else {
        number.iter().any(|&b| matches!(b, b'.' | b'e' | b'E'))
    }
}

pub(crate) fn parse_int_literal(number: &[u8], span: Span) -> Option<ParsedInt> {
    let (mut number, radix) = if let Some(rest) = number
        .strip_prefix(b"0x")
        .or_else(|| number.strip_prefix(b"0X"))
    {
        (rest, 16u8)
    } else if let Some(rest) = number
        .strip_prefix(b"0b")
        .or_else(|| number.strip_prefix(b"0B"))
    {
        (rest, 2u8)
    } else if let Some(rest) = number.strip_prefix(b"0")
        && !rest.is_empty()
    {
        (rest, 8u8)
    } else {
        (number, 10u8)
    };

    let mut value = 0u128;
    let mut overflowed = false;
    let mut seen_digit = radix == 8;
    while let Some((&byte, rest)) = number.split_first() {
        let digit = match radix {
            16 => hex_digit(byte),
            10 => byte.is_ascii_digit().then(|| byte - b'0'),
            8 => matches!(byte, b'0'..=b'7').then(|| byte - b'0'),
            2 => matches!(byte, b'0' | b'1').then(|| byte - b'0'),
            _ => unreachable!(),
        };
        let Some(digit) = digit else {
            break;
        };

        number = rest;
        seen_digit = true;
        let (mul_res, mul_ov) = value.overflowing_mul(u128::from(radix));
        let (add_res, add_ov) = mul_res.overflowing_add(u128::from(digit));
        value = add_res;
        overflowed |= mul_ov | add_ov;
    }

    match (radix, number.first()) {
        (8, Some(&bad @ (b'8' | b'9'))) => {
            emit_err!(
                span,
                "invalid digit `{}` in octal constant",
                char::from(bad)
            );
            return None;
        }
        (2, Some(&bad @ b'2'..=b'9')) => {
            emit_err!(
                span,
                "invalid digit `{}` in binary constant",
                char::from(bad)
            );
            return None;
        }
        _ => {}
    }

    if !seen_digit {
        emit_err!(span, "invalid integer constant");
        return None;
    }

    let Some((unsigned, min_rank)) = parse_int_suffix(number) else {
        emit_err!(span, "invalid suffix on integer constant");
        return None;
    };

    Some(ParsedInt {
        value,
        radix,
        unsigned,
        min_rank,
        overflowed,
    })
}

fn parse_int_suffix(suffix: &[u8]) -> Option<(bool, IntRank)> {
    let mut i = 0;
    let mut unsigned = false;
    let mut rank = IntRank::Int;

    while let Some(&b) = suffix.get(i) {
        match b {
            b'u' | b'U' if !unsigned => unsigned = true,
            b'l' | b'L' if rank == IntRank::Int => {
                if suffix.get(i + 1) == Some(&b) {
                    rank = IntRank::LongLong;
                    i += 1;
                } else {
                    rank = IntRank::Long;
                }
            }
            _ => return None,
        }
        i += 1;
    }

    Some((unsigned, rank))
}

pub(crate) fn eval_char_literal(
    contents: &[u8],
    wide: bool,
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    if contents.is_empty() {
        emit_err!(span, "empty character constant");
        return None;
    }

    if wide {
        eval_wide_char_literal(contents, span, target)
    } else {
        eval_narrow_char_literal(contents, span, target)
    }
}

fn eval_wide_char_literal(contents: &[u8], span: Span, target: TargetOptions) -> Option<TargetInt> {
    let Ok(s) = str::from_utf8(contents) else {
        emit_err!(span, "invalid UTF-8 in wide character constant");
        return None;
    };

    let size = target.wchar_t().size();
    let mut chars = s.chars();
    let mut last = 0;
    let mut count = 0usize;

    while let Some(ch) = chars.next() {
        last = if ch == '\\' {
            let tail = chars.as_str();
            let mut bytes = tail.as_bytes();
            match parse_escape(&mut bytes, size, span) {
                Escape::Valid(val) => {
                    chars = tail[tail.len() - bytes.len()..].chars();
                    val
                }
                Escape::Unknown => {
                    let Some(esc) = chars.next() else {
                        unreachable!(
                            "lexer guarantees a character following `\\` in quoted literals"
                        )
                    };
                    emit_warn!(span, "unknown escape sequence: `\\{}`", esc.escape_debug());
                    encode_wide_char(esc, size, span)?
                }
                Escape::Error => return None,
            }
        } else {
            encode_wide_char(ch, size, span)?
        };
        count += 1;
    }

    if count > 1 {
        emit_warn!(span, "multi-character wide character constant");
    }

    Some(TargetInt::from_u128_trunc(
        u128::from(last),
        size,
        target.wchar_signed(),
    ))
}

fn eval_narrow_char_literal(
    mut contents: &[u8],
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    let size = target.int().size();
    let mut acc = 0u128;
    let mut count = 0usize;

    while let Some(&byte) = contents.split_off_first() {
        let byte = if byte == b'\\' {
            match parse_escape(&mut contents, Size::B1, span) {
                Escape::Valid(val) => val,
                Escape::Unknown => {
                    let Some(&other) = contents.split_off_first() else {
                        unreachable!("lexer guarantees a byte following `\\` in quoted literals")
                    };
                    emit_warn!(
                        span,
                        "unknown escape sequence: `\\{}`",
                        other.escape_ascii()
                    );
                    u32::from(other)
                }
                Escape::Error => return None,
            }
        } else {
            u32::from(byte)
        };
        acc = (acc << 8) | u128::from(byte);
        count += 1;
    }

    if count == 1 {
        Some(
            TargetInt::from_u128_trunc(acc, TypeLayout::CHAR.size(), target.char_signed())
                .cast(size, true),
        )
    } else {
        if count > usize::from(size.bytes()) {
            emit_warn!(
                span,
                "multi-character literal with {count} characters exceeds `int` size of {} bytes",
                size.bytes()
            );
        } else {
            emit_warn!(span, "multi-character character constant");
        }
        Some(TargetInt::from_u128_trunc(acc, size, true))
    }
}

pub(crate) fn encode_wide_char(ch: char, size: Size, span: Span) -> Option<u32> {
    let fits = match size {
        Size::B1 => ch.len_utf8() == 1,
        Size::B2 => ch.len_utf16() == 1,
        Size::B4 => true,
        _ => unreachable!("wchar_t is at most 4 bytes"),
    };
    if fits {
        Some(u32::from(ch))
    } else {
        emit_err!(
            span,
            "character `{ch}` (U+{:04X}) cannot be represented in a single `wchar_t`",
            u32::from(ch)
        );
        None
    }
}

pub(crate) enum Escape {
    Valid(u32),
    Unknown,
    Error,
}

pub(crate) fn parse_escape(bytes: &mut &[u8], size: Size, span: Span) -> Escape {
    let max = u32::try_from(size.unsigned_max()).expect("character width is at most 4 bytes");
    let Some((&esc, rest)) = bytes.split_first() else {
        unreachable!("lexer guarantees a byte following `\\` in quoted literals")
    };

    let val = match esc {
        b'\'' => u32::from(b'\''),
        b'"' => u32::from(b'"'),
        b'?' => u32::from(b'?'),
        b'\\' => u32::from(b'\\'),
        b'a' => 0x07,
        b'b' => 0x08,
        b'f' => 0x0c,
        b'n' => u32::from(b'\n'),
        b'r' => u32::from(b'\r'),
        b't' => u32::from(b'\t'),
        b'v' => 0x0b,

        b'0'..=b'7' => {
            *bytes = rest;
            let mut val = u32::from(esc - b'0');
            for _ in 0..2 {
                let Some((&next @ b'0'..=b'7', tail)) = bytes.split_first() else {
                    break;
                };
                *bytes = tail;
                val = (val << 3) | u32::from(next - b'0');
            }
            if val > max {
                emit_warn!(span, "octal escape sequence out of range");
                val &= max;
            }
            return Escape::Valid(val);
        }

        b'x' => {
            *bytes = rest;
            let mut val = 0u32;
            let mut seen_digit = false;
            let mut overflowed = false;

            while let Some((&b, tail)) = bytes.split_first()
                && let Some(digit) = hex_digit(b)
            {
                *bytes = tail;

                seen_digit = true;
                overflowed |= val > (max >> 4);
                val = ((val << 4) | u32::from(digit)) & max;
            }

            if !seen_digit {
                emit_err!(span, "`\\x` used with no following hex digits");
                return Escape::Error;
            }
            if overflowed {
                emit_warn!(span, "hex escape sequence out of range");
            }

            return Escape::Valid(val);
        }

        _ => return Escape::Unknown,
    };

    *bytes = rest;
    Escape::Valid(val)
}

pub(crate) fn hex_digit(b: u8) -> Option<u8> {
    Some(match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes() {
        let cases = [
            ("", (false, IntRank::Int)),
            ("u", (true, IntRank::Int)),
            ("U", (true, IntRank::Int)),
            ("l", (false, IntRank::Long)),
            ("L", (false, IntRank::Long)),
            ("ll", (false, IntRank::LongLong)),
            ("LL", (false, IntRank::LongLong)),
            ("ul", (true, IntRank::Long)),
            ("UL", (true, IntRank::Long)),
            ("ull", (true, IntRank::LongLong)),
            ("ULL", (true, IntRank::LongLong)),
            ("llu", (true, IntRank::LongLong)),
            ("LLU", (true, IntRank::LongLong)),
        ];
        for (ok, expected) in cases {
            assert_eq!(parse_int_suffix(ok.as_bytes()), Some(expected));
        }
        for bad in ["lL", "Ll", "lll", "lul", "uu", "f"] {
            assert_eq!(parse_int_suffix(bad.as_bytes()), None);
        }
    }
}
