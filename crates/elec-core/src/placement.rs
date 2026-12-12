//! Change-set builders for placing, moving, rotating, mirroring and deleting
//! the items of a schematic document.
//!
//! Every builder returns exactly one [`ChangeSet`], the same kind of value
//! the editor applies and the undo stack stores: applying it edits the
//! document, its inverse restores the document as it was.

use std::fmt;

use uuid::Uuid;

use crate::change::{ChangeSet, Operation};
use crate::geometry::{Degrees, Grid, Mirror, Point, mirror_point, rotate_point};
use crate::schematic::{Item, Junction, Label, NoConnect, Schematic, Sheet, SymbolInstance, Text};

/// The item `place` inserts: a symbol instance, appended at the end of the
/// document's items.
///
/// The builder owns the symbol's identity: its UUID and fields travel with
/// it, so the caller only supplies the library part and where it sits. The
/// index comes from the document, so the change set is valid no matter what
/// the document already holds.
pub fn place(document: &Schematic, symbol: &SymbolInstance) -> ChangeSet {
    ChangeSet::new(vec![Operation::Add {
        index: document.items.len(),
        item: Item::Symbol(symbol.clone()),
    }])
}

/// Moves the item with this UUID to `to`, snapped to `grid`, as one change
/// set.
pub fn move_item(
    document: &Schematic,
    uuid: Uuid,
    to: Point,
    grid: Grid,
) -> Result<ChangeSet, MoveError> {
    let item = document.find(uuid).ok_or(MoveError::NotFound { uuid })?;
    let moved = match item {
        crate::schematic::ItemRef::Item(item) => translate(item, to, grid)?,
        crate::schematic::ItemRef::SheetPin(_) => {
            return Err(MoveError::NotMovable { uuid });
        }
    };
    Ok(ChangeSet::new(vec![Operation::Replace { item: moved }]))
}

/// Rotates the item with this UUID by `degrees` about `anchor`, as one change
/// set. `degrees` must be a multiple of ninety; anything else is an error.
///
/// A symbol turns about its own position: its placement rotation gains the
/// turn and its position does not move. A wire, junction, label, text or
/// bus entry turns every point it holds about `anchor`.
pub fn rotate(
    document: &Schematic,
    uuid: Uuid,
    anchor: Point,
    degrees: Degrees,
) -> Result<ChangeSet, RotateError> {
    if degrees.0.rem_euclid(90.0) != 0.0 {
        return Err(RotateError::NotQuarterTurn { degrees });
    }
    let item = document.find(uuid).ok_or(RotateError::NotFound { uuid })?;
    let rotated = match item {
        crate::schematic::ItemRef::Item(item) => turn(item, anchor, degrees)?,
        crate::schematic::ItemRef::SheetPin(_) => {
            return Err(RotateError::NotMovable { uuid });
        }
    };
    Ok(ChangeSet::new(vec![Operation::Replace { item: rotated }]))
}

/// Mirrors the item with this UUID across `axis`, as one change set.
///
/// A symbol flips its mirror flag and every point it holds; a wire, junction,
/// label, text or bus entry mirrors every point it holds about the axis.
pub fn mirror(document: &Schematic, uuid: Uuid, axis: Mirror) -> Result<ChangeSet, MirrorError> {
    let item = document.find(uuid).ok_or(MirrorError::NotFound { uuid })?;
    let flipped = match item {
        crate::schematic::ItemRef::Item(item) => reflect(item, axis)?,
        crate::schematic::ItemRef::SheetPin(_) => {
            return Err(MirrorError::NotMovable { uuid });
        }
    };
    Ok(ChangeSet::new(vec![Operation::Replace { item: flipped }]))
}

/// Deletes the item with this UUID, as one change set.
pub fn delete(document: &Schematic, uuid: Uuid) -> Result<ChangeSet, DeleteError> {
    if document.find(uuid).is_none() {
        return Err(DeleteError::NotFound { uuid });
    }
    Ok(ChangeSet::new(vec![Operation::Remove { uuid }]))
}

