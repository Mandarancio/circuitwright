//! The command palette: a query, a fuzzy match over the actions, a selection.

use crate::action::Action;

/// The palette's state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Palette {
    /// Whether the palette is shown.
    pub open: bool,
    /// What the user typed.
    pub query: String,
    /// The selected entry, as an index into [`Palette::matches`].
    pub selected: usize,
}

impl Palette {
    /// The entries matching `query`, best match first.
    ///
    /// Each is an index into [`Action::palette_entries`].
    pub fn matches(&self) -> Vec<usize> {
        let query = self.query.trim();
        let mut matches: Vec<(i64, usize)> = Action::palette_entries()
            .iter()
            .enumerate()
            .filter_map(|(index, (_, label, description))| {
                let text = format!("{label} {description}");
                fuzzy_score(query, &text).map(|score| (score, index))
            })
            .collect();
        matches.sort_by_key(|&(score, index)| (-score, index));
        matches.into_iter().map(|(_, index)| index).collect()
    }

    /// The action under the selection, if any entry matches.
    pub fn selection(&self) -> Option<Action> {
        let index = *self.matches().get(self.selected)?;
        Some(Action::palette_entries()[index].0)
    }

    /// Keeps the selection on a matching entry after the query changed.
    fn clamp(&mut self) {
        self.selected = self.selected.min(self.matches().len().saturating_sub(1));
    }

    /// Adds `c` to the query.
    pub fn type_char(&mut self, c: char) {
        self.query.push(c);
        self.clamp();
    }

    /// Removes the last character of the query.
    pub fn backspace(&mut self) {
        self.query.pop();
        self.clamp();
    }

    /// Selects the next matching entry, wrapping to the first.
    pub fn down(&mut self) {
        let len = self.matches().len();
        if len > 0 {
            self.selected = (self.selected + 1) % len;
        }
    }

    /// Selects the previous matching entry, wrapping to the last.
    pub fn up(&mut self) {
        let len = self.matches().len();
        if len > 0 {
            self.selected = (self.selected + len - 1) % len;
        }
    }

    /// Clears the palette for its next opening.
    pub fn reset(&mut self) {
        self.query.clear();
        self.selected = 0;
    }
}

/// Scores how well `candidate` fuzzy-matches `query`, case-insensitively.
///
/// Every character of `query` must appear in `candidate` in order, else
/// `None`. Consecutive matches score highest, then word starts, then any
/// other match, and each gap between matches costs a point; an empty query
/// matches everything with 0.
pub fn fuzzy_score(query: &str, candidate: &str) -> Option<i64> {
    let candidate: Vec<char> = candidate.chars().flat_map(|c| c.to_lowercase()).collect();
    let mut score = 0;
    let mut previous: Option<usize> = None;
    let mut position = 0;
    for q in query.chars().flat_map(|c| c.to_lowercase()) {
        let offset = candidate[position..].iter().position(|c| *c == q)?;
        let index = position + offset;
        let word_start = index == 0 || !candidate[index - 1].is_alphanumeric();
        if previous.is_some_and(|p| p + 1 == index) {
            score += 4;
        } else if word_start {
            score += 3;
        } else {
            score += 1;
        }
        if offset > 0 && previous.is_some() {
            score -= 1;
        }
        previous = Some(index);
        position = index + 1;
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(query: &str) -> Palette {
        Palette {
            open: true,
            query: query.to_string(),
            selected: 0,
        }
    }

    fn labels(query: &str) -> Vec<&'static str> {
        open(query)
            .matches()
            .into_iter()
            .map(|index| Action::palette_entries()[index].1)
            .collect()
    }

    #[test]
    fn an_empty_query_lists_every_entry_in_order() {
        assert_eq!(
            labels(""),
            [
                "Boards",
                "Help",
                "Undo",
                "Redo",
                "Select all",
                "Properties",
                "Recover autosave",
                "Discard autosave",
                "Quit"
            ]
        );
    }

    #[test]
    fn matches_are_case_insensitive_subsequences() {
        assert_eq!(labels("BRD"), ["Boards"]);
        assert_eq!(labels("qu"), ["Quit"]);
        assert_eq!(labels("brds"), ["Boards"]);
    }

    #[test]
    fn the_best_match_comes_first() {
        assert_eq!(labels("bo"), ["Boards"]);
        assert_eq!(
            labels("h")[0],
            "Help",
            "a word start beats a match inside a word"
        );
        assert_eq!(
            fuzzy_score("bo", "Boards list"),
            Some(7),
            "word start + consecutive"
        );
        assert_eq!(fuzzy_score("bd", "Boards"), Some(3), "a gap costs a point");
        assert!(fuzzy_score("boa", "Boards").unwrap() > fuzzy_score("bd", "Boards").unwrap());
    }

    #[test]
    fn a_query_matching_nothing_lists_nothing() {
        assert_eq!(labels("zzz"), Vec::<&str>::new());
        assert_eq!(open("zzz").selection(), None);
    }

    #[test]
    fn the_selection_follows_the_matching_entries() {
        let mut palette = open("");
        palette.down();
        assert_eq!(palette.selection(), Some(Action::ToggleHelp));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::Undo));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::Redo));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::SelectAll));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::EditProperties));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::Recover));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::DiscardRecovery));
        palette.down();
        assert_eq!(palette.selection(), Some(Action::Quit));
        palette.down();
        assert_eq!(
            palette.selection(),
            Some(Action::ShowBoards),
            "wraps to the first"
        );
        palette.up();
        assert_eq!(palette.selection(), Some(Action::Quit), "wraps to the last");

        palette.query = "qu".to_string();
        palette.clamp();
        assert_eq!(palette.selection(), Some(Action::Quit));
        assert_eq!(palette.selected, 0);
    }

    #[test]
    fn typing_and_deleting_change_the_query() {
        let mut palette = Palette::default();
        palette.type_char('b');
        palette.type_char('o');
        assert_eq!(palette.query, "bo");
        palette.backspace();
        palette.backspace();
        palette.backspace();
        assert_eq!(palette.query, "");
        palette.reset();
        assert_eq!(palette, Palette::default());
    }
}
