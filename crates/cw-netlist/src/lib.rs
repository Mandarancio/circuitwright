//! Connectivity resolution: wires, junctions and symbol pins joined into
//! nets.
//!
//! [`resolve`] walks a document with its library symbols and unions every
//! point two items share. The result is a [`Netlist`]: each net holds the
//! items and pins that form it, and the pins a net does not reach are
//! reported as unconnected.
//!
//! [`resolve_flattened`] first substitutes every sheet instance's sub-sheet
//! into the parent document — symbols, wires and labels offset by the sheet
//! position, sheet pins merged into their parent labels — so hierarchy
//! resolves as one netlist, the way KiCad's own netlist export does.

use std::collections::BTreeMap;

pub mod parity;

use cw_core::geometry::{Millimetres, Mirror, Point};
use cw_core::schematic::{
    Item, Label, LabelKind, Schematic, SheetPin, SymbolInstance, SymbolInstanceRef, Wire,
};
use cw_kicad::sch::{LibPin, LibSymbol};
use uuid::Uuid;

/// The resolution grid, in millimetres: points closer than this count as
/// the same point, which absorbs the float noise of rotations, mirrors and
/// placement arithmetic.
const TOLERANCE: f64 = 1e-4;

/// The node-grid step: points within half this of each other share a key,
/// so float noise of the order of a hundredth of a millimetre cannot split
/// one point in two.
const KEY_STEP: f64 = 1e-2;

/// The result of resolving a document: the nets it forms and what it does
/// not connect.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Netlist {
    /// Every symbol the document placed, in document order, with its
    /// rewritten instance references.
    pub symbols: Vec<SymbolInstance>,
    /// The nets, in the order their first item appears in the document.
    pub nets: Vec<Net>,
    /// Pins no net reaches, as `(symbol, pin number)` pairs in document
    /// order.
    pub unconnected: Vec<UnconnectedPin>,
}

/// One connected group of items and pins.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Net {
    /// The items whose endpoints lie in the net: the UUIDs of wires and
    /// junctions, in document order, and then those of labels.
    pub items: Vec<Uuid>,
    /// The symbol pins in the net, as `(symbol, pin number)` pairs in
    /// document order.
    pub pins: Vec<PinRef>,
    /// The net's name, after the KiCad naming priority below. Empty when no
    /// label names the net.
    pub name: String,
}

/// The KiCad net-naming priority: a global or power label names the net
/// outright; a local label names every net on the sheet it is on; otherwise
/// KiCad auto-generates a name from the first net's items.
///
/// Priority within one class follows KiCad: global labels win over power
/// labels, which win over local labels; the first label in document order
/// wins within a class.
///
/// A local label's net name takes a `/` prefix on the document's own sheet;
/// under a sheet instance, KiCad scopes local labels to the sheet and names
/// the net after the instance, so the name gains the sheet's path as a
/// prefix.
fn net_name(labels: &[&Label]) -> String {
    let best = labels
        .iter()
        .filter(|label| label.kind != LabelKind::Hierarchical)
        .min_by_key(|label| match label.kind {
            LabelKind::Global => 0,
            LabelKind::Power => 1,
            LabelKind::Local => 2,
            LabelKind::Hierarchical => 3,
        });
    match best {
        None => String::new(),
        Some(label) => match label.kind {
            // KiCad writes a local label's net name with a `/` prefix, or,
            // on a sub-sheet, the sheet instance's name as a prefix; a
            // global label keeps its text as the net name.
            LabelKind::Local => {
                if label.scope.is_empty() {
                    format!("/{}", label.text)
                } else {
                    format!("/{}/{}", label.scope, label.text)
                }
            }
            _ => label.text.clone(),
        },
    }
}

/// A KiCad auto-generated net name for a net no label names: the first item
/// UUID's first segment, as KiCad derives names from item references.
fn auto_name(items: &[Uuid]) -> String {
    items
        .first()
        .map(|uuid| uuid.to_string())
        .unwrap_or_default()
}

/// A symbol pin, identified by its symbol and number.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PinRef {
    pub symbol: Uuid,
    pub number: String,
}

/// A pin the document holds that no net reaches.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct UnconnectedPin {
    pub symbol: Uuid,
    pub number: String,
}