/// Copies the item with this UUID, offset by `offset`, as one change set.
/// The copy gets a fresh UUID and is appended at the end of the document's
/// items, so the original keeps its place and identity.
pub fn duplicate(
    document: &Schematic,
    uuid: Uuid,
    offset: Point,
) -> Result<ChangeSet, DuplicateError> {
    let item = document
        .find(uuid)
        .ok_or(DuplicateError::NotFound { uuid })?;
    let crate::schematic::ItemRef::Item(item) = item else {
        return Err(DuplicateError::NotDuplicable { uuid });
    };
    Ok(ChangeSet::new(vec![Operation::Add {
        index: document.items.len(),
        item: copy(item, offset),
    }]))
}

/// Moves the item with this UUID by `offset`, snapping the result to
/// `grid`, as one change set. Unlike [`move_item`], which places the item
/// at an absolute point, `nudge` moves it relative to where it is: the
/// first point of a wire, the position of a symbol, junction or label
/// gains `offset`.
pub fn nudge(
    document: &Schematic,
    uuid: Uuid,
    offset: Point,
    grid: Grid,
) -> Result<ChangeSet, MoveError> {
    let item = match document.find(uuid).ok_or(MoveError::NotFound { uuid })? {
        crate::schematic::ItemRef::Item(item) => item,
        crate::schematic::ItemRef::SheetPin(_) => {
            return Err(MoveError::NotMovable { uuid });
        }
    };
    let moved = translate(item, add(item_origin(item), offset), grid)?;
    Ok(ChangeSet::new(vec![Operation::Replace { item: moved }]))
}

/// The point an item's first point sits at: the position of a symbol,
/// junction, label, text or bus entry, the first point of a wire or bus,
/// and the corner of a sheet.
fn item_origin(item: &Item) -> Point {
    match item {
        Item::Symbol(symbol) => symbol.at.position,
        Item::Wire(wire) => wire.points.first().copied().unwrap_or_default(),
        Item::Bus(bus) => bus.points.first().copied().unwrap_or_default(),
        Item::Junction(junction) => junction.at,
        Item::Label(label) => label.at,
        Item::Text(text) => text.at,
        Item::BusEntry(entry) => entry.at,
        Item::NoConnect(no_connect) => no_connect.at,
        Item::Sheet(sheet) => sheet.at,
    }
}

/// Why a placement builder could not build its change set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveError {
    /// The document does not hold the item.
    NotFound { uuid: Uuid },
    /// The item is a sheet pin: it moves with its sheet, not on its own.
    NotMovable { uuid: Uuid },
}

/// Why a rotation could not build its change set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RotateError {
    /// The document does not hold the item.
    NotFound { uuid: Uuid },
    /// The angle is not a multiple of ninety degrees.
    NotQuarterTurn { degrees: Degrees },
    /// The item is a sheet pin: it turns with its sheet, not on its own.
    NotMovable { uuid: Uuid },
}

/// Why a mirror could not build its change set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorError {
    /// The document does not hold the item.
    NotFound { uuid: Uuid },
    /// The item is a sheet pin: it mirrors with its sheet, not on its own.
    NotMovable { uuid: Uuid },
}

/// Why a delete could not build its change set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeleteError {
    /// The document does not hold the item.
    NotFound { uuid: Uuid },
}

/// Why a duplicate could not build its change set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuplicateError {
    /// The document does not hold the item.
    NotFound { uuid: Uuid },
    /// The item is a sheet pin: it duplicates with its sheet, not on its own.
    NotDuplicable { uuid: Uuid },
}

impl fmt::Display for MoveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
            Self::NotMovable { uuid } => write!(f, "the sheet pin {uuid} does not move"),
        }
    }
}

impl fmt::Display for RotateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
            Self::NotQuarterTurn { degrees } => {
                write!(f, "{} degrees is not a quarter turn", degrees.0)
            }
            Self::NotMovable { uuid } => write!(f, "the sheet pin {uuid} does not turn"),
        }
    }
}

impl fmt::Display for MirrorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
            Self::NotMovable { uuid } => write!(f, "the sheet pin {uuid} does not mirror"),
        }
    }
}

impl fmt::Display for DeleteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
        }
    }
}

impl fmt::Display for DuplicateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { uuid } => write!(f, "no item with uuid {uuid}"),
            Self::NotDuplicable { uuid } => write!(f, "the sheet pin {uuid} does not duplicate"),
        }
    }
}

