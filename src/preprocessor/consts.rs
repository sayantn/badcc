use std::iter::Peekable;

use crate::{
    DivError, PpToken, PpTokenKind, Punct, QuotedKind, Size, Span, Spanned, TargetInt,
    TargetOptions, TypeLayout,
};

pub(crate) fn parse(
    tokens: impl IntoIterator<Item = PpToken>,
    span: Span,
    target: TargetOptions,
) -> Option<bool> {
    let mut iter = tokens.into_iter().peekable();
    if iter.peek().is_none() {
        emit_err!(span, "#if with no expression");
        return None;
    }

    let Some(result) = parse_expr(&mut iter, 0, true, target) else {
        return None;
    };

    if let Some(&token) = iter.peek() {
        let span = token.span;
        match token.kind {
            PpTokenKind::Punct(Punct::RParen) => {
                emit_err!(span, "unmatched `)` in preprocessor expression");
            }
            PpTokenKind::Punct(Punct::Colon) => {
                emit_err!(span, "`:` without preceding `?`");
            }
            PpTokenKind::Ident(_)
            | PpTokenKind::Number(_)
            | PpTokenKind::Quoted(QuotedKind::Char | QuotedKind::WideChar, _)
            | PpTokenKind::Punct(Punct::LParen | Punct::Bang | Punct::Tilde) => {
                emit_err!(span, "missing binary operator before token `{token}`");
            }
            _ => emit_err!(span, "`{token}` is not allowed in preprocessor expressions"),
        }
        return None;
    }

    Some(!result.is_zero())
}

