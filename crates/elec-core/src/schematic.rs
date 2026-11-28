//! Typed model of one schematic sheet.

use crate::geometry::{Degrees, Placement, Point, Size};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// One schematic sheet: the data every tool reads and edits.
///
/// UUIDs identify items across tools, change sets and files, so they are
/// minted once when an item is created and never derived from content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Schematic {
    pub uuid: Uuid,
    /// File format version the document was read from or will be written as.
    pub version: u32,
    /// Name of the program that wrote the file.
    pub generator: String,
    pub items: Vec<Item>,
}

/// One placed thing on a sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Item {
    Symbol(SymbolInstance),
    Wire(Wire),
    Junction(Junction),
    Label(Label),
    Sheet(Sheet),
    Bus(Bus),
    BusEntry(BusEntry),
    NoConnect(NoConnect),
    Text(Text),
}

/// Something in a schematic that owns a UUID.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemRef<'a> {
    Item(&'a Item),
    SheetPin(&'a SheetPin),
}

/// An instance of a library symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolInstance {
    pub uuid: Uuid,
    /// Library identifier, such as `Device:R`.
    pub lib_id: String,
    pub at: Placement,
    pub unit: u32,
    pub body_style: u32,
    pub in_bom: bool,
    pub on_board: bool,
    pub dnp: bool,
    pub properties: Vec<Property>,
    pub pins: Vec<PinInstance>,
    pub instances: Vec<SymbolInstanceRef>,
}

/// A field of a symbol, such as `Reference` or `Footprint`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    pub value: String,
    pub hidden: bool,
}

/// One pin of a placed symbol.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinInstance {
    pub uuid: Uuid,
    pub number: String,
}

/// The reference and unit a symbol has in one project and sheet path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SymbolInstanceRef {
    pub project: String,
    /// KiCad sheet path, rooted at `/`.
    pub path: String,
    pub reference: String,
    pub unit: u32,
}

/// A run of connected wire segments between two or more points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Wire {
    pub uuid: Uuid,
    pub points: Vec<Point>,
}

/// A dot where three or more wires meet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Junction {
    pub uuid: Uuid,
    pub at: Point,
}

/// A net name attached to a point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Label {
    pub uuid: Uuid,
    pub kind: LabelKind,
    pub text: String,
    pub at: Point,
    pub rotation: Degrees,
}

/// The scope in which a label's name joins nets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelKind {
    Local,
    Global,
    Hierarchical,
    Power,
}

/// A hierarchical sub-sheet placed on this sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sheet {
    pub uuid: Uuid,
    pub name: String,
    /// File name of the sub-sheet, relative to the project.
    pub file: String,
    pub at: Point,
    pub size: Size,
    pub pins: Vec<SheetPin>,
}

/// A hierarchical pin on a sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SheetPin {
    pub uuid: Uuid,
    pub name: String,
    pub at: Point,
    pub direction: SheetPinDirection,
}

/// The electrical direction of a hierarchical pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SheetPinDirection {
    Input,
    Output,
    Bidirectional,
    TriState,
    Passive,
    Free,
    Unspecified,
}

/// A run of bus segments between two or more points.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    pub uuid: Uuid,
    pub points: Vec<Point>,
}

/// The short diagonal joining a bus to a wire.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BusEntry {
    pub uuid: Uuid,
    pub at: Point,
    pub size: Size,
}

/// A cross marking a pin that is intentionally left unconnected.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NoConnect {
    pub uuid: Uuid,
    pub at: Point,
}

/// Free text on the sheet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Text {
    pub uuid: Uuid,
    pub text: String,
    pub at: Point,
    pub rotation: Degrees,
}

impl Schematic {
    /// An empty sheet with a fresh UUID and no file format version.
    pub fn new(generator: &str) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            version: 0,
            generator: generator.to_string(),
            items: Vec::new(),
        }
    }

    /// The item or sheet pin with this UUID.
    pub fn find(&self, uuid: Uuid) -> Option<ItemRef<'_>> {
        let item = self.items.iter().find(|item| {
            item.uuid() == uuid
                || matches!(item, Item::Sheet(sheet) if sheet.pins.iter().any(|pin| pin.uuid == uuid))
        })?;
        match item {
            Item::Sheet(sheet) => sheet
                .pins
                .iter()
                .find(|pin| pin.uuid == uuid)
                .map_or(ItemRef::Item(item), ItemRef::SheetPin),
            _ => ItemRef::Item(item),
        }
        .into()
    }
}

