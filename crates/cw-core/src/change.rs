//! Undoable change sets over the schematic document.
//!
//! Every edit to a document, whoever makes it, is a [`ChangeSet`]: a list of
//! typed [`Operation`]s applied in order. Applying a change set returns the
//! change set that undoes it, so nothing has to be destructive.

use std::fmt;

use crate::schematic::{Item, Schematic};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One typed edit of a schematic document, addressed by item UUID.
///
/// Operations act on whole items. Nested things with their own UUID, such as
/// sheet pins and symbol pins, change by replacing the item that owns them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Operation {
    /// Inserts the item at this position in the item list; the document must
    /// not already hold an item with its UUID.
    Add { index: usize, item: Item },
    /// Takes the item with this UUID out of the document.
    Remove { uuid: Uuid },
    /// Puts this item in place of the item with the same UUID.
    Replace { item: Item },
}

/// An ordered list of operations that can be applied, inverted and stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangeSet {
    pub operations: Vec<Operation>,
}

/// Why a change set does not apply to a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyError {
    /// `Remove` or `Replace` named an item the document does not hold.
    NotFound { uuid: Uuid },
    /// `Add` brought an item whose UUID the document already holds.
    AlreadyExists { uuid: Uuid },
    /// `Add` named a position past the end of the items.
    IndexOutOfBounds { index: usize },
}

impl ChangeSet {
    pub fn new(operations: Vec<Operation>) -> Self {
        Self { operations }
    }

    pub fn push(&mut self, operation: Operation) {
        self.operations.push(operation);
    }

    pub fn is_empty(&self) -> bool {
        self.operations.is_empty()
    }

    /// Applies every operation in order and returns the change set that undoes
    /// them. A change set that does not apply leaves the document untouched.
    pub fn apply(&self, document: &mut Schematic) -> Result<ChangeSet, ApplyError> {
        let mut draft = document.clone();
        let mut undo = Vec::with_capacity(self.operations.len());
        for operation in &self.operations {
            undo.push(operation.apply(&mut draft)?);
        }
        *document = draft;
        Ok(ChangeSet::new(undo.into_iter().rev().collect()))
    }
}

impl Operation {
    /// Applies the operation to the document and returns the operation that
    /// undoes it.
    fn apply(&self, document: &mut Schematic) -> Result<Operation, ApplyError> {
        match self {
            Operation::Add { index, item } => {
                let uuid = item.uuid();
                if position_of(document, uuid).is_ok() {
                    return Err(ApplyError::AlreadyExists { uuid });
                }
                if *index > document.items.len() {
                    return Err(ApplyError::IndexOutOfBounds { index: *index });
                }
                document.items.insert(*index, item.clone());
                Ok(Operation::Remove { uuid })
            }
            Operation::Remove { uuid } => {
                let position = position_of(document, *uuid)?;
                let item = document.items.remove(position);
                Ok(Operation::Add {
                    index: position,
                    item,
                })
            }
            Operation::Replace { item } => {
                let position = position_of(document, item.uuid())?;
                Ok(Operation::Replace {
                    item: std::mem::replace(&mut document.items[position], item.clone()),
                })
            }
        }
    }
}

/// The position of the item with this UUID, or `NotFound` if there is none.
fn position_of(document: &Schematic, uuid: Uuid) -> Result<usize, ApplyError> {
    document
        .items
        .iter()
        .position(|item| item.uuid() == uuid)
        .ok_or(ApplyError::NotFound { uuid })
}

impl fmt::Display for ApplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApplyError::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
            ApplyError::AlreadyExists { uuid } => {
                write!(f, "an item with uuid {uuid} already exists")
            }
            ApplyError::IndexOutOfBounds { index } => {
                write!(f, "index {index} is past the end of the items")
            }
        }
    }
}