fn parse_expr(
    tokens: &mut Peekable<impl Iterator<Item = PpToken>>,
    min_bp: u8,
    eval: bool,
    target: TargetOptions,
) -> Option<Spanned<TargetInt>> {
    let size = target.long_long().size();
    let token = tokens.next()?;
    let span = token.span;

    let mut lhs = match token.kind {
        PpTokenKind::Ident(_) => Spanned::new(TargetInt::zero(size, true), span),
        PpTokenKind::Number(number) => Spanned::new(
            eval_int_literal(number.as_str().as_bytes(), span, size)?,
            span,
        ),
        PpTokenKind::Quoted(kind, data) if kind.is_char() => {
            let c = eval_char_literal(data.as_bytes(), kind.is_wide(), span, target)?;
            Spanned::new(c.cast(size, c.is_signed()), span)
        }
        PpTokenKind::Quoted(_, _) => {
            emit_err!(span, "invalid token in preprocessor expression");
            return None;
        }
        PpTokenKind::Punct(Punct::LParen) => {
            match tokens.peek().copied() {
                Some(PpToken {
                    kind: PpTokenKind::Punct(Punct::RParen),
                    span: rparen,
                    ..
                }) => {
                    emit_err!(span.merge(rparen), "missing expression between `(` and `)`");
                    return None;
                }
                None => {
                    emit_err!(span, "missing `)` in expression");
                    return None;
                }
                Some(_) => {}
            }
            let inner = parse_expr(tokens, 0, eval, target)?;
            match tokens.next() {
                Some(PpToken {
                    kind: PpTokenKind::Punct(Punct::RParen),
                    span: rparen,
                    ..
                }) => Spanned::new(inner.node, span.merge(rparen)),
                Some(tok) => {
                    emit_err!(tok.span, [span], "missing `)` in expression");
                    return None;
                }
                None => {
                    emit_err!(span, "missing `)` in expression");
                    return None;
                }
            }
        }
        PpTokenKind::Punct(punct @ (Punct::Plus | Punct::Minus | Punct::Bang | Punct::Tilde)) => {
            if tokens.peek().is_none() {
                emit_err!(span, "operator `{punct}` has no right operand");
                return None;
            }
            let rhs = parse_expr(tokens, 21, eval, target)?;
            let val = match punct {
                Punct::Plus => rhs.node,
                Punct::Minus => {
                    let (val, ov) = rhs.overflowing_neg();
                    if eval && rhs.is_signed() && ov {
                        emit_warn!(
                            span,
                            [rhs.span],
                            "integer overflow in preprocessor expression"
                        );
                    }
                    val
                }
                Punct::Bang => TargetInt::from_bool(rhs.is_zero(), size, true),
                Punct::Tilde => !*rhs,
                _ => unreachable!(),
            };
            Spanned::new(val, span.merge(rhs.span))
        }
        PpTokenKind::Punct(punct)
            if BinaryOp::from_punct(punct).is_some() || punct == Punct::Question =>
        {
            emit_err!(span, "operator `{punct}` has no left operand");
            return None;
        }
        PpTokenKind::Punct(Punct::Colon) => {
            emit_err!(span, "expected expression before `:`");
            return None;
        }
        PpTokenKind::Punct(Punct::RParen) => {
            emit_err!(span, "missing `(` in expression");
            return None;
        }
        _ => {
            emit_err!(
                span,
                "token `{token}` is not valid in preprocessor expressions"
            );
            return None;
        }
    };

    while let Some(&token) = tokens.peek() {
        let PpTokenKind::Punct(punct) = token.kind else {
            break;
        };

        if punct == Punct::Question {
            if min_bp > 1 {
                break;
            }

            let q_span = tokens.next().unwrap().span;
            let cond = !lhs.is_zero();

            if tokens.peek().is_none() {
                emit_err!(q_span, "operator `?` has no right operand");
                return None;
            }
            let then_val = parse_expr(tokens, 0, eval && cond, target)?;
            let colon_span = match tokens.next() {
                Some(PpToken {
                    kind: PpTokenKind::Punct(Punct::Colon),
                    span,
                    ..
                }) => span,
                Some(tok) => {
                    emit_err!(tok.span, [q_span], "`?` without following `:`");
                    return None;
                }
                None => {
                    emit_err!(q_span, "`?` without following `:`");
                    return None;
                }
            };
            if tokens.peek().is_none() {
                emit_err!(colon_span, "operator `:` has no right operand");
                return None;
            }
            let else_val = parse_expr(tokens, 1, eval && !cond, target)?;

            let signed = then_val.is_signed() && else_val.is_signed();
            let val = (if cond { then_val.node } else { else_val.node }).cast(size, signed);
            lhs = Spanned::new(val, lhs.span.merge(else_val.span));
            continue;
        }

        let Some(op) = BinaryOp::from_punct(punct) else {
            break;
        };

        let priority = op.priority();
        if priority < min_bp {
            break;
        }

        let op_span = tokens.next().unwrap().span;

        let rhs_eval = match op {
            BinaryOp::LogicalAnd => eval && !lhs.is_zero(),
            BinaryOp::LogicalOr => eval && lhs.is_zero(),
            _ => eval,
        };
        if tokens.peek().is_none() {
            emit_err!(op_span, "operator `{punct}` has no right operand");
            return None;
        }
        let rhs = parse_expr(tokens, priority + 1, rhs_eval, target)?;

        lhs = process(op, op_span, lhs, rhs, eval)?;
    }

    Some(lhs)
}

