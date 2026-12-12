use std::cell::{Cell, RefCell};
use std::iter::{self, zip};
use std::ops::Index;
use std::path::Path;

use hashbrown::HashMap;
use jiff::ZonedDateTime;
use log::trace;

use super::filestream::TokenSource;
use super::hideset::{ExpToken, Hideset, HidesetTable};
use super::include::{self, IncludeCtx};
use crate::{
    Expansion, Ident, PpNumber, PpToken,
    PpTokenKind::{self, *},
    Punct::*,
    QuotedData, QuotedKind, Span, Spanned, Whitespace,
};

#[derive(Debug, Clone)]
pub(super) struct Macro {
    params: Option<MacroParams>,
    body: Box<[MacroToken]>,
    pub(super) span: Span,
}

impl Macro {
    pub(super) fn parse(stream: &mut impl Iterator<Item = PpToken>, span: Span) -> Self {
        let Some(next_token) = stream.next() else {
            return Self {
                params: None,
                body: Box::default(),
                span,
            };
        };

        if next_token.kind == Punct(LParen) && !next_token.whitespace.is_space() {
            let params = crate::abort_on_error(|| parse_macro_params(stream, next_token.span));
            let body = crate::abort_on_error(|| parse_macro_body(stream, Some(&params)));

            return Self {
                params: Some(params),
                body,
                span,
            };
        }

        if !next_token.whitespace.is_space() {
            emit_warn!(span, "missing whitespace after the macro name");
        }

        let body = crate::abort_on_error(|| {
            parse_macro_body(&mut iter::once(next_token).chain(stream), None)
        });

        Self {
            params: None,
            body,
            span,
        }
    }

    pub(super) fn is_same(&self, other: &Self) -> bool {
        self.params == other.params
            && self.body.len() == other.body.len()
            && zip(&self.body, &other.body)
                .enumerate()
                .all(|(i, (a, b))| a.is_same(*b, i > 0))
    }
}

#[derive(Debug)]
pub(super) struct MacroExpansionCtx {
    pub(super) macros: HashMap<Ident, Macro>,
    hidesets: RefCell<HidesetTable>,
    counter: Cell<u32>,
    date: QuotedData,
    time: QuotedData,
}

impl MacroExpansionCtx {
    pub(super) fn new() -> Self {
        let now = ZonedDateTime::now();
        Self {
            macros: HashMap::new(),
            hidesets: RefCell::new(HidesetTable::new()),
            counter: Cell::new(0),
            date: QuotedData::intern(now.strftime("%b %e %Y").to_string().as_bytes()),
            time: QuotedData::intern(now.strftime("%H:%M:%S").to_string().as_bytes()),
        }
    }

    pub(super) fn is_defined(&self, name: Ident) -> bool {
        self.macros.contains_key(&name) || is_builtin(name)
    }

    /// Attempts to expand a single already-popped token.
    /// Returns `None` if it expanded (pushing its replacement onto `source.stack`),
    /// or `Some(token)` if it should be emitted as-is.
    pub(super) fn try_expand_token(
        &self,
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        mut token: ExpToken,
        temp: &mut Vec<ExpToken>,
    ) -> Option<ExpToken> {
        token.whitespace |= source.pending_ws.take();

        if let Ident(name) = token.kind
            && let Some(macro_) = self.macros.get(&name)
        {
            if self.is_hidden(token.hideset, name) {
                trace!("skip `{name}` (in hideset)");
                return Some(token);
            }
            let (args, rparen_hs) = if let Some(params) = &macro_.params {
                let Some(lparen) = source.peek().filter(|t| t.kind == Punct(LParen)) else {
                    return Some(token);
                };
                source.next(); // consume `(`

                let Some((args, rparen_hs)) =
                    MacroArgs::parse(source, name, macro_, &mut token.span, lparen.span, params)
                else {
                    source.pending_ws = token.whitespace & Whitespace::Space;
                    return None;
                };

                (args, Some(rparen_hs))
            } else {
                (MacroArgs::default(), None)
            };

            self.expand(macro_, name, token, rparen_hs, &args, temp);

            if temp.is_empty() {
                source.pending_ws = token.whitespace & Whitespace::Space;
            } else {
                source.extend(temp.drain(..));
            }
            return None;
        }

        if let Ident(name) = token.kind
            && let Some(kind) = self.expand_builtin(name, token.span)
        {
            token.kind = kind;
            token.hideset = Hideset::EMPTY;
        }

        Some(token)
    }

