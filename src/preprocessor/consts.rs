use std::iter::Peekable;

use super::{PpToken, PpTokenKind, QuotedKind};
use crate::{DivError, Punct, Size, Span, Spanned, TargetInt, TargetOptions, literal};

#[derive(Clone, Copy)]
enum Value {
    Int(Spanned<TargetInt>),
    Poison,
}

impl Value {
    fn new(val: TargetInt, span: Span) -> Self {
        Self::Int(Spanned::new(val, span))
    }

    fn from_opt(val: Option<TargetInt>, span: Span) -> Self {
        val.map_or(Self::Poison, |v| Self::new(v, span))
    }

    fn as_int(self) -> Option<Spanned<TargetInt>> {
        match self {
            Self::Int(val) => Some(val),
            Self::Poison => None,
        }
    }

    fn with_span(self, span: Span) -> Self {
        match self {
            Self::Int(val) => Self::Int(Spanned::new(val.node, span)),
            Self::Poison => Self::Poison,
        }
    }
}

pub(super) fn parse(
    tokens: impl IntoIterator<Item = PpToken>,
    span: Span,
    target: TargetOptions,
) -> Option<bool> {
    let mut iter = tokens.into_iter().peekable();
    if iter.peek().is_none() {
        emit_err!(span, "#if with no expression");
        return None;
    }

    let result = parse_expr(&mut iter, 0, true, target)?;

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

    result.as_int().map(|v| !v.is_zero())
}

fn parse_expr(
    tokens: &mut Peekable<impl Iterator<Item = PpToken>>,
    min_bp: u8,
    eval: bool,
    target: TargetOptions,
) -> Option<Value> {
    let size = target.long_long().size();
    let token = tokens
        .next()
        .expect("caller guarantees at least one token before parse_expr");
    let span = token.span;

    let mut lhs = match token.kind {
        PpTokenKind::Ident(_) => Value::new(TargetInt::zero(size, true), span),
        PpTokenKind::Number(number) => Value::from_opt(
            eval_int_literal(number.as_str().as_bytes(), span, size),
            span,
        ),
        PpTokenKind::Quoted(kind, data) if kind.is_char() => {
            let val = literal::eval_char_literal(data.as_bytes(), kind.is_wide(), span, target)
                .map(|c| c.cast(size, c.is_signed()));
            Value::from_opt(val, span)
        }
        PpTokenKind::Quoted(_, _) => {
            emit_err!(span, "invalid token in preprocessor expression");
            Value::Poison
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
                }) => inner.with_span(span.merge(rparen)),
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
            match rhs {
                Value::Int(rhs) => {
                    let val = match punct {
                        Punct::Plus => rhs.node,
                        Punct::Minus => {
                            let (res, ov) = rhs.overflowing_neg();
                            if eval && rhs.is_signed() && ov {
                                emit_warn!(
                                    span,
                                    [rhs.span],
                                    "integer overflow in preprocessor expression"
                                );
                            }
                            res
                        }
                        Punct::Bang => TargetInt::from_bool(rhs.is_zero(), size, true),
                        Punct::Tilde => !*rhs,
                        _ => unreachable!(),
                    };
                    Value::new(val, span.merge(rhs.span))
                }
                Value::Poison => Value::Poison,
            }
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
            let cond = lhs.as_int().map(|v| !v.is_zero());

            if tokens.peek().is_none() {
                emit_err!(q_span, "operator `?` has no right operand");
                return None;
            }
            let then_val = parse_expr(tokens, 0, eval && cond == Some(true), target)?;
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
            let else_val = parse_expr(tokens, 1, eval && cond == Some(false), target)?;

            lhs = match (lhs, then_val, else_val) {
                (Value::Int(c), Value::Int(t), Value::Int(e)) => {
                    let signed = t.is_signed() && e.is_signed();
                    let val = (if c.is_zero() { e.node } else { t.node }).cast(size, signed);
                    Value::new(val, c.span.merge(e.span))
                }
                _ => Value::Poison,
            };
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

        let rhs_eval = match (op, lhs) {
            (BinaryOp::LogicalAnd, Value::Int(l)) => eval && !l.is_zero(),
            (BinaryOp::LogicalOr, Value::Int(l)) => eval && l.is_zero(),
            (BinaryOp::LogicalAnd | BinaryOp::LogicalOr, Value::Poison) => false,
            _ => eval,
        };
        if tokens.peek().is_none() {
            emit_err!(op_span, "operator `{punct}` has no right operand");
            return None;
        }
        let rhs = parse_expr(tokens, priority + 1, rhs_eval, target)?;

        lhs = process(op, op_span, lhs, rhs, eval);
    }

    Some(lhs)
}