impl Item {
    pub fn uuid(&self) -> Uuid {
        match self {
            Item::Symbol(item) => item.uuid,
            Item::Wire(item) => item.uuid,
            Item::Junction(item) => item.uuid,
            Item::Label(item) => item.uuid,
            Item::Sheet(item) => item.uuid,
            Item::Bus(item) => item.uuid,
            Item::BusEntry(item) => item.uuid,
            Item::NoConnect(item) => item.uuid,
            Item::Text(item) => item.uuid,
        }
    }
}

impl PinInstance {
    pub fn new(number: &str) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            number: number.to_string(),
        }
    }
}

impl SymbolInstance {
    /// Unit 1, body style 1, included in the BOM and board, with no fields.
    pub fn new(lib_id: &str, at: Placement) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            lib_id: lib_id.to_string(),
            at,
            unit: 1,
            body_style: 1,
            in_bom: true,
            on_board: true,
            dnp: false,
            properties: Vec::new(),
            pins: Vec::new(),
            instances: Vec::new(),
        }
    }
}

impl Wire {
    pub fn new(points: Vec<Point>) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            points,
        }
    }
}

impl Bus {
    pub fn new(points: Vec<Point>) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            points,
        }
    }
}

impl Junction {
    pub fn new(at: Point) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            at,
        }
    }
}

impl NoConnect {
    pub fn new(at: Point) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            at,
        }
    }
}

impl Label {
    pub fn new(kind: LabelKind, text: &str, at: Point, rotation: Degrees) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            kind,
            text: text.to_string(),
            at,
            rotation,
        }
    }
}

impl Sheet {
    pub fn new(name: &str, file: &str, at: Point, size: Size) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            name: name.to_string(),
            file: file.to_string(),
            at,
            size,
            pins: Vec::new(),
        }
    }
}

impl SheetPin {
    pub fn new(name: &str, at: Point, direction: SheetPinDirection) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            name: name.to_string(),
            at,
            direction,
        }
    }
}

impl BusEntry {
    pub fn new(at: Point, size: Size) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            at,
            size,
        }
    }
}

