//! Source files and the spans that point into them.
//!
//! Everything the toolchain reports back to an author has to say where in the
//! source it came from. That starts here: a [`SourceMap`] owns the text of
//! every file involved in a compile, and a [`Span`] is a byte range in one of
//! those files.

use std::sync::Arc;

use thiserror::Error;

/// Identifies one file in a [`SourceMap`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(u32);

impl FileId {
    /// Makes a file id from a raw index.
    ///
    /// Ids normally come from [`SourceMap::add`]. This is here for tools and
    /// tests that read text which isn't held in a map.
    pub const fn new(index: u32) -> Self {
        Self(index)
    }

    /// The raw index behind this id.
    pub const fn index(self) -> u32 {
        self.0
    }
}

/// A half-open range of bytes, `start..end`, in one source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    /// Makes a span from byte offsets.
    ///
    /// Offsets are stored as `u32`. A [`SourceMap`] refuses files too large
    /// for that, so the clamping here only matters for text that never went
    /// through a map.
    pub fn new(file: FileId, start: usize, end: usize) -> Self {
        Self {
            file,
            start: clamp(start),
            end: clamp(end),
        }
    }

    /// The span running from the start of this one to the end of `other`.
    pub fn to(self, other: Span) -> Span {
        Span {
            file: self.file,
            start: self.start,
            end: other.end,
        }
    }

    /// The length of the span in bytes.
    pub fn len(self) -> u32 {
        self.end.saturating_sub(self.start)
    }

    /// Whether the span covers no bytes at all.
    pub fn is_empty(self) -> bool {
        self.len() == 0
    }

    /// The span as a range usable for slicing the file's text.
    pub fn range(self) -> std::ops::Range<usize> {
        self.start as usize..self.end as usize
    }
}

fn clamp(offset: usize) -> u32 {
    u32::try_from(offset).unwrap_or(u32::MAX)
}

/// A one-based line and column, for showing a position to a person.
///
/// The column counts characters, not bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCol {
    pub line: u32,
    pub column: u32,
}

/// The ways adding a file to a [`SourceMap`] can fail.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SourceError {
    #[error("{name} is too large to compile ({size} bytes; the limit is {max})", max = u32::MAX)]
    FileTooLarge { name: String, size: usize },
    #[error("too many source files")]
    TooManyFiles,
}

/// One file held by a [`SourceMap`].
#[derive(Debug)]
pub struct SourceFile {
    name: String,
    text: Arc<str>,
    line_starts: Vec<u32>,
}

impl SourceFile {
    /// The name the file was added under.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The full text of the file.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The full text of the file, to hold on to without borrowing the map.
    ///
    /// The evaluator needs this: it reads a file one object at a time and
    /// may add more files to the map before it's done.
    pub fn shared_text(&self) -> Arc<str> {
        Arc::clone(&self.text)
    }

    /// The text a span covers, if the span fits this file.
    pub fn slice(&self, span: Span) -> Option<&str> {
        self.text.get(span.range())
    }

    /// The line and column of a byte offset.
    ///
    /// An offset past the end of the file is treated as the end of the file.
    pub fn line_col(&self, offset: u32) -> LineCol {
        let offset = (offset as usize).min(self.text.len());
        let line_index = self
            .line_starts
            .partition_point(|&start| start as usize <= offset)
            .saturating_sub(1);
        let line_start = self.line_starts.get(line_index).copied().unwrap_or(0) as usize;
        let column = self
            .text
            .get(line_start..offset)
            .map_or(offset - line_start, |before| before.chars().count());

        LineCol {
            line: clamp(line_index) + 1,
            column: clamp(column) + 1,
        }
    }
}

