mod consts;
mod filestream;
mod hideset;
mod include;
mod lexer;
mod macros;
mod token;

use std::fmt::Write as _;
use std::num::IntErrorKind;
use std::path::PathBuf;

use hashbrown::hash_map::Entry;
use log::debug;

use crate::{Ident, PpNumber, Punct, Span, TargetOptions};
use filestream::{FileStream, TokenSource};
use hideset::ExpToken;
use include::IncludeCtx;
use macros::{Macro, MacroExpansionCtx};

pub use lexer::*;
pub use token::*;

#[derive(Debug, Clone, Copy)]
struct CondFrame {
    span: Span,
    depth: usize,
    branch_taken: bool,
    seen_else: bool,
}

#[derive(Debug)]
pub struct Preprocessor {
    source: TokenSource<FileStream>,
    macros: MacroExpansionCtx,
    cond_stack: Vec<CondFrame>,
    includes: IncludeCtx,
    target: TargetOptions,

    temp: Vec<ExpToken>,
}

impl Preprocessor {
    pub fn new(root: Lexer, include_dirs: Vec<PathBuf>, target: TargetOptions) -> Self {
        Self {
            source: TokenSource::new(FileStream::new(root)),
            macros: MacroExpansionCtx::new(),
            cond_stack: Vec::new(),
            includes: IncludeCtx::new(include_dirs),
            target,

            temp: Vec::new(),
        }
    }

    /// Appends the next top-level token or complete macro expansion to `out`.
    /// Returns `false` on EOF.
    pub fn next_chunk(&mut self, out: &mut Vec<PpToken>) -> bool {
        debug_assert!(!self.source.has_macro_tokens());
        let start_len = out.len();

        while out.len() == start_len {
            let Some(token) = self.source.next() else {
                if let Some(top) = self.cond_stack.last() {
                    emit_fatal!(top.span, "unterminated `#if`");
                }
                return false;
            };

            // Catch `#if 1` left open at EOF of an `#include`d header.
            if let Some(top) = self.cond_stack.last()
                && self.source.inner().depth() < top.depth
            {
                emit_fatal!(top.span, "unterminated `#if`");
            }

            if token.kind == PpTokenKind::Pound && token.whitespace == Whitespace::Newline {
                self.handle_directive(token.span);
                self.source.inner_mut().current_mut().skip_line();
                continue;
            }

            if let Some(emitted) =
                self.macros
                    .try_expand_token(&mut self.source, token, &mut self.temp)
            {
                out.push(emitted.tok);
                break;
            }

            while let Some(token) = self.source.pop_macro_token() {
                if let Some(emitted) =
                    self.macros
                        .try_expand_token(&mut self.source, token, &mut self.temp)
                {
                    out.push(emitted.tok);
                }
            }
        }

        true
    }

    fn handle_directive(&mut self, pound_span: Span) {
        let Some(dir) = self.source.inner_mut().next_in_line() else {
            return; // null directive `#`
        };

        let dir_span = pound_span.merge(dir.span);

        let PpTokenKind::Ident(name) = dir.kind else {
            emit_err!(dir_span, "invalid preprocessing directive `#{dir}`");
            return;
        };
        match name {
            Ident::DEFINE => self.handle_define(dir_span),
            Ident::UNDEF => self.handle_undef(dir_span),
            Ident::IFDEF => self.handle_ifdef(dir_span, false),
            Ident::IFNDEF => self.handle_ifdef(dir_span, true),
            Ident::IF => self.handle_if(dir_span),
            Ident::ELIF | Ident::ELIFDEF | Ident::ELIFNDEF => self.handle_elif(dir_span, name),
            Ident::ELSE => self.handle_else(dir_span),
            Ident::ENDIF => self.handle_endif(dir_span),
            Ident::INCLUDE => self.handle_include(dir_span),
            Ident::ERROR => self.handle_error(dir_span),
            Ident::WARNING => self.handle_warning(dir_span),
            Ident::LINE => self.handle_line(dir_span),
            Ident::PRAGMA => self.handle_pragma(dir_span),
            _ => {
                emit_err!(dir_span, "invalid preprocessing directive `#{dir}`");
            }
        }
    }

