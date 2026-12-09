mod diag;

use std::borrow::Borrow;
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::fmt::{self, Debug, Formatter};
use std::hash::{Hash, Hasher};
use std::io::{self, Write as _};
use std::iter::FusedIterator;
use std::marker::PhantomData;
use std::ops::{Deref, DerefMut};
use std::path::{Path, PathBuf};
use std::process;
use std::{fs, iter, ptr};

use hashbrown::HashMap;

use crate::{Ident, QuotedData, lexer};
use diag::Level;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Edit {
    /// Logical byte offset immediately after the edit.
    pub(crate) logical_offset: usize,
    /// Cumulative `phys_offset - logical_offset` for logical offsets `>= logical_offset`.
    pub(crate) phys_delta: usize,
    /// Cumulative spliced newlines for logical offsets `>= logical_offset`.
    pub(crate) line_delta: usize,
    /// True if the logical byte at `logical_offset - 1` came from a 3-byte trigraph.
    pub(crate) prev_was_trigraph: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Location {
    pub src: SourceFile,
    pub offset: usize,
    pub file: QuotedData,
    pub line: usize,
}

struct SourceFileData {
    path: Box<Path>,
    raw: Box<[u8]>,
    /// `None` when `raw` contains no trigraphs or line splices (`logical == raw`).
    logical: Option<Box<[u8]>>,
    edits: Box<[Edit]>,
    line_starts: OnceCell<Box<[usize]>>,
}

#[derive(Clone, Copy)]
pub struct SourceFile(&'static SourceFileData, PhantomData<*const ()>);

thread_local! {
    static FILE_CACHE: RefCell<HashMap<PathBuf, SourceFile>> = RefCell::default();
}

impl SourceFile {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let path = path.as_ref().canonicalize()?;

        FILE_CACHE.with_borrow_mut(|cache| {
            if let Some(&file) = cache.get(&path) {
                return Ok(file);
            }

            let src = fs::read(&path)?;
            let file = Self::from_bytes(path.clone().into_boxed_path(), src);
            cache.insert(path, file);
            Ok(file)
        })
    }

    pub(crate) fn from_bytes(path: Box<Path>, mut bytes: Vec<u8>) -> Self {
        if !bytes.ends_with(b"\n") {
            bytes.push(b'\n');
        }

        let (logical, edits) = lexer::preprocess_phase12(&bytes);

        let data = Box::leak(Box::new(SourceFileData {
            path,
            raw: bytes.into_boxed_slice(),
            logical,
            edits,
            line_starts: OnceCell::new(),
        }));

        Self(data, PhantomData)
    }

    pub fn path(self) -> &'static Path {
        &self.0.path
    }

    pub fn bytes(self) -> &'static [u8] {
        &self.0.raw
    }

    pub(crate) fn logical_bytes(self) -> &'static [u8] {
        self.0.logical.as_deref().unwrap_or(&self.0.raw)
    }

    pub(crate) fn edits(self) -> &'static [Edit] {
        &self.0.edits
    }

    pub fn line_starts(self) -> &'static [usize] {
        self.0.line_starts.get_or_init(|| {
            iter::once(0)
                .chain(memchr::memchr_iter(b'\n', &self.0.raw).map(|i| i + 1))
                .collect()
        })
    }
}

impl PartialEq for SourceFile {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for SourceFile {}

impl Hash for SourceFile {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ptr::hash(self.0, state);
    }
}

impl Debug for SourceFile {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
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

    #[cold]
    pub fn emit_fatal(self, message: fmt::Arguments<'_>) -> ! {
        self.emit_fatal_with(&[], message)
    }

    #[cold]
    pub fn emit_fatal_with(self, secondary: &[Self], message: fmt::Arguments<'_>) -> ! {
        record(self, secondary, Level::Error, message);
        exit()
    }

    #[cold]
    pub fn emit_err(self, message: fmt::Arguments<'_>) {
        self.emit_err_with(&[], message);
    }

    #[cold]
    pub fn emit_err_with(self, secondary: &[Self], message: fmt::Arguments<'_>) {
        record(self, secondary, Level::Error, message);
    }

    #[cold]
    pub fn emit_warn(self, message: fmt::Arguments<'_>) {
        self.emit_warn_with(&[], message);
    }

    #[cold]
    pub fn emit_warn_with(self, secondary: &[Self], message: fmt::Arguments<'_>) {
        record(self, secondary, Level::Warning, message);
    }

    #[cold]
    pub fn emit_note(self, message: fmt::Arguments<'_>) {
        self.emit_note_with(&[], message);
    }

    #[cold]
    pub fn emit_note_with(self, secondary: &[Self], message: fmt::Arguments<'_>) {
        record(self, secondary, Level::Note, message);
    }
}

#[macro_export]
macro_rules! emit_fatal {
    ($span:expr, [$($sec:expr),* $(,)?], $($arg:tt)+) => {
        ($span).emit_fatal_with(&[$($sec),*], ::std::format_args!($($arg)+))
    };
    ($span:expr, $($arg:tt)+) => {
        ($span).emit_fatal(::std::format_args!($($arg)+))
    };
}

#[macro_export]
macro_rules! emit_err {
    ($span:expr, [$($sec:expr),* $(,)?], $($arg:tt)+) => {
        ($span).emit_err_with(&[$($sec),*], ::std::format_args!($($arg)+))
    };
    ($span:expr, $($arg:tt)+) => {
        ($span).emit_err(::std::format_args!($($arg)+))
    };
}