    pub(super) fn expand_tokens(
        &self,
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        out: &mut Vec<PpToken>,
    ) {
        let mut temp = Vec::new();
        while let Some(token) = source.next() {
            if let Some(token) = self.try_expand_token(source, token, &mut temp) {
                out.push(token.tok);
            }
        }
    }

    pub(super) fn expand_if_tokens(
        &self,
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        out: &mut Vec<PpToken>,
        includes: &IncludeCtx,
        current_dir: &Path,
    ) {
        let mut temp = Vec::new();
        while let Some(token) = source.next() {
            let Some(token) = self.try_expand_token(source, token, &mut temp) else {
                continue;
            };
            if token.kind == Ident(Ident::DEFINED) {
                let (is_defined, end_span) = self.eval_defined(source, token.tok);
                out.push(PpToken {
                    kind: Number(if is_defined {
                        PpNumber::ONE
                    } else {
                        PpNumber::ZERO
                    }),
                    whitespace: token.whitespace,
                    span: token.span.merge(end_span),
                });
            } else if token.kind == Ident(Ident::__HAS_INCLUDE) {
                let (found, end_span) =
                    self.eval_has_include(source, token.tok, includes, current_dir);
                out.push(PpToken {
                    kind: Number(if found { PpNumber::ONE } else { PpNumber::ZERO }),
                    whitespace: token.whitespace,
                    span: token.span.merge(end_span),
                });
            } else {
                out.push(token.tok);
            }
        }
    }

    fn is_hidden(&self, hs: Hideset, name: Ident) -> bool {
        !hs.is_empty() && self.hidesets.borrow().contains(hs, name)
    }

    fn expand(
        &self,
        macro_: &Macro,
        name: Ident,
        call_tok: ExpToken,
        rparen_hs: Option<Hideset>,
        raw_args: &MacroArgs,
        out: &mut Vec<ExpToken>,
    ) {
        debug_assert!(out.is_empty());

        trace!("expand `{name}`");

        if macro_.body.is_empty() {
            return;
        }

        let mut exp_frame = LazyFrame::new(name, call_tok.span);
        let mut expanded_args: Vec<Option<ExpandedArg>> = vec![None; raw_args.len()];
        let mut poisoned = false;

        let mut i = 0;
        let mut pending_ws = Whitespace::None;

        while i < macro_.body.len() {
            let chain_start = out.len();
            let first_op = macro_.body[i];
            let first_ws = first_op.whitespace() | pending_ws.take();
            i += 1;

            let mut lhs_body_span = first_op.span();
            let mut chain_poisoned = false;

            if !self.push_operand(first_op, &mut exp_frame, raw_args, &mut expanded_args, out) {
                poisoned = true;
                chain_poisoned = true;
            } else if out.len() > chain_start {
                out[chain_start].whitespace = first_ws;
            }

            while let Some(&MacroToken::Paste(_, paste_span)) = macro_.body.get(i) {
                i += 1;

                let rhs_op = macro_.body[i];
                i += 1;

                let rhs_start = out.len();
                if !self.push_operand(rhs_op, &mut exp_frame, raw_args, &mut expanded_args, out) {
                    poisoned = true;
                    chain_poisoned = true;
                    continue;
                }

                if chain_poisoned || out.len() == rhs_start {
                    continue;
                }

                if rhs_start == chain_start {
                    out[chain_start].whitespace = first_ws;
                    lhs_body_span = rhs_op.span();
                } else {
                    let lhs = out[rhs_start - 1];
                    let rhs = out[rhs_start];
                    let frame = exp_frame.get();
                    let span = paste_span.enter_paste(lhs.span, rhs.span, frame);
                    let secondary = [
                        lhs_body_span.with_parent(frame),
                        rhs_op.span().with_parent(frame),
                    ];
                    if let Some(pasted) = paste_tokens(lhs, rhs, span, secondary) {
                        out[rhs_start - 1] = pasted;
                        out.remove(rhs_start);
                    } else {
                        poisoned = true;
                        chain_poisoned = true;
                    }
                    lhs_body_span = lhs_body_span.merge(rhs_op.span());
                }
            }

            if out.len() == chain_start {
                pending_ws = first_ws & Whitespace::Space;
            }
        }

        if poisoned {
            out.clear();
            return;
        }

        if out.is_empty() {
            return;
        }

        out[0].whitespace = call_tok.whitespace;

        if !out
            .iter()
            .any(|t| matches!(t.kind, Ident(_) | Punct(RParen)))
        {
            return;
        }

        let mut hidesets = self.hidesets.borrow_mut();

        let base_hs = match rparen_hs {
            Some(rhs) => hidesets.intersection(call_tok.hideset, rhs),
            None => call_tok.hideset,
        };
        let hs_new = hidesets.insert(base_hs, name);

        for tok in out.iter_mut() {
            if matches!(tok.kind, Ident(_) | Punct(RParen)) {
                tok.hideset = if rparen_hs.is_some() {
                    hidesets.union(tok.hideset, hs_new)
                } else {
                    hs_new
                };
            }
        }
    }

