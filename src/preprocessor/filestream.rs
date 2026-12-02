use std::iter::FusedIterator;

use crate::{Expansion, Lexer, PpToken, Span};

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
        self.includes.last().map_or(&self.root, |(lexer, _)| lexer)
    }

    pub(super) fn current_mut(&mut self) -> &mut Lexer {
        self.includes
            .last_mut()
            .map_or(&mut self.root, |(lexer, _)| lexer)
    }

    pub(super) fn next_on_line(&mut self) -> Option<PpToken> {
        if let Some((lexer, expansion)) = self.includes.last_mut() {
            let mut tok = lexer.next_on_line()?;
            tok.span = tok.span.with_parent(*expansion);
            Some(tok)
        } else {
            self.root.next_on_line()
        }
    }

    pub(super) fn skip_line(&mut self) {
        while self.next_on_line().is_some() {}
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