#[macro_export]
macro_rules! emit_warn {
    ($span:expr, [$($sec:expr),* $(,)?], $($arg:tt)+) => {
        ($span).emit_warn_with(&[$($sec),*], ::std::format_args!($($arg)+))
    };
    ($span:expr, $($arg:tt)+) => {
        ($span).emit_warn(::std::format_args!($($arg)+))
    };
}

#[macro_export]
macro_rules! emit_note {
    ($span:expr, [$($sec:expr),* $(,)?], $($arg:tt)+) => {
        ($span).emit_note_with(&[$($sec),*], ::std::format_args!($($arg)+))
    };
    ($span:expr, $($arg:tt)+) => {
        ($span).emit_note(::std::format_args!($($arg)+))
    };
}

/// Phase barrier: print summary and exit(1) if any errors occurred so far.
pub fn abort_if_errors() {
    if ERRORS.get() > 0 {
        exit();
    }
}

/// Call at the end of `main` after output is flushed to print any remaining warnings.
pub fn finish() {
    if ERRORS.get() > 0 {
        exit();
    }
    emit_summary();
}

fn emit_summary() {
    let warnings = WARNINGS.get();
    let errors = ERRORS.get();
    if warnings == 0 && errors == 0 {
        return;
    }

    let mut buf = Vec::with_capacity(64);
    let _ = diag::write_summary(&mut buf, warnings, errors);
    let _ = io::stderr().lock().write_all(&buf);
}

#[cold]
fn exit() -> ! {
    emit_summary();
    process::exit(1);
}

fn record(span: Span, secondary: &[Span], level: Level, message: fmt::Arguments<'_>) {
    match level {
        Level::Error => ERRORS.set(ERRORS.get() + 1),
        Level::Warning => WARNINGS.set(WARNINGS.get() + 1),
        Level::Note => {}
    }

    let mut buf = Vec::with_capacity(512);
    let _ = diag::write_diag(&mut buf, span, secondary, message, level);
    let _ = io::stderr().lock().write_all(&buf);
}

thread_local! {
    static ERRORS: Cell<usize> = const { Cell::new(0) };
    static WARNINGS: Cell<usize> = const { Cell::new(0) };
}

#[derive(Debug, Clone, Copy)]
pub struct Spanned<T> {
    pub node: T,
    pub span: Span,
}

impl<T> Spanned<T> {
    #[inline]
    pub const fn new(node: T, span: Span) -> Self {
        Self { node, span }
    }

    #[inline]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Spanned<U> {
        Spanned {
            node: f(self.node),
            span: self.span,
        }
    }

    #[inline]
    pub const fn as_ref(&self) -> Spanned<&T> {
        Spanned {
            node: &self.node,
            span: self.span,
        }
    }
}

impl<T> Deref for Spanned<T> {
    type Target = T;

    #[inline]
    fn deref(&self) -> &T {
        &self.node
    }
}

impl<T> DerefMut for Spanned<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut T {
        &mut self.node
    }
}

impl<T> AsRef<T> for Spanned<T> {
    #[inline]
    fn as_ref(&self) -> &T {
        &self.node
    }
}

impl<T> Borrow<T> for Spanned<T> {
    #[inline]
    fn borrow(&self) -> &T {
        &self.node
    }
}

impl<T: PartialEq> PartialEq for Spanned<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.node == other.node
    }
}

impl<T: Eq> Eq for Spanned<T> {}

impl<T: PartialOrd> PartialOrd for Spanned<T> {
    #[inline]
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        self.node.partial_cmp(&other.node)
    }
}

impl<T: Ord> Ord for Spanned<T> {
    #[inline]
    fn cmp(&self, other: &Self) -> Ordering {
        self.node.cmp(&other.node)
    }
}

impl<T: Hash> Hash for Spanned<T> {
    #[inline]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.node.hash(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_span(src: SourceFile, offset: usize, len: usize, line: usize) -> Span {
        Span::new(
            Location {
                src,
                offset,
                file: QuotedData::intern(b"t.c"),
                line,
            },
            len,
        )
    }

    #[test]
    fn merge_and_root_across_frames() {
        let src = SourceFile::from_bytes(Box::from(Path::new("t.c")), b"abcdef\n".to_vec());
        let call = mk_span(src, 0, 2, 1);
        let inc = mk_span(src, 4, 2, 1).enter_include();
        let in_inc = mk_span(src, 0, 1, 1).with_parent(inc);
        let mac = in_inc.enter_macro(Ident::intern("M"));
        let a = mk_span(src, 1, 1, 1).with_parent(mac);
        let b = mk_span(src, 3, 2, 1).with_parent(mac);

        // `root()` unwinds macros but stops at `#include`.
        assert_eq!(a.root().start.offset, in_inc.start.offset);
        assert_eq!(a.root().parent, Some(inc));

        // Same-frame merge spans [1..5); cross-frame merge walks to common ancestor.
        let m = a.merge(b);
        assert_eq!((m.start.offset, m.len), (1, 4));
        assert_eq!(call.merge(a).start.offset, 0);

        // Self-merge preserves `Paste`, distinct-span merge collapses to `mac`.
        let pasted = mk_span(src, 1, 1, 1).enter_paste(a, b, mac);
        assert_eq!(pasted.merge(pasted).parent, pasted.parent);
        assert_eq!(pasted.merge(b).parent, Some(mac));
    }
}