/// The item translated so that its first point sits at `to`, snapped to
/// `grid`. The first point of a wire or bus is its origin; the position of a
/// symbol, junction, label, text or bus entry is its origin.
fn translate(item: &Item, to: Point, grid: Grid) -> Result<Item, MoveError> {
    let to = grid.snap(to);
    Ok(match item {
        Item::Symbol(symbol) => {
            let mut moved = symbol.clone();
            moved.at.position = to;
            Item::Symbol(moved)
        }
        Item::Wire(wire) => {
            let mut moved = wire.clone();
            let delta = sub(to, wire.points.first().copied().unwrap_or(to));
            moved.points = wire.points.iter().map(|p| add(*p, delta)).collect();
            Item::Wire(moved)
        }
        Item::Junction(junction) => Item::Junction(Junction {
            uuid: junction.uuid,
            at: to,
        }),
        Item::Label(label) => Item::Label(Label {
            uuid: label.uuid,
            kind: label.kind,
            text: label.text.clone(),
            at: to,
            rotation: label.rotation,
            scope: label.scope.clone(),
        }),
        Item::Sheet(sheet) => Item::Sheet(Sheet {
            uuid: sheet.uuid,
            name: sheet.name.clone(),
            file: sheet.file.clone(),
            at: to,
            size: sheet.size,
            pins: sheet.pins.clone(),
        }),
        Item::Bus(bus) => {
            let mut moved = bus.clone();
            let delta = sub(to, bus.points.first().copied().unwrap_or(to));
            moved.points = bus.points.iter().map(|p| add(*p, delta)).collect();
            Item::Bus(moved)
        }
        Item::BusEntry(entry) => Item::BusEntry(crate::schematic::BusEntry {
            uuid: entry.uuid,
            at: to,
            size: entry.size,
        }),
        Item::NoConnect(no_connect) => Item::NoConnect(NoConnect {
            uuid: no_connect.uuid,
            at: to,
        }),
        Item::Text(text) => Item::Text(Text {
            uuid: text.uuid,
            text: text.text.clone(),
            at: to,
            rotation: text.rotation,
        }),
    })
}

/// The item turned by `degrees` about `anchor`. The rotation is exact: no
/// grid snapping, so a wire keeps its length and shape whatever the anchor.
fn turn(item: &Item, anchor: Point, degrees: Degrees) -> Result<Item, RotateError> {
    let turn = |point: Point| rotate_point(point, anchor, degrees);
    Ok(match item {
        Item::Symbol(symbol) => {
            let mut turned = symbol.clone();
            turned.at.rotation = Degrees(turned.at.rotation.0 + degrees.0);
            Item::Symbol(turned)
        }
        Item::Wire(wire) => {
            let mut turned = wire.clone();
            turned.points = wire.points.iter().map(|p| turn(*p)).collect();
            Item::Wire(turned)
        }
        Item::Junction(junction) => Item::Junction(Junction {
            uuid: junction.uuid,
            at: turn(junction.at),
        }),
        Item::Label(label) => Item::Label(Label {
            uuid: label.uuid,
            kind: label.kind,
            text: label.text.clone(),
            at: turn(label.at),
            rotation: Degrees(label.rotation.0 + degrees.0),
            scope: label.scope.clone(),
        }),
        Item::Sheet(sheet) => Item::Sheet(Sheet {
            uuid: sheet.uuid,
            name: sheet.name.clone(),
            file: sheet.file.clone(),
            at: turn(sheet.at),
            size: sheet.size,
            pins: sheet.pins.clone(),
        }),
        Item::Bus(bus) => {
            let mut turned = bus.clone();
            turned.points = bus.points.iter().map(|p| turn(*p)).collect();
            Item::Bus(turned)
        }
        Item::BusEntry(entry) => Item::BusEntry(crate::schematic::BusEntry {
            uuid: entry.uuid,
            at: turn(entry.at),
            size: entry.size,
        }),
        Item::NoConnect(no_connect) => Item::NoConnect(NoConnect {
            uuid: no_connect.uuid,
            at: turn(no_connect.at),
        }),
        Item::Text(text) => Item::Text(Text {
            uuid: text.uuid,
            text: text.text.clone(),
            at: turn(text.at),
            rotation: Degrees(text.rotation.0 + degrees.0),
        }),
    })
}

