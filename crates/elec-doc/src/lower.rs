//! Lowering: a parsed `.ecl` [`ast::Document`] into a typed [`Schematic`].
//!
//! [`crate::elaborate`] says what the parts and the nets are. The DSL
//! never states coordinates, so here the parts are put anywhere apart from
//! each other, with a wire through the pins of every net;
//! [`crate::arrange`] then lays the sheet out and runs the wires, so that
//! elec-netlist resolves the same nets from geometry plus labels.
//!
//! What the lowering guarantees:
//! - every part carries `Reference` and its other properties as fields,
//!   and is called after its place in the code: `U1_R1` in instance `U1`,
//! - supplies and ground become power symbols with Power labels, so the
//!   resolver names those nets `VCC` / `GND`,
//! - every net the code names has a label with that name.

use std::collections::BTreeMap;

use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
use elec_core::schematic::{
    Item, Label, LabelKind, Property, Schematic, SourceSpan, SymbolInstance, Wire,
};
use elec_kicad::sch::LibSymbol;
use elec_lang::ast;
use elec_lang::diagnostic::Diagnostic;
use elec_lang::span::Span;
use elec_pcb::{self as pcb, Board as PcbBoard, Footprint, Layer as PcbLayer, Net as PcbNet, Pad, PadShape};
use uuid::Uuid;

use crate::arrange::arrange;
use crate::elaborate::{Elaborator, End, Named, did_you_mean};
use crate::symbol;

/// Vertical distance between two consecutive parts, in millimetres.
const ROW: f64 = 12.7;
/// Horizontal distance between two consecutive parts, in millimetres.
const STEP: f64 = 25.4;

/// Why a document could not be lowered into a schematic: what is wrong and
/// where.
#[derive(Debug, Clone, PartialEq)]
pub struct LowerError {
    pub span: Span,
    pub message: String,
}

impl std::fmt::Display for LowerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LowerError {}

/// A lowered document.
#[derive(Debug, Clone, PartialEq)]
pub struct Lowered {
    /// The typed schematic: symbols, wires, labels.
    pub schematic: Schematic,
    /// The project name from `project "..."`, when present.
    pub project: Option<String>,
    /// The typed board: net table, footprints from `place`, tracks from
    /// `route`. `None` when the document holds no `board` block.
    pub board: Option<PcbBoard>,
    /// The document's `test` blocks, in source order.
    pub tests: Vec<ast::TestBlock>,
    /// The symbols of the parts, those the design defines included. What
    /// reads the schematic's nets or draws it needs them.
    pub library: Vec<LibSymbol>,
    /// What the tests are about, as the code calls it, to what the
    /// schematic does: a part's reference or a net's name.
    pub names: BTreeMap<String, String>,
    /// What is allowed, but hardly meant.
    pub warnings: Vec<Diagnostic>,
}

/// Lower `document` into a schematic.
pub fn lower(document: &ast::Document) -> Result<Lowered, LowerError> {
    let mut circuit = Elaborator::new(document)?;
    let mut schematic = draw(&circuit);
    arrange(&mut schematic, &circuit.library);
    compare(&circuit, &schematic)?;

    let mut lowered = Lowered {
        schematic: Schematic::new("elecagent"),
        library: circuit.library.clone(),
        project: None,
        board: None,
        tests: Vec::new(),
        names: BTreeMap::new(),
        warnings: std::mem::take(&mut circuit.warnings),
    };
    let mut board_items = Vec::new();
    for item in &document.items {
        match item {
            ast::Item::Project(block) => lowered.project = Some(block.name.clone()),
            ast::Item::Board(block) => board_items.extend(block.items.iter().cloned()),
            ast::Item::Test(test) => lowered.tests.push(test.clone()),
            _ => {}
        }
    }
    let mut names = Names { netlist: None, schematic: &schematic, circuit };
    for check in lowered.tests.iter().flat_map(|test| &test.checks) {
        let name = match check.kind {
            ast::TestKind::Node => names.net(&check.target),
            _ => names.part(&check.target),
        };
        match name {
            Some(name) => {
                lowered.names.insert(check.target.clone(), name);
            }
            None => lowered.warnings.push(names.unknown(&check.target, check.span)),
        }
    }
    if !board_items.is_empty() {
        let items = names.board(board_items, &mut lowered.warnings);
        let Lowered { library, warnings, .. } = &mut lowered;
        lowered.board = Some(board_from(&items, &schematic, library, 0.2, warnings));
    }
    lowered.schematic = schematic;
    Ok(lowered)
}

