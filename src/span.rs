mod diag;

use std::fmt::Debug;
use std::hash::Hash;
use std::iter::FusedIterator;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::{fs, io, iter, panic, ptr};

use hashbrown::HashMap;
use parking_lot::RwLock;

use crate::span::diag::Level;
use crate::{Ident, QuotedData};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Location {
    pub src: SourceFile,
    pub offset: usize,
    pub file: QuotedData,
    pub line: usize,
}

struct SourceFileData {
    path: Box<Path>,
    bytes: Box<[u8]>,
    line_starts: Box<[usize]>,
}

#[derive(Clone, Copy)]
pub struct SourceFile(&'static SourceFileData);

static FILE_CACHE: LazyLock<RwLock<HashMap<PathBuf, SourceFile>>> = LazyLock::new(RwLock::default);

impl SourceFile {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().canonicalize()?;

        // Fast path: already loaded.
        if let Some(&file) = FILE_CACHE.read().get(&path) {
            return Ok(file);
        }

        // Slow path: hold write lock across check + read so concurrent callers don't double-read.
        let mut cache = FILE_CACHE.write();
        if let Some(&file) = cache.get(&path) {
            return Ok(file);
        }

        let src = fs::read(&path)?;
        let file = Self::from_bytes(path.clone().into_boxed_path(), src);
        cache.insert(path, file);
        Ok(file)
    }

    fn from_bytes(path: Box<Path>, mut bytes: Vec<u8>) -> Self {
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }

        let line_starts = iter::once(0)
            .chain(memchr::memchr_iter(b'\n', &bytes).map(|i| i + 1))
            .collect();

        let data = Box::leak(Box::new(SourceFileData {
            path,
            bytes: bytes.into_boxed_slice(),
            line_starts,
        }));

        Self(data)
    }

    pub fn path(self) -> &'static Path {
        &self.0.path
    }

    pub fn bytes(self) -> &'static [u8] {
        &self.0.bytes
    }

    pub fn line_starts(self) -> &'static [usize] {
        &self.0.line_starts
    }
}

impl PartialEq for SourceFile {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for SourceFile {}

impl Hash for SourceFile {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        ptr::hash(self.0, state);
    }
}

impl Debug for SourceFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("SourceFile").field(&self.path()).finish()
    }
}

