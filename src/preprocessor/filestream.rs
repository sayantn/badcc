use std::iter::FusedIterator;

use super::hideset::ExpToken;
use crate::{Expansion, HeaderKind, Lexer, PpToken, Span, Whitespace};

#[derive(Debug)]
pub(super) struct FileStream {
    root: Lexer,
    includes: Vec<(Lexer, Expansion)>,
}

impl FileStream {
    pub(super) fn new(root: Lexer) -> Self {
        Self {
            root,
            includes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, lexer: Lexer, directive_span: Span) {
        self.includes.push((lexer, directive_span.enter_include()));
    }

    pub(super) fn depth(&self) -> usize {
        self.includes.len() + 1
    }

    pub(super) fn current(&self) -> &Lexer {
        self.includes
            .last()
            .map_or(&self.root, |(lexer, _)| lexer)
    }

    pub(super) fn current_mut(&mut self) -> &mut Lexer {
        self.includes
            .last_mut()
            .map_or(&mut self.root, |(lexer, _)| lexer)
    }

    pub(super) fn next_in_line(&mut self) -> Option<PpToken> {
        if let Some((lexer, expansion)) = self.includes.last_mut() {
            let mut tok = lexer.next_in_line()?;
            tok.span = tok.span.with_parent(*expansion);
            Some(tok)
        } else {
            self.root.next_in_line()
        }
    }

    pub(super) fn next_header_name(&mut self) -> Option<(HeaderKind, &'static [u8], Span)> {
        if let Some((lexer, expansion)) = self.includes.last_mut() {
            let (kind, name, span) = lexer.next_header_name()?;
            Some((kind, name, span.with_parent(*expansion)))
        } else {
            self.root.next_header_name()
        }
    }

    pub(super) fn skip_to_next_directive(&mut self) -> Option<Span> {
        if let Some((lexer, expansion)) = self.includes.last_mut() {
            Some(lexer.skip_to_next_directive()?.with_parent(*expansion))
        } else {
            self.root.skip_to_next_directive()
        }
    }

    pub(super) fn in_line(&mut self) -> InLineIter<'_> {
        InLineIter(self)
    }
}

impl Iterator for FileStream {
    type Item = PpToken;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some((lexer, expansion)) = self.includes.last_mut() {
            if let Some(mut tok) = lexer.next_token() {
                tok.span = tok.span.with_parent(*expansion);
                return Some(tok);
            }
            self.includes.pop();
        }
        self.root.next_token()
    }
}

impl FusedIterator for FileStream {}

#[derive(Debug)]
pub(super) struct InLineIter<'a>(&'a mut FileStream);

impl Iterator for InLineIter<'_> {
    type Item = PpToken;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next_in_line()
    }
}

impl FusedIterator for InLineIter<'_> {}

#[derive(Debug)]
pub(super) struct TokenSource<I: Iterator<Item: Into<ExpToken>>> {
    stack: Vec<ExpToken>,
    peeked: Option<ExpToken>,
    pub(super) pending_ws: Whitespace,
    inner: I,
}

impl<I: Iterator<Item: Into<ExpToken>>> TokenSource<I> {
    pub(super) fn new(inner: I) -> Self {
        Self {
            stack: Vec::new(),
            peeked: None,
            pending_ws: Whitespace::None,
            inner,
        }
    }

    pub(super) fn peek(&mut self) -> Option<ExpToken> {
        if let Some(&tok) = self.stack.last() {
            return Some(tok);
        }
        if self.peeked.is_none() {
            self.peeked = self.inner.next().map(Into::into);
        }
        self.peeked
    }

    pub(super) fn extend(
        &mut self,
        iter: impl IntoIterator<Item = ExpToken, IntoIter: DoubleEndedIterator>,
    ) {
        self.stack.extend(iter.into_iter().rev());
    }

    pub(super) fn pop_macro_token(&mut self) -> Option<ExpToken> {
        self.stack.pop()
    }

    pub(super) fn has_macro_tokens(&self) -> bool {
        !self.stack.is_empty()
    }

    /// Only call after `pop_macro_token()` returned `None` and a raw token was consumed
    /// (so `stack` is empty and `peeked` is `None`).
    pub(super) fn inner(&self) -> &I {
        debug_assert!(self.stack.is_empty() && self.peeked.is_none());
        &self.inner
    }

    /// Only call after `pop_macro_token()` returned `None` and a raw token was consumed
    /// (so `stack` is empty and `peeked` is `None`).
    pub(super) fn inner_mut(&mut self) -> &mut I {
        debug_assert!(self.stack.is_empty() && self.peeked.is_none());
        &mut self.inner
    }
}

impl<I: Iterator<Item: Into<ExpToken>>> Iterator for TokenSource<I> {
    type Item = ExpToken;

    fn next(&mut self) -> Option<Self::Item> {
        self.stack
            .pop()
            .or_else(|| self.peeked.take())
            .or_else(|| self.inner.next().map(Into::into))
    }
}