/// The parts and the nets, before the sheet is laid out.
fn draw(circuit: &Elaborator) -> Schematic {
    let mut schematic = Schematic::new("elecagent");
    let place = |index: usize| Placement {
        position: Point {
            x: Millimetres(12.7 + STEP * (index % 4) as f64),
            y: Millimetres(12.7 + ROW * index as f64),
        },
        rotation: Degrees(0.0),
        mirror: None,
    };
    let source =
        |span: Span| SourceSpan { file: span.file, start: span.start, end: span.end };
    let mut parts = Vec::new();
    for (index, part) in circuit.parts.iter().enumerate() {
        let mut symbol = SymbolInstance::new(&part.symbol, place(index));
        symbol.source = Some(source(part.span));
        symbol.properties.push(prop("Reference", &part.reference));
        if let Some(value) = &part.value {
            symbol.properties.push(prop("Value", value));
        }
        for (name, value) in &part.props {
            // The footprint is not shown on the sheet, as in KiCad.
            let hidden = name == "pkg";
            let name = if hidden { "Footprint" } else { name };
            symbol.properties.push(Property { hidden, ..prop(name, value) });
        }
        parts.push(symbol);
    }
    let mut rails = Vec::new();
    for (index, rail) in circuit.rails.iter().enumerate() {
        let id = if rail.ground { "power:GND" } else { "power:PWR_FLAG" };
        let mut symbol =
            SymbolInstance::new(&format!("elec-seed:{id}"), place(parts.len() + index));
        symbol.source = rail.span.map(source);
        // Told by the label at its position, not by fields.
        let hidden = |name, value: &str| Property { hidden: true, ..prop(name, value) };
        symbol.properties.push(hidden("Value", &rail.net));
        if let Some(volts) = rail.volts {
            symbol.properties.push(hidden("Voltage", &volts.to_string()));
        }
        rails.push(symbol);
    }

    let mut wires = Vec::new();
    for net in circuit.nets() {
        let ends: Vec<Point> = net
            .ends
            .iter()
            .filter_map(|end| match end {
                End::Pin(part, number) => elec_netlist::pin_at(&parts[*part], &circuit.library, number),
                End::Rail(rail) => Some(rails[*rail].at.position),
            })
            .collect();
        // The names of a supplied net are second to its supply's.
        let rail = net.ends.iter().find_map(|end| match end {
            End::Rail(rail) => Some(&circuit.rails[*rail].net),
            End::Pin(..) => None,
        });
        let kind = if rail.is_some() { LabelKind::Local } else { LabelKind::Global };
        // Next to a pin, for a supply has its own label.
        let at = ends.get(usize::from(rail.is_some())).copied();
        for name in net.names.iter().filter(|name| rail != Some(*name)) {
            let Some(at) = at else { continue };
            wires.push(Item::Label(Label::new(kind, name, at, Degrees(0.0))));
        }
        if ends.len() >= 2 {
            wires.push(Item::Wire(Wire::new(ends)));
        }
    }
    schematic.items.extend(parts.into_iter().map(Item::Symbol));
    for (symbol, rail) in rails.into_iter().zip(&circuit.rails) {
        let at = symbol.at.position;
        schematic.items.push(Item::Symbol(symbol));
        let label = Label::new(LabelKind::Power, &rail.net, at, Degrees(0.0));
        schematic.items.push(Item::Label(label));
    }
    schematic.items.extend(wires);
    schematic
}

/// Checks that the sheet, as every tool will read it, joins the pins that
/// the code joins and no others.
fn compare(circuit: &Elaborator, schematic: &Schematic) -> Result<(), LowerError> {
    // The parts come first on the sheet, in their order.
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol.uuid),
        _ => None,
    });
    let part_of: BTreeMap<Uuid, usize> =
        symbols.take(circuit.parts.len()).enumerate().map(|(part, uuid)| (uuid, part)).collect();
    let netlist = elec_netlist::resolve(schematic, &circuit.library);
    let mut drawn: BTreeMap<(usize, &str), usize> = BTreeMap::new();
    for (net, pins) in netlist.nets.iter().map(|net| &net.pins).enumerate() {
        for pin in pins {
            if let Some(part) = part_of.get(&pin.symbol) {
                drawn.insert((*part, &pin.number), net);
            }
        }
    }

    let name = |(part, pin): (usize, &str)| format!("`{}.{pin}`", circuit.parts[part].reference);
    let fail = |a: (usize, &str), b: (usize, &str), what: &str| {
        let message = format!("the drawing {what} {} and {}, unlike the code", name(a), name(b));
        Err(LowerError { span: circuit.parts[b.0].span, message })
    };
    // Each net of the sheet, with the net of the code it is and a pin of it.
    let mut taken: BTreeMap<usize, (usize, (usize, &str))> = BTreeMap::new();
    let nets = circuit.nets();
    for (index, net) in nets.iter().enumerate() {
        let mut first = None;
        for end in &net.ends {
            let End::Pin(part, number) = end else { continue };
            let pin = (*part, number.as_str());
            let on = drawn.get(&pin).copied();
            match first {
                Some((other, there)) if on.is_none() || on != there => {
                    return fail(other, pin, "does not join");
                }
                _ => first = Some((pin, on)),
            }
            let Some(on) = on else { continue };
            let (owner, other) = *taken.entry(on).or_insert((index, pin));
            if owner != index {
                // A part that both nets come to is the likely cause.
                let pins = |net: usize| {
                    nets[net].ends.iter().filter_map(|end| match end {
                        End::Pin(part, number) => Some((*part, number.as_str())),
                        End::Rail(_) => None,
                    })
                };
                let shared = pins(owner)
                    .find_map(|a| pins(index).find(|b| a.0 == b.0).map(|b| (a, b)));
                let (a, b) = shared.unwrap_or((other, pin));
                return fail(a, b, "joins");
            }
        }
    }
    Ok(())
}