#[derive(Debug, Clone, Copy)]
enum ExpansionData {
    Macro {
        name: Ident,
        call_site: Span,
    },
    Paste {
        lhs: Span,
        rhs: Span,
        macro_frame: Expansion,
    },
    Stringify {
        arg: Option<Span>,
        macro_frame: Expansion,
    },
    Include {
        include_site: Span,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Expansion(&'static ExpansionData);

impl Expansion {
    fn alloc(data: ExpansionData) -> Self {
        Self(Box::leak(Box::new(data)))
    }

    /// Strips token-synthesis wrappers (`Paste`, `Stringify`) to the enclosing
    /// lexical frame (`Macro` or `Include`).
    fn frame(self) -> Self {
        match *self.0 {
            ExpansionData::Macro { .. } | ExpansionData::Include { .. } => self,
            ExpansionData::Paste { macro_frame, .. }
            | ExpansionData::Stringify { macro_frame, .. } => macro_frame,
        }
    }

    /// Location in the outer frame that entered this frame.
    fn parent_site(self) -> Span {
        match *self.0 {
            ExpansionData::Macro { call_site, .. } => call_site,
            ExpansionData::Include { include_site } => include_site,
            ExpansionData::Paste { macro_frame, .. }
            | ExpansionData::Stringify { macro_frame, .. } => macro_frame.parent_site(),
        }
    }
}

fn frame_depth(mut parent: Option<Expansion>) -> usize {
    let mut depth = 0;
    while let Some(exp) = parent {
        depth += 1;
        parent = exp.parent_site().parent;
    }
    depth
}

impl PartialEq for Expansion {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for Expansion {}

#[derive(Debug, Clone, Copy)]
pub struct Span {
    pub start: Location,
    pub len: usize,
    pub parent: Option<Expansion>,
}

impl Span {
    pub fn new(start: Location, len: usize) -> Self {
        Self {
            start,
            len,
            parent: None,
        }
    }

    /// Allocates a shared expansion frame for all tokens produced by a macro invocation.
    pub fn enter_macro(self, name: Ident) -> Expansion {
        Expansion::alloc(ExpansionData::Macro {
            name,
            call_site: self,
        })
    }

    /// Allocates a shared expansion frame for tokens lexed from an `#include`d file.
    pub fn enter_include(self) -> Expansion {
        Expansion::alloc(ExpansionData::Include { include_site: self })
    }

    /// Attaches a `##` paste synthesis frame to this span.
    pub fn enter_paste(self, lhs: Self, rhs: Self, macro_frame: Expansion) -> Self {
        debug_assert!(matches!(*macro_frame.0, ExpansionData::Macro { .. }));
        self.with_parent(Expansion::alloc(ExpansionData::Paste {
            lhs,
            rhs,
            macro_frame,
        }))
    }

    /// Attaches a `#` stringify synthesis frame to this span.
    pub fn enter_stringify(self, arg: Option<Self>, macro_frame: Expansion) -> Self {
        debug_assert!(matches!(*macro_frame.0, ExpansionData::Macro { .. }));
        self.with_parent(Expansion::alloc(ExpansionData::Stringify {
            arg,
            macro_frame,
        }))
    }

    /// Attaches a macro expansion frame to this span.
    pub fn with_parent(mut self, parent: Expansion) -> Self {
        self.parent = Some(parent);
        self
    }

    pub fn ancestors(self) -> impl FusedIterator<Item = Expansion> {
        iter::successors(self.parent.map(Expansion::frame), |exp| {
            exp.parent_site().parent.map(Expansion::frame)
        })
    }

    /// Outermost call-site span (needed for `__LINE__` and `__FILE__` inside macros).
    pub fn root(mut self) -> Self {
        while let Some(exp) = self.parent {
            match *exp.0 {
                ExpansionData::Include { .. } => break,
                _ => self = exp.parent_site(),
            }
        }
        self
    }

    pub fn line(self) -> usize {
        self.start.line
    }

    pub fn file(self) -> QuotedData {
        self.start.file
    }

    pub fn merge(mut self, mut other: Self) -> Self {
        if self.parent.map(Expansion::frame) != other.parent.map(Expansion::frame) {
            let mut d1 = frame_depth(self.parent);
            let mut d2 = frame_depth(other.parent);

            while d1 > d2 {
                self = self.parent.unwrap().parent_site();
                d1 -= 1;
            }
            while d2 > d1 {
                other = other.parent.unwrap().parent_site();
                d2 -= 1;
            }
            while self.parent.map(Expansion::frame) != other.parent.map(Expansion::frame) {
                self = self.parent.unwrap().parent_site();
                other = other.parent.unwrap().parent_site();
            }
        }

        if self.start.src != other.start.src {
            return self;
        }

        let start = if other.start.offset < self.start.offset {
            other.start
        } else {
            self.start
        };
        let end = (self.start.offset + self.len).max(other.start.offset + other.len);

        // Preserve `Paste`/`Stringify` on `s.merge(s)`, otherwise collapse to the shared frame.
        let parent = if self.parent == other.parent {
            self.parent
        } else {
            self.parent.map(Expansion::frame)
        };

        Self {
            start,
            len: end - start.offset,
            parent,
        }
    }

    pub fn emit_fatal(self, message: &str) -> ! {
        diag::emit_msg(self, message, Level::Error);
        exit()
    }

    pub fn emit_err(self, message: &str) {
        diag::emit_msg(self, message, Level::Error);
    }

    pub fn emit_warn(self, message: &str) {
        diag::emit_msg(self, message, Level::Warning);
    }

    pub fn emit_note(self, message: &str) {
        diag::emit_msg(self, message, Level::Note);
    }
}

pub fn exit() -> ! {
    panic::resume_unwind(Box::new(FatalError))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FatalError;