/// Joins the wires, junctions and symbol pins of `document` into nets.
///
/// A pin joins the net when its placed position equals a wire endpoint or a
/// junction; a wire endpoint joins the net when it equals another wire's
/// endpoint, a junction, or lies on another wire's segment — a wire ending
/// on another wire is the same net, and its junction is drawn by the editor.
/// Wires that only cross stay in different nets. Labels of one name join what
/// they are on.
///
/// Sub-sheets are skipped: use [`resolve_flattened`] for a hierarchy.
pub fn resolve(document: &Schematic, library: &[LibSymbol]) -> Netlist {
    let mut union = UnionFind::new();
    let mut nodes: BTreeMap<Key, Uuid> = BTreeMap::new();
    join_document(&mut union, &mut nodes, document, library);
    merge_labels(&mut union, &mut nodes, document);
    collect(document, library, &union, &nodes)
}

/// Joins the wires, junctions and symbol pins of `document` into nets,
/// substituting every sub-sheet instance's contents first.
///
/// The sub-sheet files are resolved relative to `sheet_dir`, which names the
/// directory the root sheet sits in. A sheet file that cannot be read, or a
/// sheet whose own file holds sub-sheets, is reported as an error.
pub fn resolve_flattened(
    document: &Schematic,
    library: &[LibSymbol],
    sheet_dir: &std::path::Path,
) -> Result<Netlist, FlattenError> {
    // The sub-sheets carry their own `lib_symbols`: a root sheet's library
    // is often empty and the symbols the sub-sheets place are named only
    // there, so every sheet's library joins the union the resolver reads.
    let merged = library.to_vec();
    let (flattened, bridges) = flatten(document, sheet_dir)?;
    let mut union = UnionFind::new();
    let mut nodes: BTreeMap<Key, Uuid> = BTreeMap::new();
    join_document(&mut union, &mut nodes, &flattened, &merged);
    bridge_sheet_pins(&mut union, &mut nodes, &bridges);
    merge_labels(&mut union, &mut nodes, &flattened);
    Ok(collect(&flattened, &merged, &union, &nodes))
}

/// The union-find and node pass over one document: wires, junctions, labels
/// and placed pins, plus endpoint-on-wire and label-on-wire joins.
fn join_document(
    union: &mut UnionFind,
    nodes: &mut BTreeMap<Key, Uuid>,
    document: &Schematic,
    library: &[LibSymbol],
) {
    // Every wire and junction point is a node; wire segments are edges
    // between their own consecutive points, so a polyline stays one net.
    for item in &document.items {
        match item {
            Item::Wire(wire) => {
                let ids: Vec<Uuid> = wire
                    .points
                    .iter()
                    .map(|p| node(union, nodes, *p))
                    .collect();
                for pair in ids.windows(2) {
                    union.union(pair[0], pair[1]);
                }
            }
            Item::Junction(junction) => {
                let id = node(union, nodes, junction.at);
                union.touch(id);
            }
            Item::Label(label) => {
                // A label's point is a node so the label attaches to the net
                // it sits on, whether it sits at a wire endpoint or on a
                // wire segment.
                let id = node(union, nodes, label.at);
                union.touch(id);
            }
            Item::Symbol(symbol) => {
                for pin in placed_pins(symbol, library) {
                    let id = node(union, nodes, pin.at);
                    union.touch(id);
                }
            }
            _ => {}
        }
    }

    // Endpoint-on-wire: a wire endpoint equal to a point of another wire's
    // segment joins that wire's net.
    let wires: Vec<&Wire> = document
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Wire(wire) => Some(wire),
            _ => None,
        })
        .collect();
    for wire in &wires {
        let mut endpoints = Vec::new();
        if let Some(first) = wire.points.first() {
            endpoints.push(*first);
        }
        if let Some(last) = wire.points.last() {
            endpoints.push(*last);
        }
        for other in &wires {
            if other.uuid == wire.uuid {
                continue;
            }
            for point in &endpoints {
                for pair in other.points.windows(2) {
                    if on_segment(*point, pair[0], pair[1]) {
                        let from = node(union, nodes, *point);
                        let to = node(union, nodes, pair[0]);
                        union.union(from, to);
                        break;
                    }
                }
            }
        }
    }

    // A label sitting on a wire's segment, not at an endpoint, joins that
    // wire's net.
    let labels: Vec<&Label> = document
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Label(label) => Some(label),
            _ => None,
        })
        .collect();
    for label in &labels {
        for wire in &wires {
            for pair in wire.points.windows(2) {
                if on_segment(label.at, pair[0], pair[1]) {
                    let from = node(union, nodes, label.at);
                    let to = node(union, nodes, pair[0]);
                    union.union(from, to);
                    break;
                }
            }
        }
    }
}