fn prop(name: &str, value: &str) -> Property {
    Property { name: name.to_string(), value: value.to_string(), hidden: false }
}

/// From the names of the code to those of the schematic.
struct Names<'a, 'c> {
    circuit: Elaborator<'c>,
    schematic: &'a Schematic,
    /// The schematic's nets, once they are asked for.
    netlist: Option<elec_netlist::Netlist>,
}

impl Names<'_, '_> {
    /// The reference of the part at `path`.
    fn part(&mut self, path: &str) -> Option<String> {
        match self.circuit.known_as(path)? {
            Named::Part(part) => Some(self.circuit.parts[part].reference.clone()),
            _ => None,
        }
    }

    fn netlist(&mut self) -> &elec_netlist::Netlist {
        let schematic = self.schematic;
        let library = &self.circuit.library;
        self.netlist.get_or_insert_with(|| elec_netlist::resolve(schematic, library))
    }

    /// The name of the net at `path`.
    fn net(&mut self, path: &str) -> Option<String> {
        let Named::Node(node) = self.circuit.known_as(path)? else { return None };
        let (part, number) = match self.circuit.end_on(node)? {
            End::Rail(rail) => return Some(self.circuit.rails[*rail].net.clone()),
            End::Pin(part, number) => (*part, number.clone()),
        };
        // The parts are the sheet's first symbols, in the same order.
        let symbol = self.schematic.items.iter().filter_map(|item| match item {
            Item::Symbol(symbol) => Some(symbol.uuid),
            _ => None,
        });
        let symbol = symbol.into_iter().nth(part)?;
        let on = |net: &&elec_netlist::Net| {
            net.pins.iter().any(|pin| pin.symbol == symbol && pin.number == number)
        };
        self.netlist().nets.iter().find(on).map(|net| net.name.clone())
    }

    fn unknown(&self, name: &str, span: Span) -> Diagnostic {
        let hint = did_you_mean(name, self.circuit.sheet_names());
        Diagnostic::warning(span, format!("there is no `{name}`{hint}"))
    }

    /// A board's items in the names of the schematic, without those about
    /// something that is not on it.
    fn board(
        &mut self,
        items: Vec<ast::BoardItem>,
        warnings: &mut Vec<Diagnostic>,
    ) -> Vec<ast::BoardItem> {
        let mut known = Vec::new();
        for item in items {
            match item {
                ast::BoardItem::Place(mut place) => {
                    let Some(reference) = self.part(&place.part.name) else {
                        warnings.push(self.unknown(&place.part.name, place.part.span));
                        continue;
                    };
                    place.part.name = reference;
                    if let Some(layer) = &place.layer
                        && side(layer).is_none()
                    {
                        let message = format!("there is no layer `{layer}`: write `top` or `bottom`");
                        warnings.push(Diagnostic::warning(place.span, message));
                    }
                    known.push(ast::BoardItem::Place(place));
                }
                ast::BoardItem::Route(mut route) => {
                    let mut entries = Vec::new();
                    for entry in route.entries {
                        let nets: Vec<String> = match self.net(&entry.net.name) {
                            Some(net) => vec![net],
                            None if entry.net.name == "all" => {
                                let nets = &self.netlist().nets;
                                nets.iter().map(|net| net.name.clone()).collect()
                            }
                            None => {
                                warnings.push(self.unknown(&entry.net.name, entry.span));
                                continue;
                            }
                        };
                        entries.extend(nets.into_iter().map(|name| ast::RouteEntry {
                            net: ast::Ident { name, span: entry.net.span },
                            ..entry.clone()
                        }));
                    }
                    route.entries = entries;
                    known.push(ast::BoardItem::Route(route));
                }
                other => known.push(other),
            }
        }
        known
    }
}

