mod consts;
mod filestream;
mod hideset;
mod macros;

use std::borrow::Cow;
use std::fmt::Write as _;
use std::io;
use std::num::IntErrorKind;
use std::path::{Path, PathBuf};

use hashbrown::HashSet;
use hashbrown::hash_map::Entry;
use log::debug;

use crate::{
    HeaderKind, Ident, Lexer, PpToken, PpTokenKind, Punct, QuotedKind, SourceFile, Span,
    TargetOptions, Whitespace,
};
use filestream::{FileStream, TokenSource};
use hideset::ExpToken;
use macros::{Macro, MacroExpansionCtx};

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
    ctx: MacroExpansionCtx,
    cond_stack: Vec<CondFrame>,
    include_dirs: Vec<PathBuf>,
    pragma_once: HashSet<SourceFile>,
    target: TargetOptions,

    temp: Vec<ExpToken>,
}

impl Preprocessor {
    pub fn new(root: Lexer, include_dirs: Vec<PathBuf>, target: TargetOptions) -> Self {
        Self {
            source: TokenSource::new(FileStream::new(root)),
            ctx: MacroExpansionCtx::new(),
            cond_stack: Vec::new(),
            include_dirs,
            pragma_once: HashSet::new(),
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

            let depth = self.source.inner().depth();
            self.ctx.include_level = depth;

            // Catch `#if 1` left open at EOF of an `#include`d header.
            if let Some(top) = self.cond_stack.last()
                && depth < top.depth
            {
                emit_fatal!(top.span, "unterminated `#if`");
            }

            if token.kind == PpTokenKind::Pound && token.whitespace == Whitespace::Newline {
                self.handle_directive(token.span);
                self.source.inner_mut().current_mut().skip_line();
                continue;
            }

            if let Some(emitted) =
                self.ctx
                    .try_expand_token(&mut self.source, token, &mut self.temp)
            {
                out.push(emitted.tok);
                break;
            }

            while let Some(token) = self.source.pop_macro_token() {
                if let Some(emitted) =
                    self.ctx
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

        match self.ctx.macros.entry(name) {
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

        self.ctx.macros.remove(&name);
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

        let cond = self.ctx.is_defined(name) ^ invert;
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
        let mut expr_tokens = Vec::new();
        crate::abort_on_error(|| {
            self.ctx.expand_if_tokens(
                &mut TokenSource::new(self.source.inner_mut().in_line()),
                &mut expr_tokens,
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
                    self.ctx.expand_tokens(
                        &mut TokenSource::new(self.source.inner_mut().in_line()),
                        &mut tokens,
                    );
                });
                parse_expanded_include(&tokens, dir_span)
            };

        if name.is_empty() {
            emit_fatal!(header_span, "empty filename in `#include`");
        }

        let include_site = dir_span.merge(header_span);
        if self.source.inner().depth() >= MAX_INCLUDE_DEPTH {
            emit_fatal!(include_site, "#include nested too deeply");
        }

        let lexer = self.resolve_include(kind, &name, include_site);
        if self.pragma_once.contains(&lexer.source().file()) {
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

    fn resolve_include(&self, kind: HeaderKind, name: &[u8], include_site: Span) -> Lexer {
        let rel = bytes_to_path(name)
            .unwrap_or_else(|| emit_fatal!(include_site, "non-UTF-8 path in `#include` directive"));

        if rel.is_absolute() {
            return try_open_header(rel, include_site).unwrap_or_else(|| {
                emit_fatal!(include_site, "`{}`: file not found", rel.display())
            });
        }

        // For `#include "..."`, check the parent directory of the current file first
        if kind == HeaderKind::Quoted {
            let path = self.source.inner().current().source().path();
            let parent = path.parent().unwrap();

            if let Some(lexer) = try_open_header(&join_dir(parent, rel), include_site) {
                return lexer;
            }
        }

        self.include_dirs
            .iter()
            .find_map(|dir| try_open_header(&join_dir(dir, rel), include_site))
            .unwrap_or_else(|| emit_fatal!(include_site, "`{}`: file not found", rel.display()))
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
            self.ctx.expand_tokens(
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
                let PpTokenKind::Quoted(QuotedKind::String, file) = file_tok.kind else {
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

        dir_span
            .merge(tokens.last().unwrap().span)
            .push_line_override(line, file);
    }

    fn handle_pragma(&mut self, _dir_span: Span) {
        let Some(tok) = self.source.inner_mut().next_in_line() else {
            return;
        };
        if tok.kind == PpTokenKind::Ident(Ident::ONCE) {
            let source_file = self.source.inner().current().source().file();

            debug!("#pragma once `{}`", source_file.canonical_path().display());
            if self.source.inner().depth() == 0 {
                emit_warn!(tok.span, "`#pragma once` in main file");
            }
            self.pragma_once.insert(source_file);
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

fn parse_expanded_include(
    tokens: &[PpToken],
    dir_span: Span,
) -> (HeaderKind, Cow<'static, [u8]>, Span) {
    match tokens {
        [tok, rest @ ..] if let PpTokenKind::Quoted(QuotedKind::String, data) = tok.kind => {
            if let Some(extra) = rest.first() {
                emit_warn!(extra.span, "extra tokens at end of `#include` directive");
            }
            (HeaderKind::Quoted, data.as_bytes().into(), tok.span)
        }
        [lt, rest @ ..] if lt.kind == PpTokenKind::Punct(Punct::Lt) => {
            // Find the *first* `>`, not `tokens.last()`, so `<a.h> <b.h>` warns instead of
            // mangling into `"a.h> <b.h"`.
            let Some(gt_idx) = rest
                .iter()
                .position(|t| t.kind == PpTokenKind::Punct(Punct::Gt))
            else {
                emit_fatal!(lt.span, "missing terminating `>` character");
            };

            if let Some(extra) = rest.get(gt_idx + 1) {
                emit_warn!(extra.span, "extra tokens at end of `#include` directive");
            }

            let mut bytes = Vec::new();
            for (i, tok) in rest[..gt_idx].iter().enumerate() {
                if i > 0 && tok.whitespace.is_space() {
                    bytes.push(b' ');
                }
                tok.kind.write_bytes(&mut bytes);
            }

            (
                HeaderKind::Angled,
                bytes.into(),
                lt.span.merge(rest[gt_idx].span),
            )
        }
        _ => emit_fatal!(dir_span, "`#include` expects \"FILENAME\" or <FILENAME>"),
    }
}

#[cfg_attr(
    unix,
    expect(
        clippy::unnecessary_wraps,
        reason = "returns None on non-Unix for non-UTF-8 paths"
    )
)]
fn bytes_to_path(bytes: &[u8]) -> Option<&Path> {
    cfg_select! {
        unix => {
            use std::os::unix::ffi::OsStrExt as _;
            Some(Path::new(std::ffi::OsStr::from_bytes(bytes)))
        }
        _ => str::from_utf8(bytes).ok().map(Path::new),
    }
}

fn join_dir(dir: &Path, rel: &Path) -> PathBuf {
    if dir.as_os_str().is_empty() || dir == Path::new(".") {
        rel.to_path_buf()
    } else {
        dir.join(rel)
    }
}

fn try_open_header(path: &Path, span: Span) -> Option<Lexer> {
    match Lexer::open(path) {
        Ok(src) => Some(src),
        Err(err)
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(err) => emit_fatal!(span, "failed to read `{}`: {err}", path.display()),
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
    fn join_dir_cases() {
        assert_eq!(
            join_dir(Path::new(""), Path::new("a.h")),
            PathBuf::from("a.h")
        );
        assert_eq!(
            join_dir(Path::new("."), Path::new("a.h")),
            PathBuf::from("a.h")
        );
        assert_eq!(
            join_dir(Path::new("./"), Path::new("a.h")),
            PathBuf::from("a.h")
        );
        assert_eq!(
            join_dir(Path::new("inc"), Path::new("a.h")),
            PathBuf::from("inc/a.h")
        );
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
}