/// A sub-sheet that cannot be resolved: a file missing or unreadable, or a
/// sheet whose own file holds sub-sheets.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct FlattenError {
    /// What went wrong, as a message naming the sheet.
    pub message: String,
}

impl std::fmt::Display for FlattenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for FlattenError {}

/// The error helper: a flatten failure with one message.
fn flatten_error(message: impl Into<String>) -> FlattenError {
    FlattenError {
        message: message.into(),
    }
}

/// A sheet pin's bridge: the sub-sheet instance's hierarchical label of
/// the same name, at its position inside the instance, joins the pin's node
/// on the parent sheet so the pin and the sub-sheet's net are one net.
#[derive(Debug, Clone)]
pub struct PinBridge {
    /// The sheet instance's name, for the error message.
    pub sheet_name: String,
    /// The pin's name, matching a hierarchical label's text.
    pub pin_name: String,
    /// The pin's position on the parent sheet.
    pub pin_at: Point,
    /// The sub-sheet instance's hierarchical label position on the parent.
    pub label_at: Point,
}

/// Unions each sheet pin with its own instance's hierarchical label of the
/// same name. The label sits at the instance's position plus the pin's
/// offset inside the sub-sheet; the pin sits at the instance's position.
/// They are not the same point, so the bridge is explicit.
fn bridge_sheet_pins(union: &mut UnionFind, nodes: &mut BTreeMap<Key, Uuid>, bridges: &[PinBridge]) {
    for bridge in bridges {
        let pin_node = node(union, nodes, bridge.pin_at);
        let label_node = node(union, nodes, bridge.label_at);
        union.union(pin_node, label_node);
    }
}

/// Unions the nets that labels give one name, as KiCad does: a global or
/// power label names a net of the whole design, and a local one a net of its
/// own sheet.
fn merge_labels(union: &mut UnionFind, nodes: &mut BTreeMap<Key, Uuid>, document: &Schematic) {
    let mut by_text: BTreeMap<(Option<&str>, &str), Uuid> = BTreeMap::new();
    for item in &document.items {
        let Item::Label(label) = item else {
            continue;
        };
        let scope = match label.kind {
            LabelKind::Global | LabelKind::Power => None,
            LabelKind::Local => Some(label.scope.as_str()),
            LabelKind::Hierarchical => continue,
        };
        let Some(&node) = nodes.get(&key_of(label.at)) else {
            continue;
        };
        match by_text.get(&(scope, label.text.as_str())) {
            Some(&first) => union.union(first, node),
            None => {
                by_text.insert((scope, label.text.as_str()), node);
            }
        }
    }
}

/// Substitutes every sub-sheet instance's contents into `document`.
/// replaced by a fresh one, so a sheet used twice yields two distinct
/// instances. Local labels scope to the sheet they were written on, so the
/// net of a local label under an instance takes the instance's name as a
/// prefix, as KiCad's does; global, power and hierarchical labels keep
/// their scope. The instance's sheet pins become labels at the pin
/// positions, so a pin joins the parent net it bridges.
fn flatten(
    document: &Schematic,
    sheet_dir: &std::path::Path,
) -> Result<(Schematic, Vec<PinBridge>), FlattenError> {
    let mut root = document.clone();
    let bridges = flatten_into(&mut root, sheet_dir)?;
    Ok((root, bridges))
}

