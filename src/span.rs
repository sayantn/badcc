mod diag;

use std::borrow::Borrow;
use std::cell::{Cell, OnceCell, RefCell};
use std::cmp::Ordering;
use std::fmt::{self, Debug, Formatter};
use std::hash::{Hash, Hasher};
use std::io::{self, Write as _};
use std::iter::FusedIterator;
use std::ops::{Deref, DerefMut};
use std::path::Path;
use std::{debug_assert_matches, fs, iter, process, ptr};

use hashbrown::HashSet;

use crate::{Ident, QuotedData};
use diag::Level;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Edit {
    /// Logical byte offset immediately after the edit.
    pub(crate) logical_offset: usize,
    /// Cumulative `phys_offset - logical_offset` for logical offsets `>= logical_offset`.
    pub(crate) phys_delta: usize,
    /// True if the logical byte at `logical_offset - 1` came from a 3-byte trigraph.
    pub(crate) prev_was_trigraph: bool,
}

struct SourceFileData {
    /// Canonical path for disk files; given path for `from_bytes`.
    path: Box<Path>,
    raw: Box<[u8]>,
    /// `None` when `raw` contains no trigraphs or line splices (`logical == raw`).
    logical: Option<Box<[u8]>>,
    edits: Box<[Edit]>,
    line_starts: OnceCell<Box<[usize]>>,
}

/// Immutable, cached file contents shared across `#include`s.
#[derive(Clone, Copy)]
pub struct SourceFile(&'static SourceFileData);

impl SourceFile {
    pub fn canonical_path(self) -> &'static Path {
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

    fn line_starts(self) -> &'static [usize] {
        self.0.line_starts.get_or_init(|| {
            iter::once(0)
                .chain(memchr::memchr_iter(b'\n', &self.0.raw).map(|i| i + 1))
                .collect()
        })
    }

    fn line_index(self, offset: usize) -> usize {
        let starts = self.line_starts();
        let last_line = starts.len() - 2;
        (starts.partition_point(|&s| s <= offset) - 1).min(last_line)
    }

    fn phys_line(self, offset: usize) -> usize {
        self.line_index(offset) + 1
    }
}

impl Borrow<Path> for SourceFile {
    fn borrow(&self) -> &Path {
        &self.0.path
    }
}

impl PartialEq for SourceFile {
    fn eq(&self, other: &Self) -> bool {
        self.0.path == other.0.path
    }
}

impl Eq for SourceFile {}

impl Hash for SourceFile {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.path.hash(state);
    }
}

impl Debug for SourceFile {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SourceFile").field(&self.0.path).finish()
    }
}

#[derive(Debug, Clone, Copy)]
struct LineOverride {
    offset: usize,
    phys_line: usize,
    logical_line: usize,
    file: QuotedData,
}

struct SourceInstanceData {
    file: SourceFile,
    path: Box<Path>,
    default_file: QuotedData,
    line_overrides: RefCell<Vec<LineOverride>>,
}

/// Handle to a single open/`#include` of a source file.
#[derive(Clone, Copy)]
pub struct SourceInstance(&'static SourceInstanceData);

thread_local! {
    static FILE_CACHE: RefCell<HashSet<SourceFile>> = RefCell::default();
    static ERRORS: Cell<usize> = Cell::default();
    static WARNINGS: Cell<usize> = Cell::default();
}

impl SourceInstance {
    pub fn open(path: impl AsRef<Path>) -> io::Result<Self> {
        let spelled = path.as_ref();
        let canon = spelled.canonicalize()?;

        let file = FILE_CACHE.with_borrow_mut(|cache| -> io::Result<SourceFile> {
            if let Some(&file) = cache.get(canon.as_path()) {
                return Ok(file);
            }

            let src = fs::read(&canon)?;
            let file = alloc_file(canon.into_boxed_path(), src);
            cache.insert(file);
            Ok(file)
        })?;

        Ok(Self::alloc(file, Box::from(spelled)))
    }

    pub fn from_bytes(path: impl AsRef<Path>, bytes: Vec<u8>) -> Self {
        let path = path.as_ref();
        let file = alloc_file(Box::from(path), bytes);
        Self::alloc(file, Box::from(path))
    }

    fn alloc(file: SourceFile, path: Box<Path>) -> Self {
        let default_file = intern_filename(path.as_os_str().as_encoded_bytes());
        Self(Box::leak(Box::new(SourceInstanceData {
            file,
            path,
            default_file,
            line_overrides: RefCell::new(Vec::new()),
        })))
    }

    pub fn file(self) -> SourceFile {
        self.0.file
    }

    pub fn path(self) -> &'static Path {
        &self.0.path
    }

    fn line_and_file(self, offset: usize) -> (usize, QuotedData) {
        let phys_line = self.0.file.phys_line(offset);
        let overrides = self.0.line_overrides.borrow();
        let idx = overrides.partition_point(|ov| ov.offset <= offset);
        if idx == 0 {
            (phys_line, self.0.default_file)
        } else {
            let ov = overrides[idx - 1];
            let line = ov.logical_line.saturating_add(phys_line - ov.phys_line);
            (line, ov.file)
        }
    }

    /// Records a `#line` directive whose terminating newline is at `nl_phys`.
    pub(crate) fn push_line_override(
        self,
        nl_phys: usize,
        logical_line: usize,
        file: Option<QuotedData>,
    ) {
        let end_idx = self.0.file.line_index(nl_phys);
        let offset = self.0.file.line_starts()[end_idx + 1];
        let phys_line = end_idx + 2;

        let mut overrides = self.0.line_overrides.borrow_mut();
        let file =
            file.unwrap_or_else(|| overrides.last().map_or(self.0.default_file, |ov| ov.file));

        overrides.push(LineOverride {
            offset,
            phys_line,
            logical_line,
            file,
        });
    }
}