/// The copper a part is on, by its name or as the side of the board.
fn side(layer: &str) -> Option<PcbLayer> {
    match layer {
        "top" | "front" => Some(PcbLayer::Fcu),
        "bottom" | "back" => Some(PcbLayer::Bcu),
        other => PcbLayer::from_name(other),
    }
}

/// Lower the items of a `board` block into a typed [`PcbBoard`]: a net
/// table resolved from the schematic, one footprint per `place` entry that
/// matches a placed part, and a track stub per `route` entry so the net is
/// visible on the board even before real routing lands.
///
/// Coordinates are millimetres on the board plane; `place` positions are
/// absolute board coordinates, rotation is the part's rotation in degrees.
fn board_from(
    items: &[ast::BoardItem],
    schematic: &Schematic,
    library: &[LibSymbol],
    min_track_width: f64,
    warnings: &mut Vec<Diagnostic>,
) -> PcbBoard {
    // Resolve the schematic's nets, so pads can point at net indices.
    let netlist = elec_netlist::resolve(schematic, library);
    // Net table: index 0 is unconnected; then one per resolved net.
    let mut nets = vec![PcbNet {
        index: 0,
        name: String::new(),
    }];
    for net in &netlist.nets {
        if !net.name.is_empty() && !nets.iter().any(|n| n.name == net.name) {
            nets.push(PcbNet {
                index: nets.len(),
                name: net.name.clone(),
            });
        }
    }
    // The DSL has no way to state the board thickness: a standard board.
    let thickness = 1.6;

    // (reference, lib_id) of every placed part, in document order.
    let symbols: Vec<&SymbolInstance> = schematic
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Symbol(s) => Some(s),
            _ => None,
        })
        .collect();

    let mut footprints: Vec<Footprint> = Vec::new();
    let mut segments: Vec<pcb::Segment> = Vec::new();
    let vias: Vec<pcb::Via> = Vec::new();
    let zones: Vec<pcb::Zone> = Vec::new();

    for item in items {
        match item {
            ast::BoardItem::Place(place) => {
                let reference = place.part.name.as_str();
                let Some(symbol) = symbols
                    .iter()
                    .find(|s| symbol_reference(s).as_deref() == Some(reference))
                    .copied()
                else {
                    continue;
                };
                let layer = place
                    .layer
                    .as_deref()
                    .and_then(side)
                    .unwrap_or(PcbLayer::Fcu);
                let rotation = place.rot.as_ref().map(|v| v.scaled()).unwrap_or(0.0);
                let at = [place.x.length_mm(), place.y.length_mm()];
                let footprint_uuid = format!("fp-{}", Uuid::new_v4());
                let lib = library.iter().find(|lib| lib.lib_id == symbol.lib_id);
                let named = symbol.properties.iter().find(|p| p.name == "Footprint");
                let named = named.map(|p| p.value.as_str()).filter(|name| name.contains(':'));
                let found = named.map(pcb::library::pads);
                if let Some(Err(why)) = &found {
                    let message = format!("{why}: `{reference}` gets simple pads");
                    warnings.push(Diagnostic::warning(place.span, message));
                }
                let numbers: Vec<&str> =
                    lib.iter().flat_map(|lib| &lib.pins).map(|pin| pin.number.as_str()).collect();
                let found = found.and_then(Result::ok);
                let library_id = match &found {
                    Some(_) => named.unwrap_or_default().to_string(),
                    None => symbol.lib_id.clone(),
                };
                if let Some(pads) = &found
                    && let Some(pin) = numbers.iter().find(|n| pads.iter().all(|p| p.number != **n))
                {
                    let message = format!("`{library_id}` has no pad for pin {pin} of `{reference}`");
                    warnings.push(Diagnostic::warning(place.span, message));
                }
                let mut pads: Vec<Pad> = match found {
                    Some(pads) => pads,
                    None => lib.map(simple_pads).unwrap_or_default(),
                };
                for pad in &mut pads {
                    // The bottom is seen through the board.
                    if layer == PcbLayer::Bcu {
                        pad.at[0] = -pad.at[0];
                        pad.rotation = -pad.rotation;
                    }
                    if pad.drill.is_none() {
                        pad.layers = vec![layer];
                    }
                    pad.rotation += rotation;
                    pad.net = pad_net(&netlist, &nets, symbol.uuid, &pad.number);
                    pad.footprint = footprint_uuid.clone();
                }
                footprints.push(Footprint {
                    library_id,
                    reference: reference.to_string(),
                    uuid: footprint_uuid,
                    at,
                    rotation,
                    layer,
                    pads,
                });
            }
            ast::BoardItem::Route(route) => {
                // A route entry names a net and its track width. What finds
                // no way clear of the other nets is left to the ratsnest.
                for entry in &route.entries {
                    let width = entry
                        .width
                        .as_ref()
                        .map(|v| v.length_mm())
                        .unwrap_or(min_track_width);
                    let net_index = nets
                        .iter()
                        .find(|n| n.name == entry.net.name)
                        .map(|n| n.index);
                    let Some(net_index) = net_index else {
                        continue;
                    };
                    let tracks = pcb::route(&footprints, &segments, net_index, width);
                    segments.extend(tracks);
                }
            }
            // The stackup states copper thicknesses only, so it says
            // nothing about the board's; the rules block's track_width
            // already defaults the route stubs.
            ast::BoardItem::Stackup(_) => {}
            ast::BoardItem::Rules(_) => {}
        }
    }

    PcbBoard {
        nets,
        footprints,
        segments,
        vias,
        zones,
        thickness,
    }
}