/// The substitution pass over `root`'s items.
///
/// A sub-sheet's content is stored in parent coordinates, so nothing moves.
/// Every symbol moves in with a fresh UUID, its instance reference taken
/// from the `Reference` property the sub-sheet file carries, so a sheet used
/// twice yields two distinct symbols. Wires, junctions and labels move in
/// with fresh UUIDs too; a local label's name scopes to the sheet instance
/// under which it sits, and the instance's sheet pins bridge the parent and
/// the sub-sheet nets through the labels the sub-sheet carries at the pin
/// positions.
fn flatten_into(
    root: &mut Schematic,
    sheet_dir: &std::path::Path,
) -> Result<Vec<PinBridge>, FlattenError> {
    // Collect the sheet instances first: the substitution rewrites items
    // while the walk reads them. The instance's position is the offset the
    // sub-sheet's contents move by.
    let sheets: Vec<(String, String, Uuid, Point, Vec<SheetPin>)> = root
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Sheet(sheet) => Some((
                sheet.name.clone(),
                sheet.file.clone(),
                sheet.uuid,
                sheet.at,
                sheet.pins.clone(),
            )),
            _ => None,
        })
        .collect();
    let mut pin_bridges: Vec<PinBridge> = Vec::new();
    for (name, file, sheet_uuid, offset, pins) in sheets {
        let path = sheet_dir.join(&file);
        let text = std::fs::read_to_string(&path).map_err(|error| {
            flatten_error(format!("cannot read sheet {}: {error}", path.display()))
        })?;
        let child: cw_kicad::sch::SchematicFile = cw_kicad::sch::read_schematic(&text)
            .map_err(|error| {
                flatten_error(format!("cannot read sheet {}: {error}", path.display()))
            })?;
        if child
            .document
            .items
            .iter()
            .any(|item| matches!(item, Item::Sheet(_)))
        {
            return Err(flatten_error(format!(
                "sheet {} holds sub-sheets, which flattening does not support",
                path.display()
            )));
        }
        // The instance's hierarchical labels, in document order: a sheet pin
        // bridges to the label of its own name.
        let mut labels: Vec<(String, Point)> = Vec::new();
        // The sub-sheet's contents live in the sub-sheet's own frame; moving
        // them to the instance's position on the parent keeps a sheet used
        // twice from overlapping its own instances.
        for mut item in child.document.items {
            match &mut item {
                Item::Symbol(symbol) => {
                    // The sub-sheet lists one instance per sheet path: pick
                    // the one for this sheet instance, else fall back to the
                    // `Reference` property, else the symbol UUID.
                    let path = format!("/{}/{}", root.uuid, sheet_uuid);
                    let reference = symbol
                        .instances
                        .iter()
                        .find(|instance| instance.path == path)
                        .map(|instance| instance.reference.clone())
                        .or_else(|| {
                            symbol
                                .properties
                                .iter()
                                .find(|property| property.name == "Reference")
                                .map(|property| property.value.clone())
                        })
                        .unwrap_or_else(|| symbol.uuid.to_string());
                    let mut copy = symbol.clone();
                    copy.uuid = Uuid::new_v4();
                    copy.instances = vec![SymbolInstanceRef {
                        path,
                        reference,
                        project: String::new(),
                        unit: copy.unit,
                    }];
                    shift_symbol(&mut copy, offset);
                    root.items.push(Item::Symbol(copy));
                }
                Item::Wire(wire) => {
                    wire.uuid = Uuid::new_v4();
                    shift_wire(wire, offset);
                    root.items.push(item);
                }
                Item::Junction(junction) => {
                    junction.uuid = Uuid::new_v4();
                    shift(&mut junction.at, offset);
                    root.items.push(item);
                }
                Item::Label(label) => {
                    // A local label scopes to the sheet instance it sits on:
                    // KiCad names the net of a sub-sheet's local label after
                    // the instance, `/amp_b/N1`. Hierarchical labels keep
                    // their text: they are the sheet's pins, and naming
                    // never reads them.
                    label.uuid = Uuid::new_v4();
                    shift(&mut label.at, offset);
                    if label.kind == LabelKind::Local {
                        label.scope = name.clone();
                    } else if label.kind == LabelKind::Hierarchical {
                        // The instance's hierarchical labels are its pins:
                        // remember where each sits so a sheet pin bridges to
                        // its own instance's label, by position, not by name.
                        labels.push((label.text.clone(), label.at));
                    }
                    root.items.push(item);
                }
                _ => {
                    root.items.push(item);
                }
            }
        }
        // Each sheet pin on the parent bridges to this instance's
        // hierarchical label of the same name.
        for pin in &pins {
            if let Some((_, label_at)) = labels.iter().find(|(text, _)| *text == pin.name) {
                pin_bridges.push(PinBridge {
                    sheet_name: name.clone(),
                    pin_name: pin.name.clone(),
                    pin_at: pin.at,
                    label_at: *label_at,
                });
            }
        }
    }
    // Drop the sheet instances: their contents are in the document now.
    root.items.retain(|item| !matches!(item, Item::Sheet(_)));
    Ok(pin_bridges)
}

/// Moves a point by an offset.
fn shift(point: &mut Point, by: Point) {
    point.x = Millimetres(point.x.0 + by.x.0);
    point.y = Millimetres(point.y.0 + by.y.0);
}

/// Moves a wire's points by an offset.
fn shift_wire(wire: &mut Wire, by: Point) {
    for point in &mut wire.points {
        shift(point, by);
    }
}

/// Moves a symbol's placement by an offset.
fn shift_symbol(symbol: &mut SymbolInstance, by: Point) {
    shift(&mut symbol.at.position, by);
}