impl Text {
    pub fn new(text: &str, at: Point, rotation: Degrees) -> Self {
        Self {
            uuid: Uuid::new_v4(),
            text: text.to_string(),
            at,
            rotation,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Millimetres, Mirror};

    fn at(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn placement(x: f64, y: f64, deg: f64) -> Placement {
        Placement {
            position: at(x, y),
            rotation: Degrees(deg),
            mirror: None,
        }
    }

    /// One item of every kind, the order the `Item` variants are declared in.
    fn sample_items() -> Vec<Item> {
        let mut symbol = SymbolInstance::new("Device:R", placement(10.0, 20.0, 90.0));
        symbol.at.mirror = Some(Mirror::X);
        symbol.properties.push(Property {
            name: "Reference".to_string(),
            value: "R1".to_string(),
            hidden: false,
        });
        symbol.pins.push(PinInstance::new("1"));
        symbol.instances.push(SymbolInstanceRef {
            project: "demo".to_string(),
            path: "/00000000-0000-0000-0000-000000000001".to_string(),
            reference: "R1".to_string(),
            unit: 1,
        });
        let mut sheet = Sheet::new(
            "power",
            "power.kicad_sch",
            at(50.0, 50.0),
            Size {
                width: Millimetres(20.0),
                height: Millimetres(10.0),
            },
        );
        sheet.pins.push(SheetPin::new(
            "VIN",
            at(50.0, 55.0),
            SheetPinDirection::Input,
        ));
        vec![
            Item::Symbol(symbol),
            Item::Wire(Wire::new(vec![at(0.0, 0.0), at(2.54, 0.0), at(2.54, 2.54)])),
            Item::Junction(Junction::new(at(2.54, 0.0))),
            Item::Label(Label::new(
                LabelKind::Global,
                "VCC",
                at(2.54, 0.0),
                Degrees(0.0),
            )),
            Item::Sheet(sheet),
            Item::Bus(Bus::new(vec![at(0.0, 30.0), at(20.0, 30.0)])),
            Item::BusEntry(BusEntry::new(
                at(5.0, 30.0),
                Size {
                    width: Millimetres(1.27),
                    height: Millimetres(1.27),
                },
            )),
            Item::NoConnect(NoConnect::new(at(12.7, 20.0))),
            Item::Text(Text::new("Note", at(5.0, 5.0), Degrees(0.0))),
        ]
    }

    fn sample_document() -> Schematic {
        let mut document = Schematic::new("elecagent");
        document.version = 20250114;
        document.items = sample_items();
        document
    }

    #[test]
    fn new_items_get_distinct_uuids() {
        let items = sample_items();
        let mut ids: Vec<Uuid> = items.iter().map(Item::uuid).collect();
        for item in &items {
            if let Item::Sheet(sheet) = item {
                ids.extend(sheet.pins.iter().map(|pin| pin.uuid));
            }
            if let Item::Symbol(symbol) = item {
                ids.extend(symbol.pins.iter().map(|pin| pin.uuid));
            }
        }
        for (index, id) in ids.iter().enumerate() {
            assert!(other_ids_are_unique(&ids, index), "{id} is not unique");
        }
    }

    fn other_ids_are_unique(ids: &[Uuid], index: usize) -> bool {
        !ids.iter()
            .enumerate()
            .any(|(i, id)| i != index && id == &ids[index])
    }

    #[test]
    fn item_json_carries_a_snake_case_kind() {
        let expected = [
            "symbol",
            "wire",
            "junction",
            "label",
            "sheet",
            "bus",
            "bus_entry",
            "no_connect",
            "text",
        ];
        for (item, kind) in sample_items().iter().zip(expected) {
            assert_eq!(
                serde_json::to_value(item).unwrap()["type"],
                kind,
                "{item:?}"
            );
        }
    }

    #[test]
    fn enums_are_json_names() {
        let sheet = SheetPin::new("CLK", at(0.0, 0.0), SheetPinDirection::TriState);
        assert_eq!(
            serde_json::to_value(&sheet).unwrap()["direction"],
            "tri_state"
        );
        let label = Label::new(LabelKind::Hierarchical, "a", at(0.0, 0.0), Degrees(0.0));
        assert_eq!(
            serde_json::to_value(&label).unwrap()["kind"],
            "hierarchical"
        );
    }

    #[test]
    fn document_round_trips_through_json() {
        let document = sample_document();
        let json = serde_json::to_string(&document).unwrap();
        assert_eq!(serde_json::from_str::<Schematic>(&json).unwrap(), document);
    }

    #[test]
    fn documents_are_equal_only_when_every_item_is() {
        let document = sample_document();
        assert_eq!(document.clone(), document);

        let mut moved = document.clone();
        let Item::Wire(wire) = &mut moved.items[1] else {
            panic!("second item is a wire");
        };
        wire.points[1] = at(5.08, 0.0);
        assert_ne!(moved, document);

        let mut relabelled = document.clone();
        let Item::Label(label) = &mut relabelled.items[3] else {
            panic!("fourth item is a label");
        };
        label.text = "GND".to_string();
        assert_ne!(relabelled, document);
    }

    #[test]
    fn find_returns_the_item_with_that_uuid() {
        let document = sample_document();
        for item in &document.items {
            assert_eq!(document.find(item.uuid()), Some(ItemRef::Item(item)));
        }
    }

    #[test]
    fn find_reaches_sheet_pins() {
        let document = sample_document();
        let Item::Sheet(sheet) = &document.items[4] else {
            panic!("fifth item is a sheet");
        };
        assert_eq!(
            document.find(sheet.pins[0].uuid),
            Some(ItemRef::SheetPin(&sheet.pins[0]))
        );
    }

    #[test]
    fn find_rejects_unknown_uuids() {
        assert_eq!(sample_document().find(Uuid::new_v4()), None);
    }

    #[test]
    fn new_document_is_empty_with_its_own_uuid() {
        let a = Schematic::new("elecagent");
        let b = Schematic::new("elecagent");
        assert!(a.items.is_empty());
        assert_eq!(a.generator, "elecagent");
        assert_ne!(a.uuid, b.uuid);
    }
}