    fn push_operand(
        &self,
        op: MacroToken,
        exp_frame: &mut LazyFrame,
        raw_args: &MacroArgs,
        expanded_args: &mut [Option<ExpandedArg>],
        out: &mut Vec<ExpToken>,
    ) -> bool {
        match op {
            MacroToken::Token(mut token) => {
                token.span = token.span.with_parent(exp_frame.get());
                out.push(ExpToken::from(token));
                true
            }
            MacroToken::VaComma(mut token) => {
                if !raw_args.va_omitted {
                    token.span = token.span.with_parent(exp_frame.get());
                    out.push(ExpToken::from(token));
                }
                true
            }
            MacroToken::RawParam(arg) => {
                out.extend_from_slice(&raw_args[arg.idx]);
                true
            }
            MacroToken::Param(arg) => {
                let raw = &raw_args[arg.idx];
                if raw.is_empty() {
                    return true;
                }
                let expanded = expanded_args[arg.idx].get_or_insert_with(|| {
                    let (buf, errored) = crate::check_errors(|| {
                        let mut src = TokenSource::new(raw.iter().copied());
                        let mut buf = Vec::new();
                        let mut temp = Vec::new();
                        while let Some(tok) = src.next() {
                            if let Some(tok) = self.try_expand_token(&mut src, tok, &mut temp) {
                                buf.push(tok);
                            }
                        }
                        buf
                    });
                    if errored {
                        ExpandedArg::Poison
                    } else {
                        ExpandedArg::Ok(buf)
                    }
                });
                match expanded {
                    ExpandedArg::Ok(tokens) => {
                        out.extend_from_slice(tokens);
                        true
                    }
                    ExpandedArg::Poison => false,
                }
            }
            MacroToken::Stringify(arg, _) => {
                let raw = &raw_args[arg.idx];
                let arg_span = match raw {
                    [] => None,
                    [only] => Some(only.span),
                    [first, .., last] => Some(first.span.merge(last.span)),
                };
                let span = arg.span.enter_stringify(arg_span, exp_frame.get());
                if let Some(tok) = stringify_tokens(raw, span) {
                    out.push(tok);
                    true
                } else {
                    false
                }
            }
            MacroToken::Paste(_, _) => unreachable!(),
        }
    }

    fn expand_builtin(&self, name: Ident, span: Span) -> Option<PpTokenKind> {
        Some(match name {
            Ident::__LINE__ => Number(PpNumber::intern(&span.root().line().to_string())),
            Ident::__FILE__ => Quoted(QuotedKind::String, span.root().file()),
            Ident::__DATE__ => Quoted(QuotedKind::String, self.date),
            Ident::__TIME__ => Quoted(QuotedKind::String, self.time),
            Ident::__STDC__ => Number(PpNumber::ONE),
            Ident::__COUNTER__ => {
                let n = self.counter.get();
                self.counter.set(n.wrapping_add(1));
                Number(PpNumber::intern(&n.to_string()))
            }
            Ident::__INCLUDE_LEVEL__ => Number(PpNumber::intern(&span.include_level().to_string())),
            _ => return None,
        })
    }