/// The item mirrored across `axis`. Mirroring about the X axis toggles the
/// symbol's X mirror flag, mirroring about the Y axis toggles its Y mirror
/// flag; the flag is absent when unset.
fn reflect(item: &Item, axis: Mirror) -> Result<Item, MirrorError> {
    let flip = |point: Point| mirror_point(point, axis);
    Ok(match item {
        Item::Symbol(symbol) => {
            let mut flipped = symbol.clone();
            flipped.at.mirror = match symbol.at.mirror {
                None => Some(axis),
                Some(flag) if flag == axis => None,
                Some(other) => Some(other),
            };
            flipped.at.position = flip(symbol.at.position);
            Item::Symbol(flipped)
        }
        Item::Wire(wire) => {
            let mut flipped = wire.clone();
            flipped.points = wire.points.iter().map(|p| flip(*p)).collect();
            Item::Wire(flipped)
        }
        Item::Junction(junction) => Item::Junction(Junction {
            uuid: junction.uuid,
            at: flip(junction.at),
        }),
        Item::Label(label) => Item::Label(Label {
            uuid: label.uuid,
            kind: label.kind,
            text: label.text.clone(),
            at: flip(label.at),
            rotation: label.rotation,
            scope: label.scope.clone(),
        }),
        Item::Sheet(sheet) => Item::Sheet(Sheet {
            uuid: sheet.uuid,
            name: sheet.name.clone(),
            file: sheet.file.clone(),
            at: flip(sheet.at),
            size: sheet.size,
            pins: sheet.pins.clone(),
        }),
        Item::Bus(bus) => {
            let mut flipped = bus.clone();
            flipped.points = bus.points.iter().map(|p| flip(*p)).collect();
            Item::Bus(flipped)
        }
        Item::BusEntry(entry) => Item::BusEntry(crate::schematic::BusEntry {
            uuid: entry.uuid,
            at: flip(entry.at),
            size: entry.size,
        }),
        Item::NoConnect(no_connect) => Item::NoConnect(NoConnect {
            uuid: no_connect.uuid,
            at: flip(no_connect.at),
        }),
        Item::Text(text) => Item::Text(Text {
            uuid: text.uuid,
            text: text.text.clone(),
            at: flip(text.at),
            rotation: text.rotation,
        }),
    })
}

fn add(a: Point, b: Point) -> Point {
    Point {
        x: crate::geometry::Millimetres(a.x.0 + b.x.0),
        y: crate::geometry::Millimetres(a.y.0 + b.y.0),
    }
}

fn sub(a: Point, b: Point) -> Point {
    Point {
        x: crate::geometry::Millimetres(a.x.0 - b.x.0),
        y: crate::geometry::Millimetres(a.y.0 - b.y.0),
    }
}

