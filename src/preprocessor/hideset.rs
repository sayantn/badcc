use std::cmp::Ordering;
use std::fmt::{self, Display, Formatter};
use std::ops::{Deref, DerefMut};

use super::PpToken;
use crate::{FastIndexSet, Ident};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) struct Hideset(usize);

impl Hideset {
    pub(super) const EMPTY: Self = Self(0);

    pub(super) fn is_empty(self) -> bool {
        self == Self::EMPTY
    }
}

#[derive(Debug)]
pub(super) struct HidesetTable {
    sets: FastIndexSet<Box<[Ident]>>,
    scratch: Vec<Ident>,
}

impl Default for HidesetTable {
    fn default() -> Self {
        Self::new()
    }
}

impl HidesetTable {
    pub(super) fn new() -> Self {
        let mut sets = FastIndexSet::default();
        sets.insert(Box::from([]));
        Self {
            sets,
            scratch: Vec::new(),
        }
    }

    pub(super) fn contains(&self, hs: Hideset, ident: Ident) -> bool {
        self.sets[hs.0].contains(&ident)
    }

    pub(super) fn insert(&mut self, hs: Hideset, ident: Ident) -> Hideset {
        let slice = &self.sets[hs.0];
        let Err(idx) = slice.binary_search(&ident) else {
            return hs;
        };

        self.scratch.clear();
        self.scratch.extend_from_slice(&slice[..idx]);
        self.scratch.push(ident);
        self.scratch.extend_from_slice(&slice[idx..]);
        self.intern_scratch()
    }

    pub(super) fn union(&mut self, a: Hideset, b: Hideset) -> Hideset {
        if a.is_empty() || a == b {
            return b;
        }
        if b.is_empty() {
            return a;
        }

        let lhs = &self.sets[a.0];
        let rhs = &self.sets[b.0];

        self.scratch.clear();
        let (mut i, mut j) = (0, 0);
        while i < lhs.len() && j < rhs.len() {
            match lhs[i].cmp(&rhs[j]) {
                Ordering::Less => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                }
                Ordering::Greater => {
                    self.scratch.push(rhs[j]);
                    j += 1;
                }
                Ordering::Equal => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        self.scratch.extend_from_slice(&lhs[i..]);
        self.scratch.extend_from_slice(&rhs[j..]);
        self.intern_scratch()
    }

    pub(super) fn intersection(&mut self, a: Hideset, b: Hideset) -> Hideset {
        if a.is_empty() || b.is_empty() {
            return Hideset::EMPTY;
        }
        if a == b {
            return a;
        }

        let lhs = &self.sets[a.0];
        let rhs = &self.sets[b.0];

        self.scratch.clear();
        let (mut i, mut j) = (0, 0);
        while i < lhs.len() && j < rhs.len() {
            match lhs[i].cmp(&rhs[j]) {
                Ordering::Less => i += 1,
                Ordering::Greater => j += 1,
                Ordering::Equal => {
                    self.scratch.push(lhs[i]);
                    i += 1;
                    j += 1;
                }
            }
        }
        self.intern_scratch()
    }

    fn intern_scratch(&mut self) -> Hideset {
        if let Some(idx) = self.sets.get_index_of(self.scratch.as_slice()) {
            return Hideset(idx);
        }
        let (idx, _) = self.sets.insert_full(Box::from(self.scratch.as_slice()));
        Hideset(idx)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct ExpToken {
    pub(super) tok: PpToken,
    pub(super) hideset: Hideset,
}

impl From<PpToken> for ExpToken {
    fn from(tok: PpToken) -> Self {
        Self {
            tok,
            hideset: Hideset::EMPTY,
        }
    }
}

impl Deref for ExpToken {
    type Target = PpToken;

    fn deref(&self) -> &Self::Target {
        &self.tok
    }
}

impl DerefMut for ExpToken {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.tok
    }
}

impl Display for ExpToken {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.tok, f)
    }
}