/// The nets and unconnected pins of `document`, grouped by the root of each
/// node, in document order.
fn collect(
    document: &Schematic,
    library: &[LibSymbol],
    union: &UnionFind,
    nodes: &BTreeMap<Key, Uuid>,
) -> Netlist {
    let mut nets: Vec<Net> = Vec::new();
    let mut net_roots: Vec<Uuid> = Vec::new();
    let mut labels_of: BTreeMap<Uuid, Vec<&Label>> = BTreeMap::new();
    let mut index_of: BTreeMap<Uuid, usize> = BTreeMap::new();

    // Assign every payload to its net, in document order.
    for item in &document.items {
        match item {
            Item::Wire(wire) => {
                let Some(&first) = wire.points.first().and_then(|p| nodes.get(&key_of(*p))) else {
                    continue;
                };
                let root = union.root_of(first);
                let index = *index_of.entry(root).or_insert_with(|| {
                    nets.push(Net {
                        items: Vec::new(),
                        pins: Vec::new(),
                        name: String::new(),
                    });
                    net_roots.push(root);
                    nets.len() - 1
                });
                nets[index].items.push(wire.uuid);
            }
            Item::Junction(junction) => {
                let Some(&node) = nodes.get(&key_of(junction.at)) else {
                    continue;
                };
                let root = union.root_of(node);
                let index = *index_of.entry(root).or_insert_with(|| {
                    nets.push(Net {
                        items: Vec::new(),
                        pins: Vec::new(),
                        name: String::new(),
                    });
                    net_roots.push(root);
                    nets.len() - 1
                });
                nets[index].items.push(junction.uuid);
            }
            Item::Label(label) => {
                // A label names the net of the point it sits on, when that
                // point is a node of some net.
                let Some(&node) = nodes.get(&key_of(label.at)) else {
                    continue;
                };
                let root = union.root_of(node);
                labels_of.entry(root).or_default().push(label);
            }
            _ => {}
        }
    }

    // Pins: each symbol pin joins the net of its node, but only when the
    // node's group holds a wire, a junction or a label. A pin with no node,
    // or whose node is alone, is unconnected.
    let mut unconnected = Vec::new();
    for item in &document.items {
        let Item::Symbol(symbol) = item else {
            continue;
        };
        for pin in placed_pins(symbol, library) {
            let key = key_of(pin.at);
            let Some(&id) = nodes.get(&key) else {
                unconnected.push(UnconnectedPin {
                    symbol: symbol.uuid,
                    number: pin.number.clone(),
                });
                continue;
            };
            let root = union.root_of(id);
            let index = match index_of.get(&root) {
                Some(index) => *index,
                // A label on the pin itself makes it a net.
                None if labels_of.contains_key(&root) => {
                    nets.push(Net { items: Vec::new(), pins: Vec::new(), name: String::new() });
                    net_roots.push(root);
                    index_of.insert(root, nets.len() - 1);
                    nets.len() - 1
                }
                None => {
                    unconnected.push(UnconnectedPin {
                        symbol: symbol.uuid,
                        number: pin.number.clone(),
                    });
                    continue;
                }
            };
            nets[index].pins.push(PinRef {
                symbol: symbol.uuid,
                number: pin.number.clone(),
            });
        }
    }

    // Name each net: labels first, then a KiCad-style auto-generated name.
    for (index, net) in nets.iter_mut().enumerate() {
        let root = net_roots[index];
        let name = net_name(labels_of.get(&root).map(Vec::as_slice).unwrap_or(&[]));
        net.name = if name.is_empty() {
            auto_name(&net.items)
        } else {
            name
        };
        let labels = labels_of.get(&root).into_iter().flatten();
        net.items.extend(labels.map(|label| label.uuid));
    }

    Netlist {
        symbols: document
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol.clone()),
                _ => None,
            })
            .collect(),
        nets,
        unconnected,
    }
}

/// A placed pin: the library pin's position carried to the sheet by the
/// symbol's placement.
fn placed_pins(symbol: &SymbolInstance, library: &[LibSymbol]) -> Vec<PlacedPin> {
    let lib = library.iter().find(|lib| lib.lib_id == symbol.lib_id);
    let Some(lib) = lib else {
        return Vec::new();
    };
    let shows = |member_unit: u32, member_style: u32| {
        (member_unit == 0 || member_unit == symbol.unit)
            && (member_style == 0 || member_style == symbol.body_style)
    };
    lib.pins
        .iter()
        .filter(|pin| shows(pin.unit, pin.body_style))
        .map(|pin| PlacedPin {
            number: pin.number.clone(),
            at: place_pin(pin, symbol.at),
        })
        .collect()
}