/// The `Reference` property of a symbol, if it carries one.
fn symbol_reference(symbol: &SymbolInstance) -> Option<String> {
    symbol
        .properties
        .iter()
        .find(|p| p.name == "Reference")
        .map(|p| p.value.clone())
}

/// Pads for a symbol whose part names no footprint there is, on the top and
/// on no net: one per pin.
fn simple_pads(lib: &LibSymbol) -> Vec<Pad> {
    let places = symbol::pads(lib);
    let place = |(index, pin): (usize, &elec_kicad::sch::LibPin)| Pad {
        number: pin.number.clone(),
        smd: true,
        shape: PadShape::Roundrect,
        at: match &places {
            Some(places) => places[index],
            None => pin_offset(&lib.lib_id, &pin.number),
        },
        rotation: 0.0,
        size: [2.0, 1.25],
        layers: vec![PcbLayer::Fcu],
        drill: None,
        net: 0,
        footprint: String::new(),
    };
    lib.pins.iter().enumerate().map(place).collect()
}

/// The board-plane offset of pin `number` of symbol `lib_id`. The seeded
/// library's vertical parts place pin 1 up and pin 2 down (5.08mm); the
/// LED's pins are horizontal.
fn pin_offset(lib_id: &str, number: &str) -> [f64; 2] {
    match (lib_id, number) {
        ("elec-seed:LED", "1") => [-5.08, 0.0],
        ("elec-seed:LED", "2") => [5.08, 0.0],
        (_, "1") => [0.0, 5.08],
        (_, "2") => [0.0, -5.08],
        _ => [0.0, 0.0],
    }
}

/// The net index of symbol `uuid`'s pin `number` in the board's net table,
/// or 0 (unconnected) when no net holds it.
fn pad_net(netlist: &elec_netlist::Netlist, nets: &[PcbNet], uuid: Uuid, number: &str) -> usize {
    for net in &netlist.nets {
        if net.pins
            .iter()
            .any(|p| p.symbol == uuid && p.number == number)
            && let Some(board_net) = nets.iter().find(|n| n.name == net.name) {
                return board_net.index;
            }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the reason, a drawing with other nets than the code's must
    /// not pass for the circuit.
    #[test]
    fn a_drawing_that_differs_from_the_code_is_an_error() {
        let code = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- a\nVCC -- R2 -- b\n";
        let (document, problems, _) = elec_lang::parse(code);
        assert!(problems.is_empty());
        let circuit = Elaborator::new(&document).unwrap();
        let sheet = draw(&circuit);
        assert_eq!(compare(&circuit, &sheet), Ok(()));

        let pin = |part: usize| {
            let Item::Symbol(symbol) = &sheet.items[part] else { panic!() };
            elec_netlist::pin_at(symbol, &circuit.library, "2").unwrap()
        };
        let mut joined = sheet.clone();
        joined.items.push(Item::Wire(Wire::new(vec![pin(0), pin(1)])));
        let error = compare(&circuit, &joined).unwrap_err();
        assert!(error.message.contains("joins `R1"), "{error}");

        let mut cut = sheet.clone();
        cut.items.retain(|item| !matches!(item, Item::Wire(_)));
        let error = compare(&circuit, &cut).unwrap_err();
        assert!(error.message.contains("does not join"), "{error}");
    }
}