fn eval_int_literal(number: &[u8], span: Span, size: Size) -> Option<TargetInt> {
    let (mut number, radix) = if let Some(rest) = number
        .strip_prefix(b"0x")
        .or_else(|| number.strip_prefix(b"0X"))
    {
        if rest.iter().any(|&b| matches!(b, b'.' | b'p' | b'P')) {
            emit_err!(span, "floating point literal in preprocessor expression");
            return None;
        }
        (rest, 16)
    } else {
        if number.iter().any(|&b| matches!(b, b'.' | b'e' | b'E')) {
            emit_err!(span, "floating point literal in preprocessor expression");
            return None;
        }
        if let Some(rest) = number.strip_prefix(b"0")
            && !rest.is_empty()
        {
            (rest, 8)
        } else {
            (number, 10)
        }
    };

    let mut val = 0u128;
    let mut overflowed = false;
    let mut seen_digit = radix == 8;
    while let Some((&byte, rest)) = number.split_first() {
        let digit = match radix {
            16 => hex_digit(byte),
            10 => byte.is_ascii_digit().then(|| byte - b'0'),
            8 => matches!(byte, b'0'..=b'7').then(|| byte - b'0'),
            _ => unreachable!(),
        };
        let Some(digit) = digit else {
            break;
        };

        number = rest;
        seen_digit = true;
        let (mul_res, mul_ov) = val.overflowing_mul(radix);
        let (add_res, add_ov) = mul_res.overflowing_add(u128::from(digit));
        val = add_res;
        overflowed |= mul_ov | add_ov;
    }

    if !seen_digit {
        emit_err!(span, "invalid integer constant");
        return None;
    }

    if radix == 8 && matches!(number.first(), Some(b'8' | b'9')) {
        emit_err!(
            span,
            "invalid digit `{}` in octal constant",
            char::from(number[0])
        );
        return None;
    }

    let Some(signed) = check_suffix(number) else {
        emit_err!(span, "invalid suffix on integer constant");
        return None;
    };

    if overflowed || val > size.unsigned_max() {
        emit_warn!(span, "integer constant is too large for its type");
    } else if radix == 10 && signed && val > size.signed_max().cast_unsigned() {
        emit_warn!(span, "integer constant is so large that it is unsigned");
    }

    let signed = signed && !overflowed && val <= size.signed_max().cast_unsigned();
    Some(TargetInt::from_u128_trunc(val, size, signed))
}

fn check_suffix(suffix: &[u8]) -> Option<bool> {
    let mut i = 0;

    let mut has_u = false;
    let mut has_l = false;
    while let Some(&b) = suffix.get(i) {
        match b {
            b'u' | b'U' if !has_u => has_u = true,
            b'l' | b'L' if !has_l => {
                has_l = true;
                if suffix.get(i + 1) == Some(&b) {
                    i += 1;
                }
            }
            _ => return None,
        }
        i += 1;
    }
    Some(!has_u)
}

fn eval_char_literal(
    mut contents: &[u8],
    wide: bool,
    span: Span,
    target: TargetOptions,
) -> Option<TargetInt> {
    let layout = if wide { target.wchar_t() } else { target.int() };
    let size = layout.size();
    let signed = !wide || target.wchar_signed();

    if contents.is_empty() {
        emit_err!(span, "empty character constant");
        return None;
    }

    if wide {
        let max = u32::MAX >> (32 - size.bits());
        let mut last = 0;
        let mut count = 0usize;

        while let Some(&byte) = contents.split_off_first() {
            last = if byte == b'\\' {
                escape_sequence(&mut contents, max, span)?
            } else {
                // TODO: handle platform-specific encodings
                u32::from(byte)
            };
            count += 1;
        }

        if count > 1 {
            emit_warn!(span, "multi-character wide character constant");
        }

        Some(TargetInt::from_u128_trunc(u128::from(last), size, signed))
    } else {
        let max = u32::from(u8::MAX);
        let mut acc = 0u128;
        let mut count = 0usize;

        while let Some(&byte) = contents.split_off_first() {
            let byte = if byte == b'\\' {
                escape_sequence(&mut contents, max, span)?
            } else {
                u32::from(byte)
            };
            acc = (acc << 8) | u128::from(byte);
            count += 1;
        }

        if count == 1 {
            Some(
                TargetInt::from_u128_trunc(acc, TypeLayout::CHAR.size(), target.char_signed())
                    .cast(size, signed),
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
            Some(TargetInt::from_u128_trunc(acc, size, signed))
        }
    }
}

fn escape_sequence(bytes: &mut &[u8], max: u32, span: Span) -> Option<u32> {
    debug_assert!((u128::from(max) + 1).is_power_of_two());

    let Some((&esc, rest)) = bytes.split_first() else {
        unreachable!("lexer guarantees a byte following `\\` in quoted literals")
    };
    *bytes = rest;

    Some(match esc {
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
            let mut val = u32::from(esc - b'0');
            for _ in 0..2 {
                let Some((&next @ b'0'..=b'7', rest)) = bytes.split_first() else {
                    break;
                };
                *bytes = rest;
                val = (val << 3) | u32::from(next - b'0');
            }
            if val > max {
                emit_warn!(span, "octal escape sequence out of range");
                val &= max;
            }
            val
        }

        b'x' => {
            let mut val = 0u32;
            let mut seen_digit = false;
            let mut overflowed = false;

            while let Some((&b, rest)) = bytes.split_first()
                && let Some(digit) = hex_digit(b)
            {
                *bytes = rest;

                seen_digit = true;
                overflowed |= val > (max >> 4);
                val = ((val << 4) | u32::from(digit)) & max;
            }

            if !seen_digit {
                emit_err!(span, "`\\x` used with no following hex digits");
                return None;
            }
            if overflowed {
                emit_warn!(span, "hex escape sequence out of range");
            }

            val
        }

        other => {
            emit_warn!(
                span,
                "unknown escape sequence: `\\{}`",
                other.escape_ascii()
            );
            u32::from(other)
        }
    })
}