    fn eval_defined(
        &self,
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        defined_token: PpToken,
    ) -> (bool, Span) {
        let Some(first) = source.next() else {
            emit_err!(
                defined_token.span,
                "operator `defined` requires an identifier"
            );
            return (false, defined_token.span);
        };

        match first.kind {
            Ident(ident) => (self.is_defined(ident), first.span),
            Punct(LParen) => {
                let Some(token) = source.next() else {
                    emit_err!(first.span, "expected identifier after `(`");
                    return (false, first.span);
                };
                let Ident(ident) = token.kind else {
                    emit_err!(token.span, "expected identifier, found `{token}`");
                    return (false, token.span);
                };
                let Some(rparen) = source.next() else {
                    emit_err!(first.span, "missing `)` after `defined`");
                    return (false, token.span);
                };
                if rparen.kind != Punct(RParen) {
                    emit_err!(rparen.span, [first.span], "expected `)`, found `{rparen}`");
                    return (false, rparen.span);
                }
                (self.is_defined(ident), rparen.span)
            }
            _ => {
                emit_err!(first.span, "expected identifier or `(`, found `{first}`");
                (false, first.span)
            }
        }
    }

    fn eval_has_include(
        &self,
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        has_inc_token: PpToken,
        includes: &IncludeCtx,
        current_dir: &Path,
    ) -> (bool, Span) {
        let Some(lparen) = source.next() else {
            emit_err!(has_inc_token.span, "expected `(` after `__has_include`");
            return (false, has_inc_token.span);
        };
        if lparen.kind != Punct(LParen) {
            emit_err!(
                lparen.span,
                "expected `(` after `__has_include`, found `{lparen}`"
            );
            return (false, lparen.span);
        }

        let mut raw = Vec::new();
        let mut depth = 0usize;
        let rparen_span = loop {
            let Some(tok) = source.next() else {
                emit_err!(lparen.span, "missing `)` after `__has_include`");
                return (false, lparen.span);
            };
            match tok.kind {
                Punct(LParen) => depth += 1,
                Punct(RParen) if depth == 0 => break tok.span,
                Punct(RParen) => depth -= 1,
                _ => {}
            }
            raw.push(tok);
        };

        let mut expanded = Vec::new();
        let ((), errored) = crate::check_errors(|| {
            self.expand_tokens(&mut TokenSource::new(raw.into_iter()), &mut expanded);
        });
        if errored {
            return (false, rparen_span);
        }

        let full_span = has_inc_token.span.merge(rparen_span);
        let Some((kind, name, header_span)) =
            include::parse_expanded_header(&expanded, full_span, "__has_include", true)
        else {
            return (false, rparen_span);
        };

        if name.is_empty() {
            emit_err!(header_span, "empty filename in `__has_include`");
            return (false, rparen_span);
        }

        (includes.has_header(kind, &name, current_dir), rparen_span)
    }
}