impl std::error::Error for ApplyError {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::Point;
    use crate::geometry::{Degrees, Millimetres, Mirror, Placement, Size};
    use crate::schematic::{
        Bus, BusEntry, Item, Junction, Label, LabelKind, NoConnect, PinInstance, Property,
        Schematic, Sheet, SheetPin, SheetPinDirection, SymbolInstance, SymbolInstanceRef, Text,
        Wire,
    };
    use proptest::prelude::*;
    use serde_json::json;
    use uuid::Uuid;

    fn at(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn size(width: f64, height: f64) -> Size {
        Size {
            width: Millimetres(width),
            height: Millimetres(height),
        }
    }

    fn sheet() -> Sheet {
        let mut sheet = Sheet::new("power", "power.kicad_sch", at(50.0, 50.0), size(20.0, 10.0));
        sheet.pins.push(SheetPin::new(
            "VIN",
            at(50.0, 55.0),
            SheetPinDirection::Input,
        ));
        sheet
    }

    fn symbol() -> SymbolInstance {
        let mut symbol = SymbolInstance::new(
            "Device:R",
            Placement {
                position: at(10.0, 20.0),
                rotation: Degrees(90.0),
                mirror: Some(Mirror::X),
            },
        );
        symbol.properties.push(Property {
            name: "Reference".to_string(),
            value: "R1".to_string(),
            hidden: false,
        });
        symbol.pins.push(PinInstance::new("1"));
        symbol.instances.push(SymbolInstanceRef {
            project: "demo".to_string(),
            path: "/".to_string(),
            reference: "R1".to_string(),
            unit: 1,
        });
        symbol
    }

    fn document() -> Schematic {
        let mut document = Schematic::new("circuitwright");
        document.version = 20250114;
        document.items = vec![
            Item::Wire(Wire::new(vec![at(0.0, 0.0), at(2.54, 0.0)])),
            Item::Junction(Junction::new(at(2.54, 0.0))),
            Item::Text(Text::new("Note", at(5.0, 5.0), Degrees(0.0))),
            Item::Sheet(sheet()),
            Item::Symbol(symbol()),
        ];
        document
    }

    fn item_uuids(document: &Schematic) -> Vec<Uuid> {
        document.items.iter().map(Item::uuid).collect()
    }

    fn fresh_wire() -> Item {
        Item::Wire(Wire::new(vec![at(1.0, 1.0), at(3.0, 1.0)]))
    }

    #[test]
    fn add_inserts_the_item_and_its_inverse_removes_it() {
        let item = fresh_wire();
        let change = ChangeSet::new(vec![Operation::Add {
            index: 1,
            item: item.clone(),
        }]);
        let mut document = document();

        let inverse = change.apply(&mut document).unwrap();

        assert_eq!(document.items[1], item);
        assert_eq!(document.items.len(), 6);
        assert_eq!(
            inverse,
            ChangeSet::new(vec![Operation::Remove { uuid: item.uuid() }])
        );
        inverse.apply(&mut document).unwrap();
        assert_eq!(item_uuids(&document).len(), 5);
    }

    #[test]
    fn add_at_the_end_appends() {
        let item = fresh_wire();
        let mut document = document();
        ChangeSet::new(vec![Operation::Add {
            index: document.items.len(),
            item: item.clone(),
        }])
        .apply(&mut document)
        .unwrap();
        assert_eq!(document.items.last(), Some(&item));
    }

    #[test]
    fn remove_takes_the_item_out_and_its_inverse_puts_it_back_in_place() {
        let document = document();
        let removed = document.items[1].clone();

        let mut changed = document.clone();
        let inverse = ChangeSet::new(vec![Operation::Remove {
            uuid: removed.uuid(),
        }])
        .apply(&mut changed)
        .unwrap();

        assert_eq!(item_uuids(&changed).len(), 4);
        assert_eq!(
            inverse,
            ChangeSet::new(vec![Operation::Add {
                index: 1,
                item: removed.clone()
            }])
        );
        inverse.apply(&mut changed).unwrap();
        assert_eq!(changed, document);
    }

    #[test]
    fn replace_swaps_the_item_in_place_and_its_inverse_swaps_it_back() {
        let document = document();
        let before = document.items[2].clone();
        let after = Text::new("Changed", at(7.0, 7.0), Degrees(0.0));
        let Item::Text(before_text) = &before else {
            panic!("third item is text");
        };
        let after = Item::Text(Text {
            uuid: before_text.uuid,
            ..after
        });

        let mut changed = document.clone();
        let inverse = ChangeSet::new(vec![Operation::Replace {
            item: after.clone(),
        }])
        .apply(&mut changed)
        .unwrap();

        assert_eq!(changed.items[2], after);
        assert_eq!(changed.items.len(), document.items.len());
        assert_eq!(
            inverse,
            ChangeSet::new(vec![Operation::Replace {
                item: before.clone()
            }])
        );
        inverse.apply(&mut changed).unwrap();
        assert_eq!(changed, document);
    }

    #[test]
    fn operations_apply_in_order() {
        let item = fresh_wire();
        let replacement = Text::new("Instead", at(0.0, 0.0), Degrees(0.0));
        let Item::Wire(wire) = &item else {
            panic!("fresh item is a wire");
        };
        let replacement = Item::Text(Text {
            uuid: wire.uuid,
            ..replacement
        });
        let mut changed = document();
        let change = ChangeSet::new(vec![
            Operation::Add {
                index: 0,
                item: item.clone(),
            },
            Operation::Replace {
                item: replacement.clone(),
            },
            Operation::Remove {
                uuid: changed.items[3].uuid(),
            },
        ]);

        change.apply(&mut changed).unwrap();

        assert_eq!(changed.items[0], replacement);
        assert_eq!(item_uuids(&changed).len(), 5);
    }

    #[test]
    fn the_inverse_runs_the_operations_backwards() {
        let item = fresh_wire();
        let document = document();
        let change = ChangeSet::new(vec![
            Operation::Add {
                index: 0,
                item: item.clone(),
            },
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
        ]);
        let mut changed = document.clone();

        let inverse = change.apply(&mut changed).unwrap();

        assert_eq!(
            inverse,
            ChangeSet::new(vec![
                Operation::Add {
                    index: 1,
                    item: document.items[0].clone()
                },
                Operation::Remove { uuid: item.uuid() },
            ])
        );
    }

    #[test]
    fn applying_then_undoing_every_operation_restores_an_equal_document() {
        let document = document();
        let replacement = Text::new("Changed", at(7.0, 7.0), Degrees(90.0));
        let Item::Text(note) = &document.items[2] else {
            panic!("third item is text");
        };
        let change = ChangeSet::new(vec![
            Operation::Add {
                index: 3,
                item: fresh_wire(),
            },
            Operation::Replace {
                item: Item::Text(Text {
                    uuid: note.uuid,
                    ..replacement
                }),
            },
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
        ]);
        let mut changed = document.clone();

        let inverse = change.apply(&mut changed).unwrap();
        assert_ne!(changed, document);

        inverse.apply(&mut changed).unwrap();
        assert_eq!(changed, document);
    }

    #[test]
    fn an_empty_change_set_changes_nothing_and_undoes_nothing() {
        let mut document = document();
        let before = document.clone();
        let inverse = ChangeSet::new(Vec::new()).apply(&mut document).unwrap();
        assert!(inverse.is_empty());
        assert_eq!(document, before);
    }

    #[test]
    fn add_rejects_a_uuid_the_document_already_holds() {
        let item = fresh_wire();
        let mut document = document();
        let before = document.clone();

        let error = ChangeSet::new(vec![
            Operation::Add {
                index: 0,
                item: item.clone(),
            },
            Operation::Add {
                index: 0,
                item: item.clone(),
            },
        ])
        .apply(&mut document)
        .unwrap_err();

        assert_eq!(error, ApplyError::AlreadyExists { uuid: item.uuid() });
        assert_eq!(document, before);
    }

    #[test]
    fn add_rejects_an_index_past_the_end() {
        let mut document = document();
        let before = document.clone();

        let error = ChangeSet::new(vec![Operation::Add {
            index: document.items.len() + 1,
            item: fresh_wire(),
        }])
        .apply(&mut document)
        .unwrap_err();

        assert_eq!(error, ApplyError::IndexOutOfBounds { index: 6 });
        assert_eq!(document, before);
    }

    #[test]
    fn remove_rejects_a_uuid_the_document_lacks() {
        let unknown = Uuid::new_v4();
        let mut document = document();
        let before = document.clone();

        let error = ChangeSet::new(vec![Operation::Remove { uuid: unknown }])
            .apply(&mut document)
            .unwrap_err();

        assert_eq!(error, ApplyError::NotFound { uuid: unknown });
        assert_eq!(document, before);
    }

    #[test]
    fn a_rejected_change_set_leaves_the_document_untouched() {
        let document = document();
        let mut changed = document.clone();

        let error = ChangeSet::new(vec![
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
            Operation::Remove {
                uuid: Uuid::new_v4(),
            },
        ])
        .apply(&mut changed)
        .unwrap_err();

        assert!(matches!(error, ApplyError::NotFound { .. }));
        assert_eq!(changed, document);
    }

    #[test]
    fn replace_rejects_a_uuid_the_document_lacks() {
        let mut document = document();
        let error = ChangeSet::new(vec![Operation::Replace { item: fresh_wire() }])
            .apply(&mut document)
            .unwrap_err();
        assert!(matches!(error, ApplyError::NotFound { .. }));
    }

    #[test]
    fn operations_address_whole_items_not_nested_pins() {
        let document = document();
        let Item::Sheet(sheet) = &document.items[3] else {
            panic!("fourth item is a sheet");
        };
        let Item::Symbol(symbol) = &document.items[4] else {
            panic!("fifth item is a symbol");
        };
        for uuid in [sheet.pins[0].uuid, symbol.pins[0].uuid] {
            let mut changed = document.clone();
            let error = ChangeSet::new(vec![Operation::Remove { uuid }])
                .apply(&mut changed)
                .unwrap_err();
            assert_eq!(error, ApplyError::NotFound { uuid });
            assert_eq!(changed, document);
        }
    }

    #[test]
    fn errors_explain_what_went_wrong() {
        let uuid = Uuid::nil();
        assert_eq!(
            ApplyError::NotFound { uuid }.to_string(),
            format!("no item with uuid {uuid}")
        );
        assert_eq!(
            ApplyError::AlreadyExists { uuid }.to_string(),
            format!("an item with uuid {uuid} already exists")
        );
        assert_eq!(
            ApplyError::IndexOutOfBounds { index: 7 }.to_string(),
            "index 7 is past the end of the items"
        );
    }

    #[test]
    fn change_sets_round_trip_through_json() {
        let item = fresh_wire();
        let junction = Item::Junction(Junction::new(at(1.0, 2.0)));
        let change = ChangeSet::new(vec![
            Operation::Add {
                index: 2,
                item: item.clone(),
            },
            Operation::Remove { uuid: Uuid::nil() },
            Operation::Replace {
                item: junction.clone(),
            },
        ]);
        let json = serde_json::to_value(&change).unwrap();
        assert_eq!(
            json,
            json!({
                "operations": [
                    { "op": "add", "index": 2, "item": serde_json::to_value(&item).unwrap() },
                    { "op": "remove", "uuid": "00000000-0000-0000-0000-000000000000" },
                    { "op": "replace", "item": serde_json::to_value(&junction).unwrap() },
                ]
            })
        );
        assert_eq!(serde_json::from_value::<ChangeSet>(json).unwrap(), change);
        assert!(
            serde_json::from_value::<ChangeSet>(json!({ "operations": [{ "op": "drop_all" }] }))
                .is_err()
        );
    }

    #[test]
    fn an_empty_change_set_is_an_empty_operation_list() {
        let empty = serde_json::to_value(ChangeSet::new(Vec::new())).unwrap();
        assert_eq!(empty, json!({ "operations": [] }));
        assert_eq!(
            serde_json::from_value::<ChangeSet>(empty).unwrap(),
            ChangeSet::new(Vec::new())
        );
    }

    /// One operation of every kind, valid against `document`.
    fn every_operation(document: &Schematic) -> ChangeSet {
        ChangeSet::new(vec![
            Operation::Add {
                index: 0,
                item: fresh_wire(),
            },
            Operation::Remove {
                uuid: document.items[0].uuid(),
            },
            Operation::Replace {
                item: document.items[1].clone(),
            },
        ])
    }

    #[test]
    fn every_operation_has_a_snake_case_json_tag() {
        let json = serde_json::to_value(every_operation(&document())).unwrap();
        let ops: Vec<&str> = json["operations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|op| op["op"].as_str().unwrap())
            .collect();
        assert_eq!(ops, ["add", "remove", "replace"]);
    }

    /// Deterministic splitmix64 generator: keeps the property test free of a
    /// runtime RNG dependency while letting proptest shrink seeds.
    struct Rng(u64);

    impl Rng {
        fn below(&mut self, n: usize) -> usize {
            self.next_u64() as usize % n
        }

        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn uuid(&mut self) -> Uuid {
            Uuid::from_u64_pair(self.next_u64(), self.next_u64())
        }

        fn millimetres(&mut self) -> Millimetres {
            Millimetres(self.below(4000) as f64 / 100.0)
        }

        fn point(&mut self) -> Point {
            Point {
                x: self.millimetres(),
                y: self.millimetres(),
            }
        }

        fn size(&mut self) -> Size {
            size(self.millimetres().0 + 1.0, self.millimetres().0 + 1.0)
        }

        fn degrees(&mut self) -> Degrees {
            Degrees((self.below(8) * 45) as f64)
        }

        fn item(&mut self, uuid: Uuid) -> Item {
            match self.below(9) {
                0 => {
                    let mut symbol = SymbolInstance::new(
                        &format!("Device:R{}", self.below(100)),
                        Placement {
                            position: self.point(),
                            rotation: self.degrees(),
                            mirror: match self.below(3) {
                                0 => None,
                                1 => Some(Mirror::X),
                                _ => Some(Mirror::Y),
                            },
                        },
                    );
                    symbol.uuid = uuid;
                    for _ in 0..self.below(3) {
                        symbol.properties.push(Property {
                            name: format!("P{}", self.below(10)),
                            value: format!("V{}", self.below(10)),
                            hidden: self.below(2) == 0,
                        });
                    }
                    for _ in 0..self.below(3) {
                        symbol
                            .pins
                            .push(PinInstance::new(&format!("{}", self.below(10))));
                    }
                    if self.below(2) == 0 {
                        symbol.instances.push(SymbolInstanceRef {
                            project: "demo".to_string(),
                            path: "/".to_string(),
                            reference: format!("R{}", self.below(10)),
                            unit: self.below(2) as u32 + 1,
                        });
                    }
                    Item::Symbol(symbol)
                }
                1 => {
                    let count = 2 + self.below(3);
                    let points = (0..count).map(|_| self.point()).collect();
                    Item::Wire(Wire { uuid, points })
                }
                2 => Item::Junction(Junction {
                    uuid,
                    at: self.point(),
                }),
                3 => Item::Label(Label {
                    uuid,
                    kind: match self.below(4) {
                        0 => LabelKind::Local,
                        1 => LabelKind::Global,
                        2 => LabelKind::Hierarchical,
                        _ => LabelKind::Power,
                    },
                    text: format!("N{}", self.below(100)),
                    at: self.point(),
                    rotation: self.degrees(),
                    scope: String::new(),
                }),
                4 => {
                    let mut sheet = Sheet {
                        uuid,
                        name: format!("s{}", self.below(10)),
                        file: format!("s{}.kicad_sch", self.below(10)),
                        at: self.point(),
                        size: self.size(),
                        pins: Vec::new(),
                    };
                    for _ in 0..self.below(3) {
                        let direction = match self.below(7) {
                            0 => SheetPinDirection::Input,
                            1 => SheetPinDirection::Output,
                            2 => SheetPinDirection::Bidirectional,
                            3 => SheetPinDirection::TriState,
                            4 => SheetPinDirection::Passive,
                            5 => SheetPinDirection::Free,
                            _ => SheetPinDirection::Unspecified,
                        };
                        sheet.pins.push(SheetPin {
                            uuid: self.uuid(),
                            name: format!("p{}", self.below(10)),
                            at: self.point(),
                            rotation: self.degrees(),
                            direction,
                        });
                    }
                    Item::Sheet(sheet)
                }
                5 => {
                    let count = 2 + self.below(3);
                    let points = (0..count).map(|_| self.point()).collect();
                    Item::Bus(Bus { uuid, points })
                }
                6 => Item::BusEntry(BusEntry {
                    uuid,
                    at: self.point(),
                    size: self.size(),
                }),
                7 => Item::NoConnect(NoConnect {
                    uuid,
                    at: self.point(),
                }),
                _ => Item::Text(Text {
                    uuid,
                    text: format!("t{}", self.below(100)),
                    at: self.point(),
                    rotation: self.degrees(),
                }),
            }
        }

        /// A change set of valid operations against `document`: each operation
        /// is generated against, and applied to, a draft as it goes.
        fn change_set(&mut self, count: usize, document: &Schematic) -> ChangeSet {
            let mut draft = document.clone();
            let mut operations = Vec::new();
            for _ in 0..count {
                let operation = if draft.items.is_empty() || self.below(3) == 0 {
                    let uuid = self.uuid();
                    Operation::Add {
                        index: self.below(draft.items.len() + 1),
                        item: self.item(uuid),
                    }
                } else {
                    let uuid = draft.items[self.below(draft.items.len())].uuid();
                    if self.below(2) == 0 {
                        Operation::Remove { uuid }
                    } else {
                        Operation::Replace {
                            item: self.item(uuid),
                        }
                    }
                };
                ChangeSet::new(vec![operation.clone()])
                    .apply(&mut draft)
                    .unwrap();
                operations.push(operation);
            }
            ChangeSet::new(operations)
        }
    }

    fn random_document(rng: &mut Rng) -> Schematic {
        let mut document = Schematic::new("circuitwright");
        for _ in 0..rng.below(6) {
            let uuid = rng.uuid();
            let item = rng.item(uuid);
            document.items.push(item);
        }
        document
    }

    proptest! {
        #[test]
        fn applying_then_inverting_is_identity_on_random_change_sets(
            (seed, count) in (any::<u64>(), 0usize..16)
        ) {
            let mut rng = Rng(seed);
            let document = random_document(&mut rng);
            let change = rng.change_set(count, &document);
            let mut changed = document.clone();

            let inverse = change.apply(&mut changed).unwrap();
            let redo = inverse.apply(&mut changed).unwrap();
            prop_assert_eq!(changed, document);
            prop_assert_eq!(redo, change);
        }
    }

    #[test]
    fn inverse_of_inverse_round_trips_every_sampled_operation() {
        let document = document();
        for operation in every_operation(&document).operations {
            let mut changed = document.clone();
            let inverse = ChangeSet::new(vec![operation.clone()])
                .apply(&mut changed)
                .unwrap();
            inverse.apply(&mut changed).unwrap();
            assert_eq!(changed, document, "{operation:?}");
        }
    }

    #[test]
    fn push_appends_an_operation() {
        let mut change = ChangeSet::new(Vec::new());
        assert!(change.is_empty());
        change.push(Operation::Remove {
            uuid: document().items[0].uuid(),
        });
        assert_eq!(change.operations.len(), 1);
        assert!(!change.is_empty());
    }
}
