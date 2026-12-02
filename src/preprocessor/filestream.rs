use std::iter::FusedIterator;

use crate::{Lexer, PpToken};

#[derive(Debug)]
pub(super) struct FileStream {
    root: Lexer,
    includes: Vec<Lexer>,
}

impl FileStream {
    pub(super) fn new(root: Lexer) -> Self {
        Self {
            root,
            includes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, lexer: Lexer) {
        self.includes.push(lexer);
    }

    pub(super) fn depth(&self) -> usize {
        self.includes.len() + 1
    }

    pub(super) fn current(&self) -> &Lexer {
        self.includes.last().unwrap_or(&self.root)
    }

    pub(super) fn current_mut(&mut self) -> &mut Lexer {
        self.includes.last_mut().unwrap_or(&mut self.root)
    }

    pub(super) fn next_on_line(&mut self) -> Option<PpToken> {
        self.current_mut().next_on_line()
    }

    pub(super) fn on_line(&mut self) -> OnLineIter<'_> {
        OnLineIter(self)
    }

    pub(super) fn skip_line(&mut self) {
        while self.next_on_line().is_some() {}
    }
}

impl Iterator for FileStream {
    type Item = PpToken;

    fn next(&mut self) -> Option<Self::Item> {
        while let Some(lexer) = self.includes.last_mut() {
            if let Some(tok) = lexer.next_token() {
                return Some(tok);
            }
            self.includes.pop();
        }
        self.root.next_token()
    }
}

impl FusedIterator for FileStream {}

#[derive(Debug)]
pub(super) struct OnLineIter<'a>(&'a mut FileStream);

impl Iterator for OnLineIter<'_> {
    type Item = PpToken;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next_on_line()
    }
}

impl FusedIterator for OnLineIter<'_> {}