pub(super) fn is_builtin(name: Ident) -> bool {
    matches!(
        name,
        Ident::__LINE__
            | Ident::__FILE__
            | Ident::__DATE__
            | Ident::__TIME__
            | Ident::__STDC__
            | Ident::__COUNTER__
            | Ident::__INCLUDE_LEVEL__
            | Ident::__HAS_INCLUDE
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MacroParams {
    names: Box<[Ident]>,
    variadic: bool,
}

#[derive(Debug, Clone)]
enum ExpandedArg {
    Ok(Vec<ExpToken>),
    Poison,
}

#[derive(Debug, Clone, Copy)]
struct MacroParam {
    idx: usize,
    whitespace: Whitespace,
    span: Span,
}

#[derive(Debug, Clone, Copy)]
enum MacroToken {
    Token(PpToken),                    // literal token
    Param(MacroParam),                 // normal parameter (needs pre-expansion)
    RawParam(MacroParam),              // parameter adjacent to `##` (unexpanded)
    Stringify(MacroParam, Whitespace), // `#param`
    Paste(Whitespace, Span),           // `##`
    VaComma(PpToken),                  // `,` in `, ## __VA_ARGS__`
}

impl MacroToken {
    fn whitespace(self) -> Whitespace {
        match self {
            Self::Token(tok) | Self::VaComma(tok) => tok.whitespace,
            Self::Param(arg) | Self::RawParam(arg) | Self::Stringify(arg, _) => arg.whitespace,
            Self::Paste(whitespace, _) => whitespace,
        }
    }

    fn span(self) -> Span {
        match self {
            Self::Token(tok) | Self::VaComma(tok) => tok.span,
            Self::Param(arg) | Self::RawParam(arg) | Self::Stringify(arg, _) => arg.span,
            Self::Paste(_, span) => span,
        }
    }

    fn is_same(self, other: Self, check_ws: bool) -> bool {
        if check_ws && self.whitespace().is_space() != other.whitespace().is_space() {
            return false;
        }

        match (self, other) {
            (Self::Token(a), Self::Token(b)) => a.kind == b.kind,
            (Self::Param(a), Self::Param(b)) | (Self::RawParam(a), Self::RawParam(b)) => {
                a.idx == b.idx
            }
            (Self::Stringify(a, wsa), Self::Stringify(b, wsb)) => a.idx == b.idx && wsa == wsb,
            (Self::Paste(_, _), Self::Paste(_, _)) | (Self::VaComma(_), Self::VaComma(_)) => true,
            _ => false,
        }
    }
}

#[derive(Debug, Default)]
struct MacroArgs {
    tokens: Vec<ExpToken>,
    offsets: Vec<usize>,
    va_omitted: bool,
}

impl MacroArgs {
    fn len(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    fn clear(&mut self) {
        self.tokens.clear();
        self.offsets.clear();
    }

    fn parse(
        source: &mut TokenSource<impl Iterator<Item: Into<ExpToken>>>,
        name: Ident,
        macro_: &Macro,
        invoc_span: &mut Span,
        lparen_span: Span,
        params: &MacroParams,
    ) -> Option<(Self, Hideset)> {
        let mut parens_depth = 0;
        let mut args = Self {
            tokens: Vec::new(),
            offsets: vec![0],
            va_omitted: false,
        };

        let rparen = loop {
            let Some(mut token) = source.next() else {
                emit_fatal!(lparen_span, "unterminated macro invocation")
            };

            match token.kind {
                Punct(LParen) => parens_depth += 1,
                Punct(RParen) => {
                    if parens_depth > 0 {
                        parens_depth -= 1;
                    } else {
                        args.offsets.push(args.tokens.len());
                        break token;
                    }
                }
                Punct(Comma)
                    if parens_depth == 0
                        && (!params.variadic || args.offsets.len() <= params.names.len()) =>
                {
                    args.offsets.push(args.tokens.len());
                    continue;
                }
                _ => {}
            }

            token.whitespace &= Whitespace::Space;
            args.tokens.push(token);
        };

        *invoc_span = invoc_span.merge(rparen.span);

        if !params.variadic && params.names.is_empty() && args.len() == 1 && args[0].is_empty() {
            args.clear();
        }
        if !check_arity(name, macro_.span, *invoc_span, params, args.len()) {
            return None;
        }
        if params.variadic {
            args.va_omitted = args.len() == params.names.len()
                || (params.names.is_empty() && args.len() == 1 && args[0].is_empty());
            if args.len() == params.names.len() {
                args.offsets.push(args.tokens.len());
            }
        }

        Some((args, rparen.hideset))
    }
}

impl Index<usize> for MacroArgs {
    type Output = [ExpToken];

    fn index(&self, idx: usize) -> &Self::Output {
        &self.tokens[self.offsets[idx]..self.offsets[idx + 1]]
    }
}

struct LazyFrame {
    name: Ident,
    call_site: Span,
    frame: Option<Expansion>,
}

impl LazyFrame {
    fn new(name: Ident, call_site: Span) -> Self {
        Self {
            name,
            call_site,
            frame: None,
        }
    }

    fn get(&mut self) -> Expansion {
        *self
            .frame
            .get_or_insert_with(|| self.call_site.enter_macro(self.name))
    }
}

fn parse_macro_params(
    stream: &mut impl Iterator<Item = PpToken>,
    lparen_span: Span,
) -> MacroParams {
    let Some(mut token) = stream.next() else {
        emit_fatal!(lparen_span, "unterminated macro parameter list")
    };

    if token.kind == Punct(RParen) {
        return MacroParams {
            names: Box::default(),
            variadic: false,
        };
    }

    let mut params: Vec<Spanned<Ident>> = Vec::new();
    let mut variadic = false;

    loop {
        if token.kind == Punct(Ellipsis) {
            variadic = true;
            match stream.next() {
                Some(PpToken {
                    kind: Punct(RParen),
                    ..
                }) => break,
                Some(next) => emit_fatal!(next.span, "expected `)` after `...`, found `{next}`"),
                None => emit_fatal!(lparen_span, "unterminated macro parameter list"),
            }
        }

        let Ident(param) = token.kind else {
            emit_fatal!(token.span, "expected parameter name, found `{token}`")
        };

        if param == Ident::__VA_ARGS__ {
            emit_err!(
                token.span,
                "`__VA_ARGS__` cannot be used as a macro parameter name"
            );
        } else if let Some(&prev) = params.iter().find(|p| p.node == param) {
            emit_err!(
                token.span,
                [prev.span],
                "duplicate macro parameter `{param}`"
            );
        } else {
            params.push(Spanned::new(param, token.span));
        }

        let Some(sep) = stream.next() else {
            emit_fatal!(lparen_span, "unterminated macro parameter list")
        };

        match sep.kind {
            Punct(RParen) => break,
            Punct(Comma) => {
                token = stream
                    .next()
                    .unwrap_or_else(|| emit_fatal!(sep.span, "expected parameter name after `,`"));
            }
            _ => emit_fatal!(sep.span, "expected `,` or `)`, found `{sep}`"),
        }
    }

    MacroParams {
        names: params.into_iter().map(|p| p.node).collect(),
        variadic,
    }
}

fn parse_macro_body(
    stream: &mut impl Iterator<Item = PpToken>,
    params: Option<&MacroParams>,
) -> Box<[MacroToken]> {
    let param_idx = |token: PpToken| {
        let Ident(ident) = token.kind else {
            return None;
        };
        let params = params?;
        if params.variadic && ident == Ident::__VA_ARGS__ {
            Some(params.names.len())
        } else {
            params.names.iter().position(|&p| p == ident)
        }
    };

    let mut body = Vec::new();

    while let Some(token) = stream.next() {
        match token.kind {
            Pound if params.is_some() => match stream.next() {
                Some(next) if let Some(idx) = param_idx(next) => {
                    body.push(MacroToken::Stringify(
                        MacroParam {
                            idx,
                            whitespace: token.whitespace,
                            span: token.span.merge(next.span),
                        },
                        next.whitespace,
                    ));
                }
                Some(next) => {
                    emit_err!(
                        token.span,
                        [next.span],
                        "`#` is not followed by a macro parameter"
                    );
                    body.push(MacroToken::Token(next));
                }
                None => {
                    emit_err!(token.span, "`#` is not followed by a macro parameter");
                    body.push(MacroToken::Token(token));
                }
            },
            DoublePound => match body.last_mut() {
                None => {
                    emit_err!(
                        token.span,
                        "`##` cannot appear at either end of a macro expansion"
                    );
                    body.push(MacroToken::Token(token));
                }
                Some(MacroToken::Paste(_, _)) => {
                    emit_err!(token.span, "`##` cannot be followed by `##`");
                }
                Some(last) => {
                    if let MacroToken::Param(arg) = *last {
                        *last = MacroToken::RawParam(arg);
                    }
                    body.push(MacroToken::Paste(token.whitespace, token.span));
                }
            },
            _ if let Some(idx) = param_idx(token) => {
                let arg = MacroParam {
                    idx,
                    whitespace: token.whitespace,
                    span: token.span,
                };
                if token.kind == Ident(Ident::__VA_ARGS__)
                    && let [rest @ .., MacroToken::Token(comma), MacroToken::Paste(_, _)] =
                        body.as_slice()
                    && comma.kind == Punct(Comma)
                    && !matches!(rest.last(), Some(MacroToken::Paste(_, _)))
                {
                    let comma = *comma;
                    body.pop();
                    body.pop();
                    body.push(MacroToken::VaComma(comma));
                    body.push(MacroToken::Param(arg));
                } else if matches!(body.last(), Some(MacroToken::Paste(_, _))) {
                    body.push(MacroToken::RawParam(arg));
                } else {
                    body.push(MacroToken::Param(arg));
                }
            }
            _ => {
                if token.kind == Ident(Ident::__VA_ARGS__) {
                    emit_warn!(
                        token.span,
                        "`__VA_ARGS__` can only appear in the expansion of a C99 variadic macro"
                    );
                }
                body.push(MacroToken::Token(token));
            }
        }
    }

    if let Some(&MacroToken::Paste(_, span)) = body.last() {
        emit_fatal!(
            span,
            "`##` cannot appear at either end of a macro expansion"
        )
    }

    body.into_boxed_slice()
}

fn check_arity(name: Ident, def_span: Span, span: Span, params: &MacroParams, got: usize) -> bool {
    let expected = params.names.len();
    if params.variadic {
        if got >= expected {
            return true;
        }
        let plural = if expected == 1 {
            "argument"
        } else {
            "arguments"
        };
        emit_err!(
            span,
            "macro `{name}` requires at least {expected} {plural}, but only {got} given"
        );
        emit_note!(def_span, "macro `{name}` defined here");
        return false;
    }

    if expected == got {
        return true;
    }

    let plural = if expected == 1 {
        "argument"
    } else {
        "arguments"
    };
    if got < expected {
        emit_err!(
            span,
            "macro `{name}` requires {expected} {plural}, but only {got} given"
        );
    } else {
        emit_err!(
            span,
            "macro `{name}` passed {got} arguments, but takes just {expected}"
        );
    }
    emit_note!(def_span, "macro `{name}` defined here");
    false
}

fn stringify_tokens(tokens: &[ExpToken], span: Span) -> Option<ExpToken> {
    let mut bytes = Vec::new();

    let mut first = true;
    for token in tokens {
        if !first && token.whitespace.is_space() {
            bytes.push(b' ');
        }
        first = false;

        if let Quoted(kind, data) = token.kind {
            bytes.extend_from_slice(kind.prefix());

            let terminator = if kind.is_string() { b"\\\"" } else { &b"'"[..] };

            bytes.extend_from_slice(terminator);
            for &b in data.as_bytes() {
                match b {
                    b'\\' => bytes.extend_from_slice(b"\\\\"),
                    b'"' => bytes.extend_from_slice(b"\\\""),
                    _ => bytes.push(b),
                }
            }
            bytes.extend_from_slice(terminator);
        } else {
            token.kind.write_bytes(&mut bytes);
        }
    }

    if !is_valid_string_body(&bytes) {
        emit_err!(
            span,
            "stringification does not produce a valid string literal"
        );
        return None;
    }

    Some(ExpToken {
        tok: PpToken {
            kind: Quoted(QuotedKind::String, QuotedData::intern(&bytes)),
            whitespace: Whitespace::None,
            span,
        },
        hideset: Hideset::EMPTY,
    })
}

fn is_valid_string_body(bytes: &[u8]) -> bool {
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => return false,
            b'\\' => {
                if bytes.get(i + 1).is_none() {
                    return false;
                }
                i += 2;
            }
            _ => i += 1,
        }
    }
    true
}

fn paste_tokens(
    lhs: ExpToken,
    rhs: ExpToken,
    span: Span,
    secondary: [Span; 2],
) -> Option<ExpToken> {
    let Some(kind) = concat_tokens(lhs.kind, rhs.kind) else {
        emit_err!(
            span,
            [secondary[0], secondary[1]],
            "pasting `{lhs}` and `{rhs}` does not give a valid preprocessing token"
        );
        return None;
    };
    trace!("paste `{lhs}` ## `{rhs}` -> `{kind}`");

    Some(ExpToken {
        tok: PpToken {
            kind,
            whitespace: lhs.whitespace,
            span,
        },
        hideset: Hideset::EMPTY,
    })
}

fn concat_tokens(lhs: PpTokenKind, rhs: PpTokenKind) -> Option<PpTokenKind> {
    Some(match (lhs, rhs) {
        (Ident(lhs), Ident(rhs)) => Ident(with_concat(lhs.as_str(), rhs.as_str(), Ident::intern)),
        (Ident(lhs), Number(rhs)) => {
            let rhs = rhs.as_str();
            if !rhs.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                return None;
            }
            Ident(with_concat(lhs.as_str(), rhs, Ident::intern))
        }
        (Ident(lhs), Quoted(kind, rhs)) if lhs.as_str() == "L" && !kind.is_wide() => {
            let kind = if kind.is_char() {
                QuotedKind::WideChar
            } else {
                QuotedKind::WideString
            };
            Quoted(kind, rhs)
        }
        (Number(lhs), Ident(rhs)) => {
            Number(with_concat(lhs.as_str(), rhs.as_str(), PpNumber::intern))
        }
        (Number(lhs), Number(rhs)) => {
            Number(with_concat(lhs.as_str(), rhs.as_str(), PpNumber::intern))
        }
        (Number(lhs), Punct(rhs @ (Plus | Minus))) => {
            let lhs = lhs.as_str();
            if !lhs.ends_with(['e', 'E', 'p', 'P']) {
                return None;
            }
            Number(with_concat(lhs, rhs.as_str(), PpNumber::intern))
        }
        (Number(lhs), Punct(Dot)) => Number(with_concat(lhs.as_str(), ".", PpNumber::intern)),
        (Punct(Dot), Number(rhs)) => {
            let rhs = rhs.as_str();
            if rhs.starts_with('.') {
                return None;
            }
            Number(with_concat(".", rhs, PpNumber::intern))
        }
        (Punct(lhs), Punct(rhs)) => Punct(match (lhs, rhs) {
            (Minus, Gt) => Arrow,
            (Plus, Plus) => PlusPlus,
            (Minus, Minus) => MinusMinus,
            (Lt, Lt) => Shl,
            (Gt, Gt) => Shr,
            (Amp, Amp) => AmpAmp,
            (Pipe, Pipe) => PipePipe,
            (Eq, Eq) => EqEq,
            (Bang, Eq) => BangEq,
            (Lt, Eq) => Le,
            (Gt, Eq) => Ge,
            (Plus, Eq) => PlusEq,
            (Minus, Eq) => MinusEq,
            (Star, Eq) => StarEq,
            (Slash, Eq) => SlashEq,
            (Percent, Eq) => PercentEq,
            (Lt, Le) | (Shl, Eq) => ShlEq,
            (Gt, Ge) | (Shr, Eq) => ShrEq,
            (Amp, Eq) => AmpEq,
            (Caret, Eq) => CaretEq,
            (Pipe, Eq) => PipeEq,
            _ => return None,
        }),
        (Pound, Pound) => DoublePound,
        _ => return None,
    })
}

fn with_concat<T>(a: &str, b: &str, f: impl FnOnce(&str) -> T) -> T {
    let mut buf = [0u8; 128];
    let len = a.len() + b.len();
    if len <= buf.len() {
        buf[..a.len()].copy_from_slice(a.as_bytes());
        buf[a.len()..len].copy_from_slice(b.as_bytes());
        f(str::from_utf8(&buf[..len]).unwrap())
    } else {
        let mut s = String::with_capacity(len);
        s.push_str(a);
        s.push_str(b);
        f(&s)
    }
}
