use std::borrow::Cow;
use std::io;
use std::path::{Path, PathBuf};

use hashbrown::HashSet;

use super::{HeaderKind, Lexer, PpToken, PpTokenKind, QuotedKind};
use crate::{Punct, SourceFile, Span};

#[derive(Debug)]
pub(super) struct IncludeCtx {
    include_dirs: Vec<PathBuf>,
    pragma_once: HashSet<SourceFile>,
}

impl IncludeCtx {
    pub(super) fn new(include_dirs: Vec<PathBuf>) -> Self {
        Self {
            include_dirs,
            pragma_once: HashSet::new(),
        }
    }

    pub(super) fn mark_pragma_once(&mut self, file: SourceFile) {
        self.pragma_once.insert(file);
    }

    pub(super) fn is_pragma_once(&self, file: SourceFile) -> bool {
        self.pragma_once.contains(&file)
    }

    pub(super) fn resolve(
        &self,
        kind: HeaderKind,
        name: &[u8],
        current_dir: &Path,
        include_site: Span,
    ) -> Lexer {
        let rel = bytes_to_path(name)
            .unwrap_or_else(|| emit_fatal!(include_site, "non-UTF-8 path in `#include` directive"));

        self.find_header(kind, rel, current_dir, |p| try_open_header(p, include_site))
            .unwrap_or_else(|| emit_fatal!(include_site, "`{}`: file not found", rel.display()))
    }

    pub(super) fn has_header(&self, kind: HeaderKind, name: &[u8], current_dir: &Path) -> bool {
        if name.is_empty() {
            return false;
        }
        let Some(rel) = bytes_to_path(name) else {
            return false;
        };
        self.find_header(kind, rel, current_dir, |p| p.is_file().then_some(()))
            .is_some()
    }

    fn find_header<T>(
        &self,
        kind: HeaderKind,
        rel: &Path,
        current_dir: &Path,
        mut check: impl FnMut(&Path) -> Option<T>,
    ) -> Option<T> {
        if rel.is_absolute() {
            return check(rel);
        }

        // For `"..."`, check the parent directory of the current file first.
        if kind == HeaderKind::Quoted
            && let Some(found) = check(&join_dir(current_dir, rel))
        {
            return Some(found);
        }

        self.include_dirs
            .iter()
            .find_map(|dir| check(&join_dir(dir, rel)))
    }
}

pub(super) fn parse_expanded_header(
    tokens: &[PpToken],
    ctx_span: Span,
    directive: &str,
    trailing_is_err: bool,
) -> Option<(HeaderKind, Cow<'static, [u8]>, Span)> {
    match tokens {
        [tok, rest @ ..] if let PpTokenKind::Quoted(QuotedKind::String, data) = tok.kind => {
            if let Some(extra) = rest.first() {
                if trailing_is_err {
                    emit_err!(extra.span, "extra tokens in `{directive}`");
                    return None;
                }
                emit_warn!(extra.span, "extra tokens at end of `{directive}` directive");
            }
            Some((HeaderKind::Quoted, data.as_bytes().into(), tok.span))
        }
        [lt, rest @ ..] if lt.kind == PpTokenKind::Punct(Punct::Lt) => {
            // Find the *first* `>`, not `tokens.last()`, so `<a.h> <b.h>` warns instead of
            // mangling into `"a.h> <b.h"`.
            let Some(gt_idx) = rest
                .iter()
                .position(|t| t.kind == PpTokenKind::Punct(Punct::Gt))
            else {
                emit_err!(lt.span, "missing terminating `>` character");
                return None;
            };

            if let Some(extra) = rest.get(gt_idx + 1) {
                if trailing_is_err {
                    emit_err!(extra.span, "extra tokens in `{directive}`");
                    return None;
                }
                emit_warn!(extra.span, "extra tokens at end of `{directive}` directive");
            }

            let mut bytes = Vec::new();
            for (i, tok) in rest[..gt_idx].iter().enumerate() {
                if i > 0 && tok.whitespace.is_space() {
                    bytes.push(b' ');
                }
                tok.kind.write_bytes(&mut bytes);
            }

            Some((
                HeaderKind::Angled,
                bytes.into(),
                lt.span.merge(rest[gt_idx].span),
            ))
        }
        _ => {
            emit_err!(ctx_span, "`{directive}` expects \"FILENAME\" or <FILENAME>");
            None
        }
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
                io::ErrorKind::NotFound
                    | io::ErrorKind::NotADirectory
                    | io::ErrorKind::IsADirectory
            ) || (cfg!(windows)
                && err.kind() == io::ErrorKind::PermissionDenied
                && path.is_dir()) =>
        {
            None
        }
        Err(err) => emit_fatal!(span, "failed to read `{}`: {err}", path.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
