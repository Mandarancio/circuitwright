//! Byte spans and line/column mapping for diagnostics.

/// A half-open byte range `[start, end)` into the text of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    /// Which of the project's files, as an index into
    /// [`crate::project::ProjectFiles::files`]; 0 for a text on its own.
    pub file: u32,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end, file: 0 }
    }

    /// The same range in another file.
    pub fn in_file(self, file: u32) -> Self {
        Self { file, ..self }
    }

    /// From the start of this span to `end`.
    pub fn to(self, end: usize) -> Self {
        Self { end: end.max(self.end), ..self }
    }

    pub fn len(&self) -> usize {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Maps byte offsets to 1-based (line, column) pairs.
#[derive(Debug, Clone)]
pub struct LineMap {
    /// Start offset of each line (index 0 = first line).
    line_starts: Vec<usize>,
}

impl LineMap {
    pub fn new(src: &str) -> Self {
        let mut line_starts = vec![0];
        for (i, b) in src.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push(i + 1);
            }
        }
        Self { line_starts }
    }

    /// 1-based (line, column) for a byte offset.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        // Binary search for the greatest line_start <= offset.
        let idx = self
            .line_starts
            .partition_point(|&s| s <= offset)
            .saturating_sub(1);
        (idx + 1, offset - self.line_starts[idx] + 1)
    }

    /// The byte offset at the start of 0-based `line`, clamped to the end of
    /// the source.
    pub fn offset_of_line(&self, line: usize) -> usize {
        self.line_starts.get(line).copied().unwrap_or(usize::MAX)
    }

    /// "line:col" for a span start.
    pub fn line_col_of(&self, span: Span) -> (usize, usize) {
        self.line_col(span.start)
    }
}

/// Slice the source text for a span.
pub fn span_text(src: &str, span: Span) -> &str {
    &src[span.start..span.end]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_basic() {
        let lm = LineMap::new("ab\ncd\nef");
        assert_eq!(lm.line_col(0), (1, 1));
        assert_eq!(lm.line_col(1), (1, 2));
        assert_eq!(lm.line_col(3), (2, 1));
        assert_eq!(lm.line_col(6), (3, 1));
    }

    #[test]
    fn line_col_crlf() {
        let lm = LineMap::new("ab\r\ncd");
        assert_eq!(lm.line_col(4), (2, 1));
    }
}