/// Owns the text of every source file in a compile.
#[derive(Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a file and returns the id to refer to it by.
    pub fn add(
        &mut self,
        name: impl Into<String>,
        text: impl Into<String>,
    ) -> Result<FileId, SourceError> {
        let name = name.into();
        let text = text.into();

        if u32::try_from(text.len()).is_err() {
            return Err(SourceError::FileTooLarge {
                name,
                size: text.len(),
            });
        }
        let id = u32::try_from(self.files.len()).map_err(|_| SourceError::TooManyFiles)?;

        let mut line_starts = vec![0];
        line_starts.extend(
            text.bytes()
                .enumerate()
                .filter(|&(_, byte)| byte == b'\n')
                .map(|(index, _)| clamp(index + 1)),
        );

        self.files.push(SourceFile {
            name,
            text: text.into(),
            line_starts,
        });
        Ok(FileId(id))
    }

    /// How many files the map holds.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the map holds no files at all.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Every file, in the order they were added.
    pub fn files(&self) -> impl Iterator<Item = &SourceFile> {
        self.files.iter()
    }

    /// Looks up a file by id.
    pub fn get(&self, file: FileId) -> Option<&SourceFile> {
        self.files.get(file.0 as usize)
    }

    /// The text a span covers, if the span points somewhere real.
    pub fn slice(&self, span: Span) -> Option<&str> {
        self.get(span.file)?.slice(span)
    }

    /// The line and column where a span starts.
    pub fn line_col(&self, span: Span) -> Option<LineCol> {
        Some(self.get(span.file)?.line_col(span.start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_get_distinct_ids_and_keep_their_text() {
        let mut map = SourceMap::new();
        let first = map.add("first.zil", "<FIRST>").unwrap();
        let second = map.add("second.zil", "<SECOND>").unwrap();

        assert_ne!(first, second);
        assert_eq!(map.get(first).unwrap().name(), "first.zil");
        assert_eq!(map.get(second).unwrap().text(), "<SECOND>");
    }

    #[test]
    fn an_unknown_file_id_is_not_a_panic() {
        let map = SourceMap::new();
        let span = Span::new(FileId::new(7), 0, 1);

        assert!(map.get(FileId::new(7)).is_none());
        assert!(map.slice(span).is_none());
        assert!(map.line_col(span).is_none());
    }

    #[test]
    fn slicing_returns_the_text_under_a_span() {
        let mut map = SourceMap::new();
        let file = map.add("game.zil", "<ROUTINE GO ()>").unwrap();

        assert_eq!(map.slice(Span::new(file, 1, 8)), Some("ROUTINE"));
        assert_eq!(map.slice(Span::new(file, 10, 99)), None);
    }

    #[test]
    fn line_and_column_are_one_based() {
        let mut map = SourceMap::new();
        let file = map.add("game.zil", "<A>\n  <B>\n\n<C>").unwrap();
        let source = map.get(file).unwrap();

        assert_eq!(source.line_col(0), LineCol { line: 1, column: 1 });
        assert_eq!(source.line_col(2), LineCol { line: 1, column: 3 });
        assert_eq!(source.line_col(6), LineCol { line: 2, column: 3 });
        assert_eq!(source.line_col(10), LineCol { line: 3, column: 1 });
        assert_eq!(source.line_col(11), LineCol { line: 4, column: 1 });
    }

    #[test]
    fn columns_count_characters_not_bytes() {
        let mut map = SourceMap::new();
        let file = map.add("game.zil", "\"caf\u{e9}\" X").unwrap();
        let source = map.get(file).unwrap();
        let x = source.text().find('X').unwrap();

        assert_eq!(x, 8);
        assert_eq!(source.line_col(clamp(x)), LineCol { line: 1, column: 8 });
    }

    #[test]
    fn an_offset_past_the_end_lands_on_the_end() {
        let mut map = SourceMap::new();
        let file = map.add("game.zil", "<A>").unwrap();

        assert_eq!(
            map.get(file).unwrap().line_col(500),
            LineCol { line: 1, column: 4 }
        );
    }

    #[test]
    fn spans_join_and_measure() {
        let file = FileId::new(0);
        let open = Span::new(file, 4, 5);
        let close = Span::new(file, 9, 10);
        let whole = open.to(close);

        assert_eq!(whole, Span::new(file, 4, 10));
        assert_eq!(whole.len(), 6);
        assert!(!whole.is_empty());
        assert!(Span::new(file, 3, 3).is_empty());
    }
}
