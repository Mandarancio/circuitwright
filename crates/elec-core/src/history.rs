//! Undo and redo: a stack of change sets and their inverses.
//!
//! Every edit goes through [`History::apply`], which applies the change set,
//! pushes the inverse onto the undo stack and clears the redo stack.
//! [`History::undo`] applies the inverse of the newest change set and moves
//! it to the redo stack; [`History::redo`] does the reverse. Applying a
//! change set that fails leaves the history untouched.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::change::{ApplyError, ChangeSet};
use crate::schematic::Schematic;

/// The undo and redo stacks of one document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct History {
    /// Inverse change sets, newest first.
    undo: Vec<ChangeSet>,
    /// Change sets that were undone, oldest first.
    redo: Vec<ChangeSet>,
}

impl History {
    /// An empty history: nothing to undo, nothing to redo.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a change set can be undone.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether a change set can be redone.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Applies `change` to `document`, records its inverse for undo, and
    /// returns the change set that undoes it.
    ///
    /// A change set that fails to apply leaves the document and the history
    /// untouched.
    pub fn apply(
        &mut self,
        document: &mut Schematic,
        change: &ChangeSet,
    ) -> Result<ChangeSet, ApplyError> {
        let undo = change.apply(document)?;
        self.undo.push(undo.clone());
        self.redo.clear();
        Ok(undo)
    }

    /// Undoes the newest change set and returns it; `None` when nothing is
    /// left to undo.
    pub fn undo(&mut self, document: &mut Schematic) -> Option<ChangeSet> {
        let change = self.undo.pop()?;
        let inverse = change.apply(document).ok()?;
        self.redo.push(inverse);
        Some(change)
    }

    /// Redoes the most recently undone change set and returns it; `None`
    /// when nothing is left to redo.
    pub fn redo(&mut self, document: &mut Schematic) -> Option<ChangeSet> {
        let change = self.redo.pop()?;
        let inverse = change.apply(document).ok()?;
        self.undo.push(inverse);
        Some(change)
    }
}

impl fmt::Display for History {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "History {{ undo: {}, redo: {} }}",
            self.undo.len(),
            self.redo.len()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::Operation;
    use crate::geometry::{Degrees, Placement, Point};
    use crate::schematic::{Item, SymbolInstance, Wire};
    use proptest::prelude::*;

    fn point(x: f64, y: f64) -> Point {
        Point {
            x: crate::geometry::Millimetres(x),
            y: crate::geometry::Millimetres(y),
        }
    }

    fn document() -> Schematic {
        let mut document = Schematic::new("test");
        document.items.push(Item::Symbol(SymbolInstance::new(
            "Device:R",
            Placement {
                position: point(10.0, 20.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        )));
        document.items.push(Item::Wire(Wire::new(vec![
            point(10.0, 20.0),
            point(30.0, 20.0),
        ])));
        document
    }

    fn symbol(document: &Schematic) -> SymbolInstance {
        document
            .items
            .iter()
            .find_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol.clone()),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn apply_records_an_inverse_and_clears_redo() {
        let mut history = History::new();
        let mut document = document();
        let changes = crate::placement::move_item(
            &document,
            symbol(&document).uuid,
            point(50.0, 50.0),
            crate::geometry::DEFAULT_GRID,
        )
        .unwrap();
        history.apply(&mut document, &changes).unwrap();
        assert!(history.can_undo());
        assert!(!history.can_redo());
        // A fresh edit clears the redo stack.
        let changes2 = crate::placement::move_item(
            &document,
            symbol(&document).uuid,
            point(60.0, 60.0),
            crate::geometry::DEFAULT_GRID,
        )
        .unwrap();
        history.apply(&mut document, &changes2).unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    fn undo_and_redo_round_trip() {
        let mut history = History::new();
        let mut document = document();
        let original = document.clone();
        let changes = crate::placement::move_item(
            &document,
            symbol(&document).uuid,
            point(50.0, 50.0),
            crate::geometry::DEFAULT_GRID,
        )
        .unwrap();
        history.apply(&mut document, &changes).unwrap();
        history.undo(&mut document);
        assert_eq!(document, original);
        history.redo(&mut document);
        assert_ne!(document, original);
        history.undo(&mut document);
        assert_eq!(document, original);
    }

    #[test]
    fn undo_of_an_empty_history_does_nothing() {
        let mut history = History::new();
        let mut document = document();
        let original = document.clone();
        assert!(history.undo(&mut document).is_none());
        assert_eq!(document, original);
        assert!(history.redo(&mut document).is_none());
    }

    /// One random operation on a document, generated against it.
    fn operation(rng: &mut Rng, document: &Schematic) -> Operation {
        if document.items.is_empty() || rng.next_u64().is_multiple_of(2) {
            let index = (rng.next_u64() % (document.items.len() as u64 + 1)) as usize;
            Operation::Add {
                index,
                item: crate::schematic::Item::Wire(Wire::new(vec![
                    point(rng.next_u64() as f64 % 100.0, rng.next_u64() as f64 % 100.0),
                    point(rng.next_u64() as f64 % 100.0, rng.next_u64() as f64 % 100.0),
                ])),
            }
        } else {
            let position = (rng.next_u64() % document.items.len() as u64) as usize;
            Operation::Remove {
                uuid: document.items[position].uuid(),
            }
        }
    }

    /// A splitmix64 generator, like `change.rs`': deterministic, shrinks
    /// with proptest seeds.
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }
    }

    proptest! {
        #[test]
        fn a_hundred_random_change_sets_undo_to_the_original_document(
            (seed, count) in (any::<u64>(), 100usize..101)
        ) {
            let mut rng = Rng(seed);
            let mut document = document();
            let original = document.clone();
            let mut history = History::new();
            for _ in 0..count {
                let change = ChangeSet::new(vec![operation(&mut rng, &document)]);
                // Operations against the current document; Remove of an
                // absent item is skipped.
                if history.apply(&mut document, &change).is_ok() {
                    continue;
                }
                break;
            }
            // Undo everything: the document must return to its original.
            while history.can_undo() {
                history.undo(&mut document);
            }
            prop_assert_eq!(document, original);
        }
    }
}