fn hex_digit(b: u8) -> Option<u8> {
    Some(match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => return None,
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BinaryOp {
    LogicalOr,
    LogicalAnd,
    Or,
    Xor,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

impl BinaryOp {
    fn from_punct(punct: Punct) -> Option<Self> {
        use BinaryOp::*;

        Some(match punct {
            Punct::PipePipe => LogicalOr,
            Punct::AmpAmp => LogicalAnd,
            Punct::Pipe => Or,
            Punct::Caret => Xor,
            Punct::Amp => And,
            Punct::EqEq => Eq,
            Punct::BangEq => Ne,
            Punct::Lt => Lt,
            Punct::Le => Le,
            Punct::Ge => Ge,
            Punct::Gt => Gt,
            Punct::Shl => Shl,
            Punct::Shr => Shr,
            Punct::Plus => Add,
            Punct::Minus => Sub,
            Punct::Star => Mul,
            Punct::Slash => Div,
            Punct::Percent => Rem,
            _ => return None,
        })
    }

    fn priority(self) -> u8 {
        use BinaryOp::*;

        match self {
            LogicalOr => 2,
            LogicalAnd => 3,
            Or => 4,
            Xor => 5,
            And => 6,
            Eq | Ne => 7,
            Lt | Le | Gt | Ge => 8,
            Shl | Shr => 9,
            Add | Sub => 10,
            Mul | Div | Rem => 11,
        }
    }
}

fn common_sign(lhs: TargetInt, rhs: TargetInt) -> (TargetInt, TargetInt) {
    let signed = lhs.is_signed() && rhs.is_signed();
    (lhs.cast(lhs.size(), signed), rhs.cast(rhs.size(), signed))
}

fn process(
    op: BinaryOp,
    op_span: Span,
    lhs: Spanned<TargetInt>,
    rhs: Spanned<TargetInt>,
    eval: bool,
) -> Option<Spanned<TargetInt>> {
    use BinaryOp::*;

    let span = lhs.span.merge(rhs.span);
    let size = lhs.size();
    let val = match op {
        LogicalOr => TargetInt::from_bool(!lhs.is_zero() || !rhs.is_zero(), size, true),
        LogicalAnd => TargetInt::from_bool(!lhs.is_zero() && !rhs.is_zero(), size, true),

        Shl | Shr => {
            let (val, ov) = if op == Shl {
                lhs.overflowing_shl(rhs.node)
            } else {
                lhs.overflowing_shr(rhs.node)
            };
            if eval && ov {
                if rhs.is_negative() {
                    emit_warn!(
                        rhs.span,
                        [op_span, lhs.span],
                        "negative shift count in preprocessor expression"
                    );
                } else {
                    emit_warn!(
                        rhs.span,
                        [op_span, lhs.span],
                        "shift count >= width of type in preprocessor expression"
                    );
                }
            }
            val
        }

        _ => {
            let (l, r) = common_sign(lhs.node, rhs.node);
            match op {
                Or => l | r,
                Xor => l ^ r,
                And => l & r,
                Eq => TargetInt::from_bool(l == r, size, true),
                Ne => TargetInt::from_bool(l != r, size, true),
                Lt => TargetInt::from_bool(l < r, size, true),
                Le => TargetInt::from_bool(l <= r, size, true),
                Gt => TargetInt::from_bool(l > r, size, true),
                Ge => TargetInt::from_bool(l >= r, size, true),
                Add | Sub | Mul => {
                    let (val, ov) = match op {
                        Add => l.overflowing_add(r),
                        Sub => l.overflowing_sub(r),
                        Mul => l.overflowing_mul(r),
                        _ => unreachable!(),
                    };
                    if eval && l.is_signed() && ov {
                        emit_warn!(
                            op_span,
                            [lhs.span, rhs.span],
                            "integer overflow in preprocessor expression"
                        );
                    }
                    val
                }
                Div | Rem => {
                    if !eval {
                        return Some(Spanned::new(TargetInt::zero(size, l.is_signed()), span));
                    }
                    let divided = if op == Div {
                        l.checked_div(r)
                    } else {
                        l.checked_rem(r)
                    };
                    match divided {
                        Ok(val) => val,
                        Err(DivError::ByZero) => {
                            emit_err!(op_span, [lhs.span, rhs.span], "division by zero in `#if`");
                            return None;
                        }
                        Err(DivError::SignedOverflow) => {
                            emit_warn!(
                                op_span,
                                [lhs.span, rhs.span],
                                "integer overflow in preprocessor expression"
                            );
                            if op == Div {
                                l
                            } else {
                                TargetInt::zero(size, true)
                            }
                        }
                    }
                }
                LogicalOr | LogicalAnd | Shl | Shr => unreachable!(),
            }
        }
    };

    Some(Spanned::new(val, span))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Lexer;

    fn eval(expr: &str, target: TargetOptions) -> Option<bool> {
        let mut lex = Lexer::from_bytes("expr.c", format!("{expr}\n").into_bytes());
        let mut toks = Vec::new();
        while let Some(t) = lex.next_token() {
            toks.push(t);
        }
        let span = toks[0].span;
        parse(toks, span, target)
    }

    #[test]
    fn suffixes() {
        for ok in [
            "", "u", "U", "l", "L", "ll", "LL", "ul", "UL", "ull", "ULL", "llu", "LLU",
        ] {
            assert_eq!(check_suffix(ok.as_bytes()), Some(!ok.contains(['u', 'U'])));
        }
        for bad in ["lL", "Ll", "lll", "lul", "uu", "f"] {
            assert_eq!(check_suffix(bad.as_bytes()), None);
        }
    }

    #[test]
    fn expressions_and_short_circuit() {
        let t = TargetOptions::X86_64_LINUX;
        for expr in [
            "1 + 2 * 3 == 7",
            "1 || (1 / 0)",
            "0 ? (1 / 0) : 42 == 42",
            "0x1e == 30 && 010 == 8",
            "-1 < 0 && -1 > 0U",
            "1LL << 62 == 0x4000000000000000ULL",
            "'a' == 97 && L'\\x41' == 65",
            "UNKNOWN_IDENT == 0",
        ] {
            assert_eq!(eval(expr, t), Some(true), "expected nonzero for `{expr}`");
        }
    }

    #[test]
    fn invalid_expressions() {
        let t = TargetOptions::X86_64_LINUX;
        for expr in [
            "1 / 0", "1 % 0", "1.5", "0x1p2", "08", "1foo", "()", "(1 + 2", "1 + 2)", "1 +", "+",
            "1 ? 2", "1 : 2", "1 2", "\"str\"", "''", "'\\x'",
        ] {
            assert_eq!(eval(expr, t), None, "expected error for `{expr}`");
        }
    }
}