    fn handle_define(&mut self, dir_span: Span) {
        let Some(name_tok) = self.source.inner_mut().next_in_line() else {
            emit_err!(dir_span, "no macro name given in `#define` directive");
            return;
        };
        let PpTokenKind::Ident(name) = name_tok.kind else {
            emit_err!(name_tok.span, "macro names must be identifiers");
            return;
        };
        if name == Ident::DEFINED {
            emit_err!(name_tok.span, "`defined` cannot be used as a macro name");
            return;
        }
        if macros::is_builtin(name) {
            emit_err!(name_tok.span, "redefining builtin macro `{name}`");
            return;
        }

        let macro_ = Macro::parse(&mut self.source.inner_mut().in_line(), name_tok.span);

        debug!("define `{name}`");

        match self.macros.macros.entry(name) {
            Entry::Vacant(slot) => {
                slot.insert(macro_);
            }
            Entry::Occupied(mut slot) => {
                if !slot.get().is_same(&macro_) {
                    emit_err!(name_tok.span, "redefinition of macro `{name}`");
                    emit_note!(slot.get().span, "previous definition was here");
                }
                slot.insert(macro_);
            }
        }
    }

    fn handle_undef(&mut self, dir_span: Span) {
        let Some(name_tok) = self.source.inner_mut().next_in_line() else {
            emit_err!(dir_span, "no macro name given in `#undef` directive");
            return;
        };
        let PpTokenKind::Ident(name) = name_tok.kind else {
            emit_err!(name_tok.span, "macro names must be identifiers");
            return;
        };
        if name == Ident::DEFINED {
            emit_err!(name_tok.span, "`defined` cannot be used as a macro name");
            return;
        }
        if macros::is_builtin(name) {
            emit_err!(name_tok.span, "undefining builtin macro `{name}`");
            return;
        }
        debug!("undef `{name}`");

        self.macros.macros.remove(&name);
        self.warn_trailing_tokens("undef");
    }

    fn handle_ifdef(&mut self, dir_span: Span, invert: bool) {
        let dir_name = if invert { Ident::IFNDEF } else { Ident::IFDEF };
        let cond = self.eval_ifdef_line(dir_span, dir_name, invert);
        self.push_cond(dir_span, cond);
    }

    fn eval_ifdef_line(&mut self, dir_span: Span, dir_name: Ident, invert: bool) -> bool {
        let Some(name_tok) = self.source.inner_mut().next_in_line() else {
            emit_fatal!(dir_span, "no macro name given in `#{dir_name}` directive");
        };
        let PpTokenKind::Ident(name) = name_tok.kind else {
            emit_fatal!(name_tok.span, "macro names must be identifiers");
        };
        self.warn_trailing_tokens(dir_name.as_str());

        let cond = self.macros.is_defined(name) ^ invert;
        debug!("#{dir_name} {name} -> {cond}");
        cond
    }

    fn handle_if(&mut self, dir_span: Span) {
        let cond = self.eval_if_line(dir_span);
        debug!("#if -> {cond}");

        self.push_cond(dir_span, cond);
    }

    fn handle_elif(&mut self, dir_span: Span, dir_name: Ident) {
        let Some(frame) = self
            .cond_stack
            .last()
            .filter(|frame| frame.depth == self.source.inner().depth())
        else {
            emit_err!(dir_span, "`#{dir_name}` without `#if`");
            return;
        };
        if frame.seen_else {
            emit_fatal!(dir_span, "`#{dir_name}` after `#else`");
        }
        // Active code guarantees an earlier branch was already taken.
        debug_assert!(frame.branch_taken);

        self.source.inner_mut().current_mut().skip_line();
        self.skip_inactive_branch();
    }

    fn handle_else(&mut self, dir_span: Span) {
        let Some(frame) = self
            .cond_stack
            .last_mut()
            .filter(|frame| frame.depth == self.source.inner().depth())
        else {
            emit_err!(dir_span, "`#else` without `#if`");
            return;
        };
        if frame.seen_else {
            emit_fatal!(dir_span, "`#else` after `#else`");
        }
        frame.seen_else = true;

        self.warn_trailing_tokens("else");
        self.skip_inactive_branch();
    }

    fn handle_endif(&mut self, dir_span: Span) {
        if self
            .cond_stack
            .pop_if(|frame| frame.depth == self.source.inner().depth())
            .is_none()
        {
            emit_err!(dir_span, "`#endif` without `#if`");
            return;
        }
        self.warn_trailing_tokens("endif");
    }