impl PartialEq for SourceInstance {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for SourceInstance {}

impl Hash for SourceInstance {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ptr::hash(self.0, state);
    }
}

impl Debug for SourceInstance {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SourceInstance").field(&self.0.path).finish()
    }
}

fn alloc_file(path: Box<Path>, mut bytes: Vec<u8>) -> SourceFile {
    if !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }

    assert!(
        u32::try_from(bytes.len()).is_ok(),
        "source file exceeds 4GiB limit"
    );

    let (logical, edits) = crate::preprocessor::preprocess_phase12(&bytes);

    SourceFile(Box::leak(Box::new(SourceFileData {
        path,
        raw: bytes.into_boxed_slice(),
        logical,
        edits,
        line_starts: OnceCell::new(),
    })))
}

fn intern_filename(raw: &[u8]) -> QuotedData {
    if !raw.iter().any(|&b| matches!(b, b'\\' | b'"' | b'\n')) {
        return QuotedData::intern(raw);
    }

    let mut buf = Vec::with_capacity(raw.len() + 4);
    for &b in raw {
        match b {
            b'\\' => buf.extend_from_slice(b"\\\\"),
            b'"' => buf.extend_from_slice(b"\\\""),
            b'\n' => buf.extend_from_slice(b"\\n"),
            _ => buf.push(b),
        }
    }
    QuotedData::intern(&buf)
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

    fn data(self) -> ExpansionData {
        *self.0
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

impl PartialEq for Expansion {
    fn eq(&self, other: &Self) -> bool {
        ptr::eq(self.0, other.0)
    }
}

impl Eq for Expansion {}

impl Hash for Expansion {
    fn hash<H: Hasher>(&self, state: &mut H) {
        ptr::hash(self.0, state);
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    src: SourceInstance,
    parent: Option<Expansion>,
    offset: u32,
    len: u32,
}

#[inline]
fn to_u32(n: usize) -> u32 {
    debug_assert!(u32::try_from(n).is_ok());
    #[expect(
        clippy::cast_possible_truncation,
        reason = "file length is bounded by u32::MAX"
    )]
    {
        n as u32
    }
}

impl Span {
    pub fn new(src: SourceInstance, offset: usize, len: usize) -> Self {
        Self {
            src,
            parent: None,
            offset: to_u32(offset),
            len: to_u32(len),
        }
    }

    #[inline]
    pub fn offset(self) -> usize {
        self.offset as usize
    }

    #[inline]
    pub fn len(self) -> usize {
        self.len as usize
    }

    #[inline]
    pub fn is_empty(self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn end(self) -> usize {
        self.offset() + self.len()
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
        debug_assert_matches!(macro_frame.data(), ExpansionData::Macro { .. });
        self.with_parent(Expansion::alloc(ExpansionData::Paste {
            lhs,
            rhs,
            macro_frame,
        }))
    }

    /// Attaches a `#` stringify synthesis frame to this span.
    pub fn enter_stringify(self, arg: Option<Self>, macro_frame: Expansion) -> Self {
        debug_assert_matches!(macro_frame.data(), ExpansionData::Macro { .. });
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

    pub fn include_level(self) -> usize {
        self.ancestors()
            .filter(|e| matches!(e.data(), ExpansionData::Include { .. }))
            .count()
    }

    /// Outermost call-site span (needed for `__LINE__` and `__FILE__` inside macros).
    pub fn root(mut self) -> Self {
        while let Some(exp) = self.parent {
            match exp.data() {
                ExpansionData::Include { .. } => break,
                _ => self = exp.parent_site(),
            }
        }
        self
    }

    pub fn line(self) -> usize {
        self.line_and_file().0
    }

    pub fn file(self) -> QuotedData {
        self.line_and_file().1
    }

    fn line_and_file(self) -> (usize, QuotedData) {
        self.src.line_and_file(self.offset())
    }

    fn physical_line_range(self) -> (usize, usize) {
        let file = self.src.file();
        let starts = file.line_starts();
        let last_line = starts.len() - 2;
        let start = file.line_index(self.offset());
        let end = if self.is_empty() {
            start
        } else {
            (starts.partition_point(|&s| s < self.end()) - 1).min(last_line)
        };
        (start, end)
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

        if self.src != other.src {
            return self;
        }

        let start = self.offset.min(other.offset);
        let end = (self.offset + self.len).max(other.offset + other.len);

        let parent = if self.parent == other.parent {
            self.parent
        } else {
            self.parent.map(Expansion::frame)
        };

        Self {
            src: self.src,
            parent,
            offset: start,
            len: end - start,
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

/// Runs `f` and exits if it emitted any new errors (ignoring earlier unrelated errors).
pub fn abort_on_error<T>(f: impl FnOnce() -> T) -> T {
    let before = ERRORS.get();
    let res = f();
    if ERRORS.get() > before {
        exit();
    }
    res
}

pub fn check_errors<T>(f: impl FnOnce() -> T) -> (T, bool) {
    let before = ERRORS.get();
    let res = f();
    (res, ERRORS.get() > before)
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
    buf.push(b'\n');
    let _ = diag::write_summary(&mut buf, warnings, errors);
    let _ = io::stderr().lock().write_all(&buf);
}

#[cold]
fn exit() -> ! {
    emit_summary();
    process::exit(1);
}

fn record(span: Span, secondary: &[Span], level: Level, message: fmt::Arguments<'_>) {
    let had_diag = ERRORS.get() + WARNINGS.get() > 0;
    match level {
        Level::Error => ERRORS.set(ERRORS.get() + 1),
        Level::Warning => WARNINGS.set(WARNINGS.get() + 1),
        Level::Note => {}
    }

    let mut buf = Vec::with_capacity(512);
    if level != Level::Note && had_diag {
        buf.push(b'\n');
    }
    let _ = diag::write_diag(&mut buf, span, secondary, message, level);

    if cfg!(test) {
        // emit via eprintln! so that libtest can capture the output
        eprint!("{}", String::from_utf8_lossy_owned(buf));
    } else {
        let _ = io::stderr().lock().write_all(&buf);
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Spanned<T> {
    pub node: T,
    pub span: Span,
}

impl<T> Spanned<T> {
    #[inline]
    pub fn new(node: T, span: Span) -> Self {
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
    pub fn as_ref(&self) -> Spanned<&T> {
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

    #[test]
    fn span_size() {
        assert_eq!(size_of::<Span>(), 2 * size_of::<usize>() + 8);
    }

    #[test]
    fn intern_filename_escaping() {
        assert_eq!(intern_filename(b"a/b.c").as_bytes(), b"a/b.c");
        assert_eq!(intern_filename(b"a\\b\"c\nd").as_bytes(), br#"a\\b\"c\nd"#);
    }

    fn mk_span(src: SourceInstance, offset: usize, len: usize) -> Span {
        Span::new(src, offset, len)
    }

    #[test]
    fn merge_and_root_across_frames() {
        let src = SourceInstance::from_bytes("t.c", b"abcdef\n".to_vec());
        let call = mk_span(src, 0, 2);
        let inc = mk_span(src, 4, 2).enter_include();
        let in_inc = mk_span(src, 0, 1).with_parent(inc);
        let mac = in_inc.enter_macro(Ident::intern("M"));
        let a = mk_span(src, 1, 1).with_parent(mac);
        let b = mk_span(src, 3, 2).with_parent(mac);

        // `root()` unwinds macros but stops at `#include`.
        assert_eq!(a.root().offset(), in_inc.offset());
        assert_eq!(a.root().parent, Some(inc));

        // Same-frame merge spans [1..5); cross-frame merge walks to common ancestor.
        let m = a.merge(b);
        assert_eq!((m.offset(), m.len()), (1, 4));
        assert_eq!(call.merge(a).offset(), 0);

        // Self-merge preserves `Paste`, distinct-span merge collapses to `mac`.
        let pasted = mk_span(src, 1, 1).enter_paste(a, b, mac);
        assert_eq!(pasted.merge(pasted).parent, pasted.parent);
        assert_eq!(pasted.merge(b).parent, Some(mac));
    }
}
