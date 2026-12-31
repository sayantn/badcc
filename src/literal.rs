use crate::preprocessor::QuotedPrefix;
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

struct ScannedDigits<'a> {
    value: u128,
    rest: &'a [u8],
    seen_digit: bool,
    overflowed: bool,
    bad_sep: bool,
}

fn scan_digits(mut bytes: &[u8], radix: u8, mut seen_digit: bool) -> ScannedDigits<'_> {
    let mut value = 0u128;
    let mut overflowed = false;
    let mut prev_sep = false;

    while let Some((&byte, tail)) = bytes.split_first() {
        if byte == b'\'' {
            if !seen_digit {
                prev_sep = true;
                break;
            }
            bytes = tail;
            prev_sep = true;
            continue;
        }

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

        bytes = tail;
        seen_digit = true;
        prev_sep = false;
        let (mul_res, mul_ov) = value.overflowing_mul(u128::from(radix));
        let (add_res, add_ov) = mul_res.overflowing_add(u128::from(digit));
        value = add_res;
        overflowed |= mul_ov | add_ov;
    }

    ScannedDigits {
        value,
        rest: bytes,
        seen_digit,
        overflowed,
        bad_sep: prev_sep,
    }
}

pub(crate) fn parse_int_literal(number: &[u8], span: Span) -> Option<ParsedInt> {
    let (digits, radix) = if let Some(rest) = number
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

    let d = scan_digits(digits, radix, radix == 8);

    match (radix, d.rest.first()) {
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

    if d.bad_sep {
        emit_err!(span, "invalid digit separator in integer constant");
        return None;
    }

    if !d.seen_digit {
        emit_err!(span, "invalid integer constant");
        return None;
    }

    let Some((unsigned, min_rank)) = parse_int_suffix(d.rest) else {
        emit_err!(span, "invalid suffix on integer constant");
        return None;
    };

    Some(ParsedInt {
        value: d.value,
        radix,
        unsigned,
        min_rank,
        overflowed: d.overflowed,
    })
}

pub(crate) fn parse_line_number(number: &str, span: Span) -> Option<usize> {
    let d = scan_digits(number.as_bytes(), 10, false);

    if !d.seen_digit || d.bad_sep || !d.rest.is_empty() || (!d.overflowed && d.value == 0) {
        emit_err!(span, "`{number}` after `#line` is not a positive integer");
        return None;
    }

    let Some(val) = usize::try_from(d.value).ok().filter(|_| !d.overflowed) else {
        emit_err!(span, "`#line` number `{number}` is out of range");
        return None;
    };

    if number.starts_with('0') {
        emit_warn!(
            span,
            "leading zero in `#line` directive is interpreted as decimal, not octal"
        );
    }

    Some(val)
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

enum DecodedUnit {
    Char(char),
    Raw(u32),
}

enum Escape {
    Unit(DecodedUnit),
    Unknown,
    Error,
}

fn prefix_layout(prefix: QuotedPrefix, target: TargetOptions) -> (Size, bool) {
    match prefix {
        QuotedPrefix::None => (TypeLayout::CHAR.size(), target.char_signed()),
        QuotedPrefix::Utf8 => (Size::B1, false),
        QuotedPrefix::Utf16 => (Size::B2, false),
        QuotedPrefix::Utf32 => (Size::B4, false),
        QuotedPrefix::Wide => (target.wchar_t().size(), target.wchar_signed()),
    }
}

pub(crate) fn eval_char_literal(
    contents: &[u8],
    prefix: QuotedPrefix,
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    if contents.is_empty() {
        emit_err!(span, "empty character constant");
        return None;
    }

    if prefix == QuotedPrefix::None {
        eval_narrow_char_literal(contents, span, target)
    } else {
        eval_prefixed_char_literal(contents, prefix, span, target)
    }
}

fn eval_narrow_char_literal(
    mut contents: &[u8],
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    let int_size = target.int().size();
    let mut acc = 0u128;
    let mut count = 0usize;

    while !contents.is_empty() {
        match next_narrow_unit(&mut contents, span)? {
            DecodedUnit::Raw(byte) => {
                acc = (acc << 8) | u128::from(byte);
                count += 1;
            }
            DecodedUnit::Char(ch) => {
                let mut buf = [0u8; 4];
                for &b in ch.encode_utf8(&mut buf).as_bytes() {
                    acc = (acc << 8) | u128::from(b);
                    count += 1;
                }
            }
        }
    }

    if count == 1 {
        return Some(
            TargetInt::from_u128_trunc(acc, TypeLayout::CHAR.size(), target.char_signed())
                .cast(int_size, true),
        );
    }

    if count > usize::from(int_size.bytes()) {
        emit_warn!(
            span,
            "multi-character literal with {count} characters exceeds `int` size of {} bytes",
            int_size.bytes()
        );
    } else {
        emit_warn!(span, "multi-character character constant");
    }
    Some(TargetInt::from_u128_trunc(acc, int_size, true))
}

fn eval_prefixed_char_literal(
    contents: &[u8],
    prefix: QuotedPrefix,
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    let Ok(mut s) = str::from_utf8(contents) else {
        emit_err!(
            span,
            "invalid UTF-8 in {} character constant",
            prefix.as_str()
        );
        return None;
    };

    let (unit_size, signed) = prefix_layout(prefix, target);
    let unit = next_utf8_unit(&mut s, unit_size, span)?;

    if !s.is_empty() {
        emit_err!(
            span,
            "{} character constants may not contain multiple characters",
            prefix.as_str()
        );
        return None;
    }

    let val = match unit {
        DecodedUnit::Raw(v) => v,
        DecodedUnit::Char(ch) => encode_single_unit(ch, prefix, unit_size, span)?,
    };
    Some(TargetInt::from_u128_trunc(
        u128::from(val),
        unit_size,
        signed,
    ))
}

fn next_narrow_unit(bytes: &mut &[u8], span: Span) -> Option<DecodedUnit> {
    let &byte = bytes.split_off_first().expect("caller checked non-empty");
    if byte != b'\\' {
        return Some(DecodedUnit::Raw(u32::from(byte)));
    }

    match parse_escape(bytes, Size::B1, span) {
        Escape::Unit(u) => Some(u),
        Escape::Error => None,
        Escape::Unknown => {
            let &other = bytes.split_off_first().unwrap();
            emit_warn!(
                span,
                "unknown escape sequence: `\\{}`",
                other.escape_ascii()
            );
            Some(DecodedUnit::Raw(u32::from(other)))
        }
    }
}

fn next_utf8_unit(s: &mut &str, unit_size: Size, span: Span) -> Option<DecodedUnit> {
    let mut chars = s.chars();
    let ch = chars.next().expect("caller checked non-empty");
    *s = chars.as_str();

    if ch != '\\' {
        return Some(DecodedUnit::Char(ch));
    }

    let mut bytes = s.as_bytes();
    match parse_escape(&mut bytes, unit_size, span) {
        Escape::Unit(u) => {
            *s = &s[s.len() - bytes.len()..];
            Some(u)
        }
        Escape::Error => None,
        Escape::Unknown => {
            let esc = chars.next().unwrap();
            *s = chars.as_str();
            emit_warn!(span, "unknown escape sequence: `\\{}`", esc.escape_debug());
            Some(DecodedUnit::Char(esc))
        }
    }
}

fn encode_single_unit(ch: char, prefix: QuotedPrefix, size: Size, span: Span) -> Option<u32> {
    let fits = match size {
        Size::B1 => ch.len_utf8() == 1,
        Size::B2 => ch.len_utf16() == 1,
        Size::B4 => true,
        _ => unreachable!("character width is at most 4 bytes"),
    };
    if fits {
        Some(u32::from(ch))
    } else {
        emit_err!(
            span,
            "character U+{:04X} cannot be represented in a single `{}` code unit",
            u32::from(ch),
            prefix.type_name(),
        );
        None
    }
}

fn parse_escape(bytes: &mut &[u8], size: Size, span: Span) -> Escape {
    let max = u32::try_from(size.unsigned_max()).expect("character width is at most 4 bytes");
    let Some((&esc, rest)) = bytes.split_first() else {
        unreachable!("lexer guarantees a byte following `\\` in quoted literals")
    };

    let simple = match esc {
        b'\'' => b'\'',
        b'"' => b'"',
        b'?' => b'?',
        b'\\' => b'\\',
        b'a' => 0x07,
        b'b' => 0x08,
        b'f' => 0x0c,
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'v' => 0x0b,
        b'0'..=b'7' => return parse_octal_escape(bytes, max, span),
        b'x' => {
            *bytes = rest;
            return parse_hex_escape(bytes, max, span);
        }
        b'u' | b'U' => {
            *bytes = rest;
            return parse_ucn(esc, bytes, span);
        }
        _ => return Escape::Unknown,
    };

    *bytes = rest;
    Escape::Unit(DecodedUnit::Raw(u32::from(simple)))
}

fn parse_octal_escape(bytes: &mut &[u8], max: u32, span: Span) -> Escape {
    let mut val = 0u32;
    for _ in 0..3 {
        let Some((&b @ b'0'..=b'7', tail)) = bytes.split_first() else {
            break;
        };
        *bytes = tail;
        val = (val << 3) | u32::from(b - b'0');
    }
    if val > max {
        emit_warn!(span, "octal escape sequence out of range");
        val &= max;
    }
    Escape::Unit(DecodedUnit::Raw(val))
}

fn parse_hex_escape(bytes: &mut &[u8], max: u32, span: Span) -> Escape {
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
    Escape::Unit(DecodedUnit::Raw(val))
}

fn parse_ucn(esc: u8, bytes: &mut &[u8], span: Span) -> Escape {
    let len = if esc == b'u' { 4 } else { 8 };
    let mut val = 0u32;

    for _ in 0..len {
        let Some((digit, tail)) = bytes
            .split_first()
            .and_then(|(&b, tail)| Some((hex_digit(b)?, tail)))
        else {
            emit_err!(span, "incomplete universal character name");
            return Escape::Error;
        };
        *bytes = tail;
        val = (val << 4) | u32::from(digit);
    }

    let Some(ch) = char::from_u32(val) else {
        emit_err!(
            span,
            "universal character name `\\{}{val:0len$X}` is not a valid Unicode scalar value",
            char::from(esc),
        );
        return Escape::Error;
    };
    if val < 0xa0 && !matches!(val, 0x24 | 0x40 | 0x60) {
        emit_err!(
            span,
            "universal character name `\\{}{val:0len$X}` is not allowed",
            char::from(esc),
        );
        return Escape::Error;
    }
    Escape::Unit(DecodedUnit::Char(ch))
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
    use crate::SourceInstance;

    fn dummy_span() -> Span {
        let src = SourceInstance::from_bytes("literal.c", b"x".to_vec());
        Span::new(src, 0, 1)
    }

    fn check_char(
        bytes: &[u8],
        prefix: QuotedPrefix,
        target: TargetOptions,
        expected: Option<(u128, Size, bool)>,
    ) {
        let got = eval_char_literal(bytes, prefix, dummy_span(), target);
        let expected = expected.map(|(v, sz, signed)| TargetInt::from_u128_trunc(v, sz, signed));
        assert_eq!(got, expected, "prefix={prefix:?} bytes={bytes:?}");
    }

    #[test]
    fn float_detection_and_int_literals() {
        for f in [
            "1.0",
            ".5",
            "1e5",
            "1E-2",
            "0x1p2",
            "0x1.fp-4",
            "0X1P0",
            "1'000.5'0",
            "1'0e+1'0",
            "0x1'ap-1'0",
        ] {
            assert!(is_float_number(f.as_bytes()), "expected float: {f}");
        }
        for i in [
            "0",
            "42",
            "0777",
            "0x1e",
            "0b101",
            "1'000",
            "0'77",
            "0xDE'AD",
            "0b1010'0101",
        ] {
            assert!(!is_float_number(i.as_bytes()), "expected int: {i}");
        }

        let span = dummy_span();
        let ok_cases = [
            ("0", 0u128, 10, false, IntRank::Int, false),
            ("42", 42, 10, false, IntRank::Int, false),
            ("010", 0o10, 8, false, IntRank::Int, false),
            ("0x1fU", 0x1f, 16, true, IntRank::Int, false),
            ("0b1010LL", 0b1010, 2, false, IntRank::LongLong, false),
            ("1'000'000", 1_000_000, 10, false, IntRank::Int, false),
            ("0'7", 7, 8, false, IntRank::Int, false),
            ("0'0", 0, 8, false, IntRank::Int, false),
            ("0xDE'ADu", 0xDEAD, 16, true, IntRank::Int, false),
            (
                "0b1010'0101LL",
                0b1010_0101,
                2,
                false,
                IntRank::LongLong,
                false,
            ),
            (
                "0x100000000000000000000000000000000",
                0,
                16,
                false,
                IntRank::Int,
                true,
            ),
        ];
        for (src, value, radix, unsigned, min_rank, overflowed) in ok_cases {
            assert_eq!(
                parse_int_literal(src.as_bytes(), span),
                Some(ParsedInt {
                    value,
                    radix,
                    unsigned,
                    min_rank,
                    overflowed,
                }),
                "src={src}"
            );
        }

        for bad in [
            "08", "09", "0b2", "0x", "0b", "1foo", "1lL", "0x'1", "0b'1", "1'u", "0'LL", "0'8",
            "0b1'2",
        ] {
            assert_eq!(parse_int_literal(bad.as_bytes(), span), None, "src={bad}");
        }
    }

    #[test]
    fn line_numbers() {
        let span = dummy_span();

        for (src, expected) in [
            ("1", 1),
            ("42", 42),
            ("1'000", 1_000),
            ("1'000'000", 1_000_000),
            ("010", 10),
            ("0'10", 10),
        ] {
            assert_eq!(parse_line_number(src, span), Some(expected), "src={src}");
        }

        for bad in [
            "0",
            "000",
            "0'0",
            "0x10",
            "0b10",
            "100u",
            "1'000LL",
            "1'a",
            "1'u",
            "100foo",
            "100.5",
            "99999999999999999999999",
            // 2^128 wraps `u128` to 0; must still reject as out of range.
            "340282366920938463463374607431768211456",
        ] {
            assert_eq!(parse_line_number(bad, span), None, "src={bad}");
        }
    }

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

    #[test]
    fn narrow_char_literals() {
        let linux = TargetOptions::X86_64_LINUX;
        let arm64 = TargetOptions::AARCH64_LINUX;
        let p = QuotedPrefix::None;

        // Basic, escapes, signed vs unsigned char promotion to `int`.
        check_char(b"a", p, linux, Some((b'a'.into(), Size::B4, true)));
        check_char(b"\\n", p, linux, Some((b'\n'.into(), Size::B4, true)));
        check_char(b"\\101", p, linux, Some((b'A'.into(), Size::B4, true)));
        check_char(b"\\400", p, linux, Some((0, Size::B4, true)));
        check_char(b"\\x141", p, linux, Some((0x41, Size::B4, true)));
        check_char(b"\\q", p, linux, Some((b'q'.into(), Size::B4, true)));

        // Sign-extension on signed-char targets vs zero-extension on unsigned-char targets.
        check_char(b"\\xff", p, linux, Some((0xffff_ffff, Size::B4, true)));
        check_char(b"\\xff", p, arm64, Some((0xff, Size::B4, true)));
        check_char(b"\xff", p, linux, Some((0xffff_ffff, Size::B4, true)));
        check_char(b"\xff", p, arm64, Some((0xff, Size::B4, true)));

        // Multi-char narrow (including multi-byte UTF-8 UCN) and >int truncation.
        check_char(b"ab", p, linux, Some((0x6162, Size::B4, true)));
        check_char(
            b"\\x01\\x02\\x03\\x04\\x05",
            p,
            linux,
            Some((0x0203_0405, Size::B4, true)),
        );
        check_char(b"\\u00e9", p, linux, Some((0xc3a9, Size::B4, true)));

        // Errors.
        for bad in [b"".as_slice(), b"\\x", b"\\u123"] {
            check_char(bad, p, linux, None);
        }
    }

    #[test]
    fn prefixed_char_literals() {
        let linux = TargetOptions::X86_64_LINUX;
        let arm64 = TargetOptions::AARCH64_LINUX;
        let win64 = TargetOptions::X86_64_WINDOWS;

        // `u8` (char8_t: B1, unsigned).
        check_char(
            b"a",
            QuotedPrefix::Utf8,
            linux,
            Some((0x61, Size::B1, false)),
        );
        check_char(
            b"\\xff",
            QuotedPrefix::Utf8,
            linux,
            Some((0xff, Size::B1, false)),
        );
        check_char(
            b"\\u0024",
            QuotedPrefix::Utf8,
            linux,
            Some((0x24, Size::B1, false)),
        );
        for bad in ["é".as_bytes(), b"\\u00e9", b"ab", b"\xff", b""] {
            check_char(bad, QuotedPrefix::Utf8, linux, None);
        }

        // `u` (char16_t: B2, unsigned).
        check_char(
            "é".as_bytes(),
            QuotedPrefix::Utf16,
            linux,
            Some((0xe9, Size::B2, false)),
        );
        check_char(
            "貓".as_bytes(),
            QuotedPrefix::Utf16,
            linux,
            Some((0x8c93, Size::B2, false)),
        );
        check_char(
            b"\\xd800",
            QuotedPrefix::Utf16,
            linux,
            Some((0xd800, Size::B2, false)),
        );
        check_char(
            b"\\xffff",
            QuotedPrefix::Utf16,
            linux,
            Some((0xffff, Size::B2, false)),
        );
        for bad in ["😀".as_bytes(), b"\\U0001F600", b"ab", b"\xff", b""] {
            check_char(bad, QuotedPrefix::Utf16, linux, None);
        }

        // `U` (char32_t: B4, unsigned).
        check_char(
            "😀".as_bytes(),
            QuotedPrefix::Utf32,
            linux,
            Some((0x1f600, Size::B4, false)),
        );
        check_char(
            b"\\U0001F600",
            QuotedPrefix::Utf32,
            linux,
            Some((0x1f600, Size::B4, false)),
        );
        check_char(
            b"\\x110000",
            QuotedPrefix::Utf32,
            linux,
            Some((0x11_0000, Size::B4, false)),
        );
        check_char(
            b"\\xffffffff",
            QuotedPrefix::Utf32,
            linux,
            Some((0xffff_ffff, Size::B4, false)),
        );
        for bad in [b"ab".as_slice(), b"\xff", b""] {
            check_char(bad, QuotedPrefix::Utf32, linux, None);
        }

        // `L` (wchar_t: target-dependent width and signedness).
        check_char(
            "é".as_bytes(),
            QuotedPrefix::Wide,
            linux,
            Some((0xe9, Size::B4, true)),
        );
        check_char(
            "😀".as_bytes(),
            QuotedPrefix::Wide,
            linux,
            Some((0x1f600, Size::B4, true)),
        );
        check_char(
            "\\é".as_bytes(),
            QuotedPrefix::Wide,
            linux,
            Some((0xe9, Size::B4, true)),
        );
        check_char(
            b"\\xffffffff",
            QuotedPrefix::Wide,
            linux,
            Some((0xffff_ffff, Size::B4, true)),
        );
        check_char(
            b"\\xffffffff",
            QuotedPrefix::Wide,
            arm64,
            Some((0xffff_ffff, Size::B4, false)),
        );
        check_char(
            "é".as_bytes(),
            QuotedPrefix::Wide,
            win64,
            Some((0xe9, Size::B2, false)),
        );
        check_char(
            b"\\xffff",
            QuotedPrefix::Wide,
            win64,
            Some((0xffff, Size::B2, false)),
        );

        check_char("😀".as_bytes(), QuotedPrefix::Wide, win64, None);
        check_char("\\x41é".as_bytes(), QuotedPrefix::Wide, linux, None);
        check_char(b"\xff", QuotedPrefix::Wide, linux, None);
        check_char(b"", QuotedPrefix::Wide, linux, None);
        check_char(b"\\x", QuotedPrefix::Wide, linux, None);
    }

    #[test]
    fn ucn_validation() {
        let linux = TargetOptions::X86_64_LINUX;
        let p = QuotedPrefix::Utf32;

        // Allowed `< 0xA0` exceptions (`$`, `@`, `` ` ``) and boundary scalars.
        for (src, val) in [
            (b"\\u0024".as_slice(), 0x24u128),
            (b"\\u0040", 0x40),
            (b"\\u0060", 0x60),
            (b"\\u00a0", 0xa0),
            (b"\\uD7FF", 0xd7ff),
            (b"\\uE000", 0xe000),
            (b"\\U0010FFFF", 0x10_ffff),
        ] {
            check_char(src, p, linux, Some((val, Size::B4, false)));
        }

        // Disallowed `< 0xA0`, surrogates, > 0x10FFFF, and incomplete/malformed UCNs.
        for bad in [
            b"\\u0000".as_slice(),
            b"\\u0041",
            b"\\u009f",
            b"\\uD800",
            b"\\uDFFF",
            b"\\U00110000",
            b"\\u123",
            b"\\u123g",
            b"\\U0001F60",
        ] {
            check_char(bad, p, linux, None);
        }
    }
}