    fn push_cond(&mut self, span: Span, cond: bool) {
        let depth = self.source.inner().depth();
        self.cond_stack.push(CondFrame {
            span,
            depth,
            branch_taken: cond,
            seen_else: false,
        });
        if !cond {
            self.skip_inactive_branch();
        }
    }

    fn eval_if_line(&mut self, dir_span: Span) -> bool {
        let mut raw_tokens = Vec::new();
        crate::abort_on_error(|| {
            while let Some(tok) = self.source.inner_mut().next_in_line() {
                if tok.kind == PpTokenKind::Ident(Ident::__HAS_INCLUDE) {
                    let Some(next) = self.source.inner_mut().next_in_line() else {
                        raw_tokens.push(tok);
                        break;
                    };
                    if next.kind == PpTokenKind::Punct(Punct::LParen)
                        && let Some((kind, name, header_span)) =
                            self.source.inner_mut().next_header_name()
                    {
                        let name = name.to_vec();
                        match self.source.inner_mut().next_in_line() {
                            Some(rparen) if rparen.kind == PpTokenKind::Punct(Punct::RParen) => {
                                let found = if name.is_empty() {
                                    emit_err!(header_span, "empty filename in `__has_include`");
                                    false
                                } else {
                                    let current_path =
                                        self.source.inner().current().source().path();
                                    let current_dir = current_path.parent().unwrap();

                                    self.includes.has_header(kind, &name, current_dir)
                                };
                                raw_tokens.push(PpToken {
                                    kind: PpTokenKind::Number(if found {
                                        PpNumber::ONE
                                    } else {
                                        PpNumber::ZERO
                                    }),
                                    whitespace: tok.whitespace,
                                    span: tok.span.merge(rparen.span),
                                });
                            }
                            Some(other) => {
                                emit_err!(
                                    other.span,
                                    [next.span],
                                    "expected `)` after header name in `__has_include`, found `{other}`"
                                );
                            }
                            None => {
                                emit_err!(next.span, "missing `)` after `__has_include`");
                            }
                        }
                        continue;
                    }
                    raw_tokens.push(tok);
                    raw_tokens.push(next);
                } else {
                    raw_tokens.push(tok);
                }
            }
        });

        let current_path = self.source.inner().current().source().path();
        let current_dir = current_path.parent().unwrap();

        let mut expr_tokens = Vec::new();
        crate::abort_on_error(|| {
            self.macros.expand_if_tokens(
                &mut TokenSource::new(raw_tokens.into_iter()),
                &mut expr_tokens,
                &self.includes,
                current_dir,
            );
        });

        crate::abort_on_error(|| consts::parse(expr_tokens, dir_span, self.target))
            .expect("consts::parse emits an error whenever it returns None")
    }

