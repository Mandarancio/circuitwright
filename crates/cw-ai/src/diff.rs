//! What is different between two versions of a file, line by line.

use similar::{ChangeTag, TextDiff};

/// How many unchanged lines are shown around a change.
const AROUND: usize = 2;

#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    Same(String),
    Gone(String),
    New(String),
}

/// Changes that are near each other, with the lines around them.
#[derive(Debug, Clone, PartialEq)]
pub struct Hunk {
    /// The number of the first line in the old version, from 1.
    pub first_line: usize,
    pub lines: Vec<Line>,
}

pub fn diff(old: &str, new: &str) -> Vec<Hunk> {
    let diff = TextDiff::from_lines(old, new);
    let mut hunks = Vec::new();
    for group in diff.grouped_ops(AROUND) {
        let Some(first) = group.first() else { continue };
        let first_line = first.old_range().start + 1;
        let mut lines = Vec::new();
        for change in group.iter().flat_map(|op| diff.iter_changes(op)) {
            let text = change.value().trim_end_matches(['\n', '\r']).to_owned();
            lines.push(match change.tag() {
                ChangeTag::Equal => Line::Same(text),
                ChangeTag::Delete => Line::Gone(text),
                ChangeTag::Insert => Line::New(text),
            });
        }
        hunks.push(Hunk { first_line, lines });
    }
    hunks
}

/// How many lines are new and how many are gone.
pub fn count(hunks: &[Hunk]) -> (usize, usize) {
    let lines = || hunks.iter().flat_map(|hunk| &hunk.lines);
    let new = lines().filter(|line| matches!(line, Line::New(_))).count();
    (new, lines().filter(|line| matches!(line, Line::Gone(_))).count())
}
