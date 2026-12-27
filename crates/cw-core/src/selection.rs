//! Which items of a schematic are selected.

use std::collections::HashSet;

use uuid::Uuid;

/// The items selected in one sheet, as UUIDs.
///
/// The selection is a set of items, not one item: a delete or a move works
/// on the whole set, and an operation on an empty set is a no-op.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Selection {
    items: HashSet<Uuid>,
}

impl Selection {
    /// Nothing selected.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether nothing is selected.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// How many items are selected.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Selects only `uuid`, dropping what was selected.
    pub fn set(&mut self, uuid: Uuid) {
        self.items.clear();
        self.items.insert(uuid);
    }

    /// Adds `uuid` to the selection, keeping what was selected.
    pub fn add(&mut self, uuid: Uuid) {
        self.items.insert(uuid);
    }

    /// Drops `uuid` from the selection, keeping the rest.
    pub fn remove(&mut self, uuid: Uuid) {
        self.items.remove(&uuid);
    }

    /// Selects every item in `uuids`.
    pub fn set_all<I: IntoIterator<Item = Uuid>>(&mut self, uuids: I) {
        self.items.clear();
        self.items.extend(uuids);
    }

    /// Selects nothing.
    pub fn clear(&mut self) {
        self.items.clear();
    }

    /// Whether `uuid` is selected.
    pub fn contains(&self, uuid: Uuid) -> bool {
        self.items.contains(&uuid)
    }

    /// The selected items, in no particular order.
    pub fn items(&self) -> impl Iterator<Item = &Uuid> {
        self.items.iter()
    }
}

impl From<HashSet<Uuid>> for Selection {
    fn from(items: HashSet<Uuid>) -> Self {
        Self { items }
    }
}

impl From<Selection> for HashSet<Uuid> {
    fn from(selection: Selection) -> Self {
        selection.items
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn uuid(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn a_new_selection_is_empty() {
        let selection = Selection::new();
        assert!(selection.is_empty());
        assert_eq!(selection.len(), 0);
    }

    #[test]
    fn set_replaces_what_was_selected() {
        let mut selection = Selection::new();
        selection.add(uuid(1));
        selection.set(uuid(2));
        assert_eq!(selection.len(), 1);
        assert!(selection.contains(uuid(2)));
        assert!(!selection.contains(uuid(1)));
    }

    #[test]
    fn add_and_remove_build_and_shrink_a_selection() {
        let mut selection = Selection::new();
        selection.add(uuid(1));
        selection.add(uuid(2));
        selection.add(uuid(1));
        assert_eq!(selection.len(), 2);
        selection.remove(uuid(1));
        assert!(!selection.contains(uuid(1)));
        assert!(selection.contains(uuid(2)));
    }

    #[test]
    fn set_all_replaces_the_selection() {
        let mut selection = Selection::new();
        selection.add(uuid(1));
        selection.set_all([uuid(2), uuid(3)]);
        assert_eq!(selection.len(), 2);
        assert!(!selection.contains(uuid(1)));
    }

    #[test]
    fn clear_drops_everything() {
        let mut selection = Selection::new();
        selection.set_all([uuid(1), uuid(2)]);
        selection.clear();
        assert!(selection.is_empty());
    }
}