    fn skip_inactive_branch(&mut self) {
        let mut nest = 0usize;

        loop {
            let Some(pound_span) = self.source.inner_mut().skip_to_next_directive() else {
                let frame = self.cond_stack.last().unwrap();
                emit_fatal!(frame.span, "unterminated `#if`");
            };

            let Some(dir) = self.source.inner_mut().next_in_line() else {
                continue;
            };
            let PpTokenKind::Ident(name) = dir.kind else {
                continue; // `at_bol == false`, next iteration raw-skips the rest of the line
            };

            let dir_span = pound_span.merge(dir.span);
            match name {
                Ident::IF | Ident::IFDEF | Ident::IFNDEF => nest += 1,
                Ident::ENDIF if nest > 0 => nest -= 1,
                Ident::ENDIF => {
                    self.warn_trailing_tokens("endif");
                    self.cond_stack.pop();
                    return;
                }
                Ident::ELSE if nest == 0 => {
                    let frame = self.cond_stack.last_mut().unwrap();
                    if frame.seen_else {
                        emit_fatal!(dir_span, "`#else` after `#else`");
                    }
                    frame.seen_else = true;

                    let take_branch = !frame.branch_taken;
                    frame.branch_taken = true;

                    self.warn_trailing_tokens("else");
                    if take_branch {
                        debug!("#else -> taking branch");
                        return;
                    }
                }
                Ident::ELIF | Ident::ELIFDEF | Ident::ELIFNDEF if nest == 0 => {
                    let (seen_else, branch_taken) = {
                        let frame = self.cond_stack.last().unwrap();
                        (frame.seen_else, frame.branch_taken)
                    };
                    if seen_else {
                        emit_fatal!(dir_span, "`#{name}` after `#else`");
                    }
                    if !branch_taken {
                        let cond = match name {
                            Ident::ELIF => self.eval_if_line(dir_span),
                            Ident::ELIFDEF => self.eval_ifdef_line(dir_span, name, false),
                            Ident::ELIFNDEF => self.eval_ifdef_line(dir_span, name, true),
                            _ => unreachable!(),
                        };
                        if cond {
                            debug!("#{name} -> taking branch");
                            self.cond_stack.last_mut().unwrap().branch_taken = true;
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn handle_include(&mut self, dir_span: Span) {
        const MAX_INCLUDE_DEPTH: usize = 200;

        let (kind, name, header_span) =
            if let Some((kind, name, span)) = self.source.inner_mut().next_header_name() {
                self.warn_trailing_tokens("include");
                (kind, name.into(), span)
            } else {
                let mut tokens = Vec::new();
                crate::abort_on_error(|| {
                    self.macros.expand_tokens(
                        &mut TokenSource::new(self.source.inner_mut().in_line()),
                        &mut tokens,
                    );
                });
                crate::abort_on_error(|| {
                    include::parse_expanded_header(&tokens, dir_span, "#include", false)
                })
                .expect("parse_expanded_header emits an error whenever it returns None")
            };

        if name.is_empty() {
            emit_err!(header_span, "empty filename in `#include`");
            return;
        }

        let include_site = dir_span.merge(header_span);
        if self.source.inner().depth() >= MAX_INCLUDE_DEPTH {
            emit_fatal!(include_site, "#include nested too deeply");
        }

        let current_path = self.source.inner().current().source().path();
        let current_dir = current_path.parent().unwrap();

        let lexer = self
            .includes
            .resolve(kind, &name, current_dir, include_site);
        if self.includes.is_pragma_once(lexer.source().file()) {
            debug!(
                "skipping `{}` (#pragma once)",
                lexer.source().path().display()
            );
        } else {
            debug!(
                "include `{}` (depth {})",
                lexer.source().path().display(),
                self.source.inner().depth() + 1
            );
            self.source.inner_mut().push(lexer, include_site);
        }
    }

    fn handle_error(&mut self, dir_span: Span) {
        let msg = self.collect_line_msg();
        if msg.is_empty() {
            emit_err!(dir_span, "#error");
        } else {
            emit_err!(dir_span, "#error {msg}");
        }
    }

    fn handle_warning(&mut self, dir_span: Span) {
        let msg = self.collect_line_msg();
        if msg.is_empty() {
            emit_warn!(dir_span, "#warning");
        } else {
            emit_warn!(dir_span, "#warning {msg}");
        }
    }

    fn collect_line_msg(&mut self) -> String {
        let mut msg = String::new();
        let mut first = true;
        for tok in self.source.inner_mut().in_line() {
            if !first && tok.whitespace.is_space() {
                msg.push(' ');
            }
            first = false;
            write!(msg, "{tok}").unwrap();
        }
        msg
    }

    fn handle_line(&mut self, dir_span: Span) {
        let mut tokens = Vec::new();
        let ((), errored) = crate::check_errors(|| {
            self.macros.expand_tokens(
                &mut TokenSource::new(self.source.inner_mut().in_line()),
                &mut tokens,
            );
        });

        if errored {
            return;
        }

        let [line_tok, rest @ ..] = tokens.as_slice() else {
            emit_err!(dir_span, "unexpected end of line after `#line`");
            return;
        };

        let PpTokenKind::Number(n) = line_tok.kind else {
            emit_err!(
                line_tok.span,
                "`{line_tok}` after `#line` is not a positive integer"
            );
            return;
        };
        let line: usize = match n.as_str().parse() {
            Ok(v @ 1..) => v,
            Err(e) if *e.kind() == IntErrorKind::PosOverflow => {
                emit_err!(line_tok.span, "`#line` number `{line_tok}` is out of range");
                return;
            }
            _ => {
                emit_err!(
                    line_tok.span,
                    "`{line_tok}` after `#line` is not a positive integer"
                );
                return;
            }
        };

        let file = match rest {
            [] => None,
            [file_tok, extra @ ..] => {
                let PpTokenKind::Quoted(QuotedKind::STRING, file) = file_tok.kind else {
                    emit_err!(file_tok.span, "`{file_tok}` is not a valid filename");
                    return;
                };
                if let Some(tok) = extra.first() {
                    emit_warn!(tok.span, "extra tokens at end of `#line` directive");
                }
                Some(file)
            }
        };
        debug!("#line {line} {file:?}");

        let lexer = self.source.inner_mut().current_mut();
        lexer
            .source()
            .push_line_override(lexer.last_line_end_phys(), line, file);
    }

    fn handle_pragma(&mut self, dir_span: Span) {
        let Some(tok) = self.source.inner_mut().next_in_line() else {
            return;
        };
        if tok.kind == PpTokenKind::Ident(Ident::ONCE) {
            let source_file = self.source.inner().current().source().file();

            debug!("#pragma once `{}`", source_file.canonical_path().display());
            if self.source.inner().depth() == 0 {
                emit_warn!(dir_span.merge(tok.span), "`#pragma once` in main file");
            }
            self.includes.mark_pragma_once(source_file);
            self.warn_trailing_tokens("pragma once");
        }
    }

    fn warn_trailing_tokens(&mut self, directive: &str) {
        if let Some(extra) = self.source.inner_mut().next_in_line() {
            emit_warn!(
                extra.span,
                "extra tokens at end of `#{directive}` directive"
            );
            self.source.inner_mut().current_mut().skip_line();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pp(src: &str) -> String {
        let mut pp = Preprocessor::new(
            Lexer::from_bytes("test.c", src.as_bytes().to_vec()),
            vec![],
            TargetOptions::X86_64_LINUX,
        );
        let mut out = Vec::new();
        let mut chunk = Vec::new();
        let mut first = true;
        while pp.next_chunk(&mut chunk) {
            for tok in chunk.drain(..) {
                if !first && tok.whitespace.is_space() {
                    out.push(b' ');
                }
                first = false;
                tok.kind.write_bytes(&mut out);
            }
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn macros_hideset_stringify_and_paste() {
        assert_eq!(pp("#define A B\n#define B A\nA\n"), "A");
        assert_eq!(pp("#define S(x) #x\nS(a  \"b\"  c)\n"), r#""a \"b\" c""#);
        assert_eq!(pp("#define CAT(a, b) a ## b\nCAT(foo, 123)\n"), "foo123");
        assert_eq!(pp("#define ID(x) x\nID()\n"), "");
    }

    #[test]
    fn conditionals_line_and_comments() {
        let src = "\
#if 0
// don't trip on apostrophe
#endif
#line 100 \"virt.c\"
__LINE__ __FILE__
";
        assert_eq!(pp(src), "100 \"virt.c\"");
    }

    #[cfg(unix)]
    #[test]
    fn weird_header_names() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("badcc_weird_hdr_{}", std::process::id()));
        let sub = dir.join("a");
        fs::create_dir_all(&sub).unwrap();

        // File literally named `abc\` (trailing backslash must not escape `"`)
        fs::write(dir.join(r"abc\"), b"int from_backslash = 1;\n").unwrap();
        // File at `a/*b.h` (`/*` inside header name must not start a block comment)
        fs::write(sub.join("*b.h"), b"int from_comment_like = 2;\n").unwrap();
        // File with a single quote in its name (`'` must not start a char literal)
        fs::write(dir.join("a'b.h"), b"int from_quote = 3;\n").unwrap();

        let main_path = dir.join("main.c");
        let src = r#"
#if __has_include("abc\") && __has_include("a/*b.h") && __has_include("a'b.h")
#include "abc\"
#include "a/*b.h"
#include "a'b.h"
#endif
"#;
        fs::write(&main_path, src).unwrap();

        let mut pp = Preprocessor::new(
            Lexer::open(&main_path).unwrap(),
            vec![],
            TargetOptions::X86_64_LINUX,
        );
        let mut out = Vec::new();
        let mut chunk = Vec::new();
        let mut first = true;
        while pp.next_chunk(&mut chunk) {
            for tok in chunk.drain(..) {
                if !first && tok.whitespace.is_space() {
                    out.push(b' ');
                }
                first = false;
                tok.kind.write_bytes(&mut out);
            }
        }

        let _ = fs::remove_dir_all(&dir);

        assert_eq!(
            String::from_utf8(out).unwrap(),
            "int from_backslash = 1; int from_comment_like = 2; int from_quote = 3;"
        );
    }
}