fn eval_int_literal(number: &[u8], span: Span, size: Size) -> Option<TargetInt> {
    if literal::is_float_number(number) {
        emit_err!(span, "floating point literal in preprocessor expression");
        return None;
    }

    let p = literal::parse_int_literal(number, span)?;

    if p.overflowed || p.value > size.unsigned_max() {
        emit_warn!(span, "integer constant is too large for its type");
    } else if p.radix == 10 && !p.unsigned && p.value > size.signed_max().cast_unsigned() {
        emit_warn!(span, "integer constant is so large that it is unsigned");
    }

    let signed = !p.unsigned && !p.overflowed && p.value <= size.signed_max().cast_unsigned();
    Some(TargetInt::from_u128_trunc(p.value, size, signed))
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

fn process(op: BinaryOp, op_span: Span, lhs: Value, rhs: Value, eval: bool) -> Value {
    use BinaryOp::*;

    let (Value::Int(lhs), Value::Int(rhs)) = (lhs, rhs) else {
        return Value::Poison;
    };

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
                        return Value::new(TargetInt::zero(size, l.is_signed()), span);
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
                            return Value::Poison;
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

    Value::new(val, span)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preprocessor::Lexer;

    fn eval_bytes(expr: &[u8], target: TargetOptions) -> Option<bool> {
        let mut src = expr.to_vec();
        src.push(b'\n');
        let mut lex = Lexer::from_bytes("expr.c", src);
        let mut toks = Vec::new();
        while let Some(t) = lex.next_token() {
            toks.push(t);
        }
        let span = toks[0].span;
        parse(toks, span, target)
    }

    fn eval(expr: &str, target: TargetOptions) -> Option<bool> {
        eval_bytes(expr.as_bytes(), target)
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
    fn target_char_and_wide_literals() {
        let linux = TargetOptions::X86_64_LINUX;
        let arm64 = TargetOptions::AARCH64_LINUX;
        let win64 = TargetOptions::X86_64_WINDOWS;

        assert_eq!(eval("'\\xff' < 0", linux), Some(true));
        assert_eq!(eval("'\\xff' < 0", arm64), Some(false));

        assert_eq!(eval("L'é' == 0xE9", linux), Some(true));
        assert_eq!(eval("L'😀' == 0x1F600", linux), Some(true));
        assert_eq!(eval("L'\\x41é' == 0xE9", linux), Some(true));
        assert_eq!(eval("L'\\é' == 0xE9", linux), Some(true));

        assert_eq!(eval("L'é' == 0xE9", win64), Some(true));
        assert_eq!(eval("L'😀'", win64), None);

        // Unsigned `wchar_t` promotes to `uintmax_t` in `#if`.
        assert_eq!(eval("L'\\xffff' > 0", win64), Some(true));
        assert_eq!(eval("L'\\xffffffff' > 0", arm64), Some(true));
        assert_eq!(eval("L'\\xffffffff' < 0", linux), Some(true));

        // Raw non-UTF-8 byte: legal in narrow char, error in wide char.
        assert_eq!(eval_bytes(b"'\xff' == -1", linux), Some(true));
        assert_eq!(eval_bytes(b"L'\xff'", linux), None);
    }

    #[test]
    fn invalid_expressions() {
        let t = TargetOptions::X86_64_LINUX;
        for expr in [
            "1 / 0",
            "1 % 0",
            "(1 / 0) / 0",
            "1 / (1 / 0)",
            "1 / 0 + 2 / 0",
            "(1 / 0) || (2 / 0)",
            "1 || ''",
            "1 ? 42 : ''",
            "1.5",
            "0x1p2",
            "08",
            "1foo",
            "()",
            "(1 + 2",
            "1 + 2)",
            "1 +",
            "+",
            "1 ? 2",
            "1 : 2",
            "1 2",
            "\"str\"",
            "''",
            "'\\x'",
            "L''",
            "L'\\x'",
        ] {
            assert_eq!(eval(expr, t), None, "expected error for `{expr}`");
        }
    }
}