/// Where the pin `number` of a placed symbol is on the sheet.
pub fn pin_at(symbol: &SymbolInstance, library: &[LibSymbol], number: &str) -> Option<Point> {
    let pins = placed_pins(symbol, library);
    // To the micrometre, for points computed apart to compare equal.
    let round = |v: Millimetres| Millimetres((v.0 * 1000.0).round() / 1000.0);
    pins.into_iter()
        .find(|pin| pin.number == number)
        .map(|pin| Point { x: round(pin.at.x), y: round(pin.at.y) })
}

/// A pin's library position carried to the sheet: library `y` grows upwards,
/// the placement turns it counter-clockwise and then mirrors it.
fn place_pin(pin: &LibPin, placement: cw_core::geometry::Placement) -> Point {
    let radians = placement.rotation.0.to_radians();
    let (sin, cos) = radians.sin_cos();
    let dx = pin.at.position.x.0;
    let dy = -pin.at.position.y.0;
    // Counter-clockwise as it is seen, with `y` growing downwards.
    let mut x = dx * cos + dy * sin;
    let mut y = dy * cos - dx * sin;
    match placement.mirror {
        Some(Mirror::X) => y = -y,
        Some(Mirror::Y) => x = -x,
        None => {}
    }
    Point {
        x: Millimetres(placement.position.x.0 + x),
        y: Millimetres(placement.position.y.0 + y),
    }
}

/// A pin of a symbol, placed on the sheet.
struct PlacedPin {
    number: String,
    at: Point,
}

/// Whether `point` lies on the segment from `a` to `b`, within tolerance.
fn on_segment(point: Point, a: Point, b: Point) -> bool {
    let cross = (b.x.0 - a.x.0) * (point.y.0 - a.y.0) - (b.y.0 - a.y.0) * (point.x.0 - a.x.0);
    if cross.abs() > TOLERANCE {
        return false;
    }
    point.x.0 >= a.x.0.min(b.x.0) - TOLERANCE
        && point.x.0 <= a.x.0.max(b.x.0) + TOLERANCE
        && point.y.0 >= a.y.0.min(b.y.0) - TOLERANCE
        && point.y.0 <= a.y.0.max(b.y.0) + TOLERANCE
}

/// A point key: coordinates rounded to the tolerance grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key(i64, i64);

/// The node key of a point: coordinates rounded to the node grid.
fn key_of(point: Point) -> Key {
    Key(
        (point.x.0 / KEY_STEP).round() as i64,
        (point.y.0 / KEY_STEP).round() as i64,
    )
}

fn node(union: &mut UnionFind, nodes: &mut BTreeMap<Key, Uuid>, point: Point) -> Uuid {
    let key = key_of(point);
    if let Some(&id) = nodes.get(&key) {
        return id;
    }
    let id = Uuid::new_v4();
    nodes.insert(key, id);
    union.make(id);
    id
}

/// Union-find: the roots group the items and pins of a net.
struct UnionFind {
    parent: BTreeMap<Uuid, Uuid>,
    touched: Vec<Uuid>,
}

impl UnionFind {
    fn new() -> Self {
        Self {
            parent: BTreeMap::new(),
            touched: Vec::new(),
        }
    }

    fn make(&mut self, id: Uuid) {
        self.parent.insert(id, id);
    }

    /// Marks a node as holding something of its own.
    fn touch(&mut self, id: Uuid) {
        if !self.touched.contains(&id) {
            self.touched.push(id);
        }
    }

    fn union(&mut self, a: Uuid, b: Uuid) {
        let ra = self.root(a);
        let rb = self.root(b);
        if ra != rb {
            self.parent.insert(ra, rb);
        }
    }

    fn root(&self, id: Uuid) -> Uuid {
        let mut current = id;
        while self.parent.get(&current) != Some(&current) {
            current = *self.parent.get(&current).expect("union-find parent");
        }
        current
    }