/// The item `item` as a copy offset by `offset`, with a fresh UUID. Every
/// point moves by the offset; a symbol's placement position moves too. The
/// nested pins of a symbol and the pins of a sheet get fresh UUIDs as well,
/// so the copy collides with nothing.
fn copy(item: &Item, offset: Point) -> Item {
    let moved = |point: Point| add(point, offset);
    match item {
        Item::Symbol(symbol) => {
            let mut copy = symbol.clone();
            copy.uuid = Uuid::new_v4();
            copy.at.position = moved(symbol.at.position);
            copy.pins = symbol
                .pins
                .iter()
                .map(|pin| crate::schematic::PinInstance {
                    uuid: Uuid::new_v4(),
                    number: pin.number.clone(),
                })
                .collect();
            Item::Symbol(copy)
        }
        Item::Wire(wire) => {
            let mut copy = wire.clone();
            copy.uuid = Uuid::new_v4();
            copy.points = wire.points.iter().copied().map(moved).collect();
            Item::Wire(copy)
        }
        Item::Junction(junction) => Item::Junction(Junction {
            uuid: Uuid::new_v4(),
            at: moved(junction.at),
        }),
        Item::Label(label) => Item::Label(Label {
            uuid: Uuid::new_v4(),
            kind: label.kind,
            text: label.text.clone(),
            at: moved(label.at),
            rotation: label.rotation,
            scope: label.scope.clone(),
        }),
        Item::Sheet(sheet) => Item::Sheet(Sheet {
            uuid: Uuid::new_v4(),
            name: sheet.name.clone(),
            file: sheet.file.clone(),
            at: moved(sheet.at),
            size: sheet.size,
            pins: sheet
                .pins
                .iter()
                .map(|pin| crate::schematic::SheetPin {
                    uuid: Uuid::new_v4(),
                    name: pin.name.clone(),
                    at: moved(pin.at),
                    rotation: pin.rotation,
                    direction: pin.direction,
                })
                .collect(),
        }),
        Item::Bus(bus) => {
            let mut copy = bus.clone();
            copy.uuid = Uuid::new_v4();
            copy.points = bus.points.iter().copied().map(moved).collect();
            Item::Bus(copy)
        }
        Item::BusEntry(entry) => Item::BusEntry(crate::schematic::BusEntry {
            uuid: Uuid::new_v4(),
            at: moved(entry.at),
            size: entry.size,
        }),
        Item::NoConnect(no_connect) => Item::NoConnect(NoConnect {
            uuid: Uuid::new_v4(),
            at: moved(no_connect.at),
        }),
        Item::Text(text) => Item::Text(Text {
            uuid: Uuid::new_v4(),
            text: text.text.clone(),
            at: moved(text.at),
            rotation: text.rotation,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::change::ApplyError;
    use crate::geometry::{DEFAULT_GRID, Millimetres, Placement};
    use crate::schematic::{SymbolInstance, Wire};

    fn at(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn document() -> Schematic {
        let mut document = Schematic::new("test");
        let symbol = SymbolInstance::new(
            "Device:R",
            Placement {
                position: at(10.0, 20.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        document.items.push(Item::Symbol(symbol));
        document.items.push(Item::Wire(Wire::new(vec![
            at(10.0, 20.0),
            at(30.0, 20.0),
            at(30.0, 40.0),
        ])));
        document
    }

    fn symbol_uuid(document: &Schematic) -> Uuid {
        document
            .items
            .iter()
            .find_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol.uuid),
                _ => None,
            })
            .expect("fixture holds a symbol")
    }

    fn wire_uuid(document: &Schematic) -> Uuid {
        document
            .items
            .iter()
            .find_map(|item| match item {
                Item::Wire(wire) => Some(wire.uuid),
                _ => None,
            })
            .expect("fixture holds a wire")
    }

    #[test]
    fn place_appends_the_symbol_and_returns_one_change_set() {
        let document = document();
        let symbol = SymbolInstance::new("Device:R", Placement::default());
        let changes = place(&document, &symbol);
        assert_eq!(changes.operations.len(), 1);
        let mut applied = document.clone();
        let inverse = changes.apply(&mut applied).unwrap();
        assert_eq!(applied.items.len(), 3);
        match &applied.items[2] {
            Item::Symbol(placed) => assert_eq!(placed.uuid, symbol.uuid),
            other => panic!("expected the symbol last, got {other:?}"),
        }
        let mut undone = applied.clone();
        inverse.apply(&mut undone).unwrap();
        assert_eq!(undone.items.len(), 2);
    }

    #[test]
    fn move_snaps_to_the_grid_and_keeps_the_wire_shape() {
        let document = document();
        let wire = wire_uuid(&document);
        let changes = move_item(&document, wire, at(12.7, 21.3), DEFAULT_GRID).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        let Item::Wire(moved) = &applied.items[1] else {
            panic!("expected a wire")
        };
        assert_eq!(moved.points[0], at(12.7, 20.32));
        assert_eq!(moved.points[1], at(32.7, 20.32));
        assert_eq!(moved.points[2], at(32.7, 40.32));
    }

    #[test]
    fn move_of_a_missing_item_is_an_error_and_leaves_the_document_alone() {
        let document = document();
        let missing = Uuid::new_v4();
        assert_eq!(
            move_item(&document, missing, at(0.0, 0.0), DEFAULT_GRID),
            Err(MoveError::NotFound { uuid: missing })
        );
        assert_eq!(document.items.len(), 2);
    }

    #[test]
    fn move_of_a_sheet_pin_is_refused() {
        let mut document = document();
        let mut sheet = Sheet::new(
            "power",
            "power.kicad_sch",
            at(0.0, 0.0),
            crate::geometry::Size {
                width: Millimetres(10.0),
                height: Millimetres(10.0),
            },
        );
        sheet.pins.push(crate::schematic::SheetPin::new(
            "VIN",
            at(5.0, 5.0),
            crate::schematic::SheetPinDirection::Input,
        ));
        document.items.push(Item::Sheet(sheet));
        let pin = document.items.iter().find_map(|item| match item {
            Item::Sheet(sheet) => sheet.pins.first().map(|pin| pin.uuid),
            _ => None,
        });
        assert!(matches!(
            move_item(&document, pin.unwrap(), at(1.0, 1.0), DEFAULT_GRID),
            Err(MoveError::NotMovable { .. })
        ));
    }

    #[test]
    fn rotate_turns_a_wire_about_its_anchor_in_quarter_turns() {
        let document = document();
        let wire = wire_uuid(&document);
        let changes = rotate(&document, wire, at(10.0, 20.0), Degrees(90.0)).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        let Item::Wire(turned) = &applied.items[1] else {
            panic!("expected a wire")
        };
        assert_eq!(turned.points[0], at(10.0, 20.0));
        assert_eq!(turned.points[1], at(10.0, 40.0));
        assert_eq!(turned.points[2], at(-10.0, 40.0));
    }

    #[test]
    fn rotate_of_a_symbol_changes_only_its_placement_rotation() {
        let document = document();
        let symbol = symbol_uuid(&document);
        let changes = rotate(&document, symbol, at(0.0, 0.0), Degrees(180.0)).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        let Item::Symbol(turned) = &applied.items[0] else {
            panic!("expected a symbol")
        };
        assert_eq!(turned.at.rotation, Degrees(180.0));
        assert_eq!(turned.at.position, at(10.0, 20.0));
    }

    #[test]
    fn rotate_rejects_angles_that_are_not_quarter_turns() {
        let document = document();
        let wire = wire_uuid(&document);
        assert!(matches!(
            rotate(&document, wire, at(0.0, 0.0), Degrees(45.0)),
            Err(RotateError::NotQuarterTurn { .. })
        ));
    }

    #[test]
    fn mirror_flips_a_symbol_and_its_points() {
        let document = document();
        let symbol = symbol_uuid(&document);
        let changes = mirror(&document, symbol, Mirror::X).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        let Item::Symbol(flipped) = &applied.items[0] else {
            panic!("expected a symbol")
        };
        assert_eq!(flipped.at.position, at(-10.0, 20.0));
        assert_eq!(flipped.at.mirror, Some(Mirror::X));
    }

    #[test]
    fn delete_removes_the_item_and_its_inverse_restores_it() {
        let document = document();
        let wire = wire_uuid(&document);
        let changes = delete(&document, wire).unwrap();
        let mut applied = document.clone();
        let inverse = changes.apply(&mut applied).unwrap();
        assert_eq!(applied.items.len(), 1);
        let mut undone = applied.clone();
        inverse.apply(&mut undone).unwrap();
        assert_eq!(undone.items.len(), 2);
        assert!(undone.items.iter().any(|item| item.uuid() == wire));
    }

    #[test]
    fn nudge_moves_an_item_relative_to_where_it_is_and_snaps_to_the_grid() {
        let document = document();
        let symbol = symbol_uuid(&document);
        let changes = nudge(&document, symbol, at(1.0, 2.0), DEFAULT_GRID).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        let Item::Symbol(moved) = &applied.items[0] else {
            panic!("expected a symbol")
        };
        // the symbol sits at (10, 20); +(1, 2) snaps to the grid
        assert_eq!(moved.at.position, at(10.16, 22.86));
    }

    #[test]
    fn nudge_of_a_missing_item_is_an_error() {
        let document = document();
        let missing = Uuid::new_v4();
        assert_eq!(
            nudge(&document, missing, at(1.0, 0.0), DEFAULT_GRID),
            Err(MoveError::NotFound { uuid: missing })
        );
    }

    #[test]
    fn delete_of_a_missing_item_is_an_error() {
        let document = document();
        let missing = Uuid::new_v4();
        assert_eq!(
            delete(&document, missing),
            Err(DeleteError::NotFound { uuid: missing })
        );
    }

    #[test]
    fn every_builder_change_set_serialises_with_its_operations() {
        let document = document();
        let symbol = symbol_uuid(&document);
        let sets = [
            place(
                &document,
                &SymbolInstance::new("Device:R", Placement::default()),
            ),
            move_item(&document, symbol, at(10.0, 20.0), DEFAULT_GRID).unwrap(),
            rotate(&document, symbol, at(0.0, 0.0), Degrees(90.0)).unwrap(),
            mirror(&document, symbol, Mirror::X).unwrap(),
            delete(&document, symbol).unwrap(),
        ];
        for changes in sets {
            let value = serde_json::to_value(&changes).unwrap();
            assert!(value["operations"].is_array());
            assert!(!value["operations"].as_array().unwrap().is_empty());
        }
    }

    #[test]
    fn applying_a_builder_change_set_then_its_inverse_restores_the_document() {
        let document = document();
        let symbol = symbol_uuid(&document);
        let wire = wire_uuid(&document);
        for changes in [
            move_item(&document, symbol, at(5.08, 12.7), DEFAULT_GRID).unwrap(),
            rotate(&document, wire, at(10.0, 20.0), Degrees(90.0)).unwrap(),
            mirror(&document, wire, Mirror::Y).unwrap(),
        ] {
            let mut applied = document.clone();
            let inverse = changes.apply(&mut applied).unwrap();
            let mut undone = applied.clone();
            inverse.apply(&mut undone).unwrap();
            assert_eq!(undone.items, document.items);
        }
    }

    #[test]
    fn a_change_set_with_a_bad_index_reports_index_out_of_bounds() {
        let document = document();
        let changes = ChangeSet::new(vec![Operation::Add {
            index: 99,
            item: Item::Junction(Junction::new(at(0.0, 0.0))),
        }]);
        let mut applied = document.clone();
        assert_eq!(
            changes.apply(&mut applied),
            Err(ApplyError::IndexOutOfBounds { index: 99 })
        );
    }

    #[test]
    fn duplicate_copies_the_item_offset_with_a_fresh_uuid() {
        let document = document();
        let wire = wire_uuid(&document);
        let changes = duplicate(&document, wire, at(5.08, 0.0)).unwrap();
        let mut applied = document.clone();
        changes.apply(&mut applied).unwrap();
        assert_eq!(applied.items.len(), 3);
        let Item::Wire(copy) = &applied.items[2] else {
            panic!("expected a wire")
        };
        assert_ne!(copy.uuid, wire);
        assert_eq!(copy.points[0], at(15.08, 20.0));
        assert_eq!(copy.points[1], at(35.08, 20.0));
        assert_eq!(copy.points[2], at(35.08, 40.0));
    }

    #[test]
    fn duplicate_of_a_missing_item_is_an_error() {
        let document = document();
        let missing = Uuid::new_v4();
        assert_eq!(
            duplicate(&document, missing, at(0.0, 0.0)),
            Err(DuplicateError::NotFound { uuid: missing })
        );
        assert_eq!(document.items.len(), 2);
    }

    #[test]
    fn duplicate_of_a_sheet_pin_is_refused() {
        let mut document = document();
        let mut sheet = Sheet::new(
            "power",
            "power.kicad_sch",
            at(0.0, 0.0),
            crate::geometry::Size {
                width: Millimetres(10.0),
                height: Millimetres(10.0),
            },
        );
        sheet.pins.push(crate::schematic::SheetPin::new(
            "IN",
            at(0.0, 0.0),
            crate::schematic::SheetPinDirection::Input,
        ));
        document.items.push(Item::Sheet(sheet));
        let pin = document.items.iter().find_map(|item| match item {
            Item::Sheet(sheet) => sheet.pins.first().map(|pin| pin.uuid),
            _ => None,
        });
        assert!(matches!(
            duplicate(&document, pin.unwrap(), at(0.0, 0.0)),
            Err(DuplicateError::NotDuplicable { .. })
        ));
    }
}