    fn root_of(&self, id: Uuid) -> Uuid {
        self.root(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::geometry::{Degrees, Placement};
    use cw_core::schematic::{Junction, SymbolInstance};
    use cw_kicad::sch::PinType;

    fn at(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn resistor() -> LibSymbol {
        LibSymbol {
            lib_id: "Device:R".to_string(),
            power: None,
            graphics: Vec::new(),
            pins: vec![
                LibPin {
                    number: "1".to_string(),
                    name: "1".to_string(),
                    pin_type: PinType::Passive,
                    at: Placement {
                        position: at(0.0, 0.0),
                        rotation: Degrees(0.0),
                        mirror: None,
                    },
                    length: Millimetres(2.54),
                    unit: 1,
                    body_style: 0,
                },
                LibPin {
                    number: "2".to_string(),
                    name: "2".to_string(),
                    pin_type: PinType::Passive,
                    at: Placement {
                        position: at(5.08, 0.0),
                        rotation: Degrees(0.0),
                        mirror: None,
                    },
                    length: Millimetres(2.54),
                    unit: 1,
                    body_style: 0,
                },
            ],
            pin_numbers: false,
            pin_names: false,
            pin_name_offset: Millimetres(0.0),
        }
    }

    fn symbol_at(position: Point) -> SymbolInstance {
        SymbolInstance::new(
            "Device:R",
            Placement {
                position,
                rotation: Degrees(0.0),
                mirror: None,
            },
        )
    }

    fn wire(points: Vec<Point>) -> Item {
        Item::Wire(Wire::new(points))
    }

    #[test]
    fn a_wire_and_the_pins_at_its_ends_form_one_net() {
        let mut document = Schematic::new("test");
        let symbol = symbol_at(at(0.0, 0.0));
        document.items.push(Item::Symbol(symbol.clone()));
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].items.len(), 1);
        assert_eq!(list.nets[0].pins.len(), 2);
        assert!(list.unconnected.is_empty());
    }

    #[test]
    fn a_junction_joins_two_wires_into_one_net() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document
            .items
            .push(Item::Junction(Junction::new(at(5.08, 0.0))));
        document
            .items
            .push(wire(vec![at(5.08, 0.0), at(10.16, 0.0)]));
        // Both wire ends carry pins, so the three items form one net.
        let symbol = symbol_at(at(0.0, 0.0));
        document.items.push(Item::Symbol(symbol.clone()));
        let symbol = symbol_at(at(10.16, 0.0));
        document.items.push(Item::Symbol(symbol));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].items.len(), 3);
    }

    #[test]
    fn a_wire_ending_on_another_wire_is_the_same_net() {
        let mut document = Schematic::new("test");
        document
            .items
            .push(wire(vec![at(0.0, 0.0), at(10.16, 0.0)]));
        document
            .items
            .push(wire(vec![at(5.08, 0.0), at(5.08, 5.08)]));
        // Both wire ends carry pins, so the two wires form one net.
        let symbol = symbol_at(at(0.0, 0.0));
        document.items.push(Item::Symbol(symbol.clone()));
        let symbol = symbol_at(at(5.08, 5.08));
        document.items.push(Item::Symbol(symbol));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].items.len(), 2);
    }

    #[test]
    fn wires_that_cross_without_a_junction_stay_separate() {
        let mut document = Schematic::new("test");
        document
            .items
            .push(wire(vec![at(0.0, 0.0), at(10.16, 0.0)]));
        document
            .items
            .push(wire(vec![at(5.08, -5.08), at(5.08, 5.08)]));
        let list = resolve(&document, &[]);
        assert_eq!(list.nets.len(), 2);
    }

    #[test]
    fn a_pin_no_wire_reaches_is_unconnected() {
        let mut document = Schematic::new("test");
        let symbol = symbol_at(at(20.0, 20.0));
        document.items.push(Item::Symbol(symbol));
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.unconnected.len(), 2);
        assert_eq!(list.unconnected[0].number, "1");
        assert_eq!(list.unconnected[1].number, "2");
    }

    #[test]
    fn a_symbol_the_library_lacks_contributes_no_pins() {
        let mut document = Schematic::new("test");
        let symbol = SymbolInstance::new(
            "Device:Unknown",
            Placement {
                position: at(0.0, 0.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        document.items.push(Item::Symbol(symbol));
        let list = resolve(&document, &[]);
        assert!(list.nets.is_empty());
        assert!(list.unconnected.is_empty());
    }

    #[test]
    fn a_rotated_symbol_keeps_its_pins_on_the_wire() {
        let mut document = Schematic::new("test");
        let symbol = SymbolInstance::new(
            "Device:R",
            Placement {
                position: at(0.0, 0.0),
                rotation: Degrees(90.0),
                mirror: None,
            },
        );
        document.items.push(Item::Symbol(symbol));
        // The pin on the right turns to the top, as in KiCad.
        document.items.push(wire(vec![at(0.0, 0.0), at(0.0, -5.08)]));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].pins.len(), 2);
    }

    fn label(kind: LabelKind, text: &str, at: Point) -> Item {
        Item::Label(Label::new(kind, text, at, Degrees(0.0)))
    }

    #[test]
    fn a_local_label_names_its_net() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document
            .items
            .push(label(LabelKind::Local, "VOUT", at(2.54, 0.0)));
        let list = resolve(&document, &[]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].name, "/VOUT");
    }

    #[test]
    fn a_power_label_names_its_net() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document
            .items
            .push(label(LabelKind::Power, "+3V3", at(2.54, 0.0)));
        let list = resolve(&document, &[]);
        assert_eq!(list.nets[0].name, "+3V3");
    }

    #[test]
    fn a_global_label_beats_a_local_label_on_the_same_net() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document
            .items
            .push(label(LabelKind::Local, "VOUT", at(0.0, 0.0)));
        document
            .items
            .push(label(LabelKind::Global, "DATA", at(5.08, 0.0)));
        let list = resolve(&document, &[]);
        assert_eq!(list.nets[0].name, "DATA");
    }

    #[test]
    fn an_unnamed_net_gets_an_auto_generated_name() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        let list = resolve(&document, &[]);
        assert!(!list.nets[0].name.is_empty());
        assert_ne!(list.nets[0].name, "VOUT");
    }

    #[test]
    fn a_label_on_a_point_with_no_wire_is_ignored() {
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document
            .items
            .push(label(LabelKind::Local, "GHOST", at(50.0, 50.0)));
        let list = resolve(&document, &[]);
        assert_ne!(list.nets[0].name, "GHOST");
    }

    #[test]
    fn a_label_on_a_pin_makes_it_a_net() {
        let mut document = Schematic::new("test");
        let placement =
            Placement { position: at(0.0, 0.0), rotation: Degrees(0.0), mirror: None };
        document.items.push(Item::Symbol(SymbolInstance::new("Device:R", placement)));
        document.items.push(label(LabelKind::Global, "OUT", at(0.0, 0.0)));
        let list = resolve(&document, &[resistor()]);
        assert_eq!(list.nets.len(), 1);
        assert_eq!((list.nets[0].name.as_str(), list.nets[0].pins.len()), ("OUT", 1));
        assert_eq!(list.unconnected.len(), 1);
    }

    #[test]
    fn labels_of_one_name_join_what_they_are_on() {
        for (kind, other) in [
            (LabelKind::Local, LabelKind::Local),
            (LabelKind::Global, LabelKind::Global),
            (LabelKind::Global, LabelKind::Power),
        ] {
            let mut document = Schematic::new("test");
            document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
            document.items.push(wire(vec![at(0.0, 50.0), at(5.08, 50.0)]));
            document.items.push(label(kind, "BUS", at(5.08, 0.0)));
            assert_eq!(resolve(&document, &[]).nets.len(), 2, "{kind:?}");
            document.items.push(label(other, "BUS", at(5.08, 50.0)));
            assert_eq!(resolve(&document, &[]).nets.len(), 1, "{kind:?} and {other:?}");
        }
        // A local name is not a global one.
        let mut document = Schematic::new("test");
        document.items.push(wire(vec![at(0.0, 0.0), at(5.08, 0.0)]));
        document.items.push(wire(vec![at(0.0, 50.0), at(5.08, 50.0)]));
        document.items.push(label(LabelKind::Local, "BUS", at(5.08, 0.0)));
        document.items.push(label(LabelKind::Global, "BUS", at(5.08, 50.0)));
        assert_eq!(resolve(&document, &[]).nets.len(), 2);
    }

    #[test]
    fn two_pins_of_different_symbols_joined_by_a_wire_share_one_net() {
        let mut document = Schematic::new("test");
        // Resistor R1 at (0, 0): pins at (0, 0) and (5.08, 0).
        document.items.push(Item::Symbol(SymbolInstance::new(
            "Device:R",
            Placement {
                position: at(0.0, 0.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        )));
        // Resistor R2 at (10.16, 0): pins at (10.16, 0) and (15.24, 0).
        document.items.push(Item::Symbol(SymbolInstance::new(
            "Device:R",
            Placement {
                position: at(10.16, 0.0),
                rotation: Degrees(0.0),
                mirror: None,
            },
        )));
        // Wire joining R1 pin 2 to R2 pin 1.
        document
            .items
            .push(wire(vec![at(5.08, 0.0), at(10.16, 0.0)]));
        let list = resolve(&document, &[resistor()]);
        // One net: the wire joining R1 pin 2 to R2 pin 1. The other pins
        // have no wire and are unconnected.
        assert_eq!(list.nets.len(), 1);
        assert_eq!(list.nets[0].pins.len(), 2);
        assert_eq!(list.unconnected.len(), 2);
    }
}
