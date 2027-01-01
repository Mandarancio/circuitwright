//! Lowering: a parsed `.ecl` [`ast::Document`] into a typed [`Schematic`].
//!
//! [`crate::elaborate`] says what the parts and the nets are. The DSL
//! never states coordinates, so here the parts are put anywhere apart from
//! each other, with a wire through the pins of every net;
//! [`crate::arrange`] then lays the sheet out and runs the wires, so that
//! cw-netlist resolves the same nets from geometry plus labels.
//!
//! What the lowering guarantees:
//! - every part carries `Reference` and its other properties as fields,
//!   and is called after its place in the code: `U1_R1` in instance `U1`,
//! - supplies and ground become power symbols with Power labels, so the
//!   resolver names those nets `VCC` / `GND`,
//! - every net the code names has a label with that name.

use crate::dru;
use std::collections::{BTreeMap, BTreeSet};

use cw_core::geometry::{Degrees, Millimetres, Placement, Point};
use cw_core::schematic::{
    Item, Property, Schematic, SourceSpan, SymbolInstance, is_ground,
};
use cw_kicad::sch::{LibSymbol, PinType};
use cw_lang::project::ProjectFiles;
use cw_lang::ast;
use cw_lang::diagnostic::Diagnostic;
use cw_lang::span::Span;
use cw_pcb::{self as pcb, Board as PcbBoard, Footprint, Layer as PcbLayer, Net as PcbNet, Pad, PadShape};
use uuid::Uuid;
use std::path::Path;

use crate::block::{self, Block};
use crate::arrange::{Drawing, Net, arrange};
use crate::meaning::Meanings;
use crate::impedance::{self, Ask, Impedance};
use crate::elaborate::{Elaborator, End, Named, Part, did_you_mean, pin_called};
use crate::layout::{self, Layout, Layouts};
use crate::section::Section;
use crate::track::{self, Hand, Pins};
use crate::{package, symbol};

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
    /// The nets of the board to route.
    pub routing: Routing,
    /// The document's `test` blocks, in source order.
    pub tests: Vec<ast::TestBlock>,
    /// The programs of the chips.
    pub firmware: Vec<Firmware>,
    /// The models of chips that answer on a bus.
    pub behaviours: Vec<Firmware>,
    /// The nets that ngspice works out while firmware runs.
    pub analog: Vec<String>,
    /// The FPGAs that the code has a design for.
    pub fpgas: Vec<crate::Fpga>,
    /// The symbols of the parts, those the design defines included. What
    /// reads the schematic's nets or draws it needs them.
    pub library: Vec<LibSymbol>,
    /// The SPICE models the parts use, for the simulation's netlist.
    pub models: String,
    /// What the tests are about, as the code calls it, to what the
    /// schematic does: a part's reference or a net's name.
    pub names: BTreeMap<String, String>,
    /// The nets of the schematic.
    pub netlist: cw_netlist::Netlist,
    /// What the names in the code became.
    pub meanings: Meanings,
    /// The parts of the circuit that can be drawn by themselves.
    pub sections: Vec<Section>,
    /// What the code calls each part, by its reference: `F1.R1` for `F1_R1`.
    pub paths: BTreeMap<String, String>,
    /// The circuits in use, to put on the board as a whole.
    pub blocks: Vec<Block>,
    /// Where the code has what is on the board by hand.
    pub hand: Hand,
    /// What is allowed, but hardly meant.
    pub warnings: Vec<Diagnostic>,
}

/// The program that a chip runs, or the model that it answers by.
#[derive(Debug, Clone, PartialEq)]
pub struct Firmware {
    /// The chip, as the schematic calls it.
    pub reference: String,
    pub file: std::path::PathBuf,
    /// Of the chip, in hertz, where the code says it.
    pub clock: Option<f64>,
    /// The path in the code.
    pub span: Span,
}

/// What the code says about routing its board.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Routing {
    pub plan: pcb::Plan,
    /// The same with the nets in it that the router is to leave alone.
    pub asked: pcb::Plan,
    /// Where each of the plan's orders, pairs and matches is in the code.
    orders: Vec<Span>,
    pairs: Vec<Span>,
    matches: Vec<Span>,
    /// The impedances asked for, with the widths that give them.
    pub impedances: Vec<Impedance>,
    /// The classes of nets that the code names, and the distances that it
    /// gives nets.
    pub classes: Vec<(usize, String)>,
    pub spacing: Vec<(usize, f64)>,
    /// How wide a track is of which nothing is said.
    pub width: f64,
    /// Where the code says how many layers there are.
    layers: Option<Span>,
}

impl Routing {
    /// Notes the class that a net is in and the distance it keeps.
    fn keep(&mut self, net: usize, class: &Option<ast::Ident>, clearance: Option<f64>) {
        if let Some(class) = class.as_ref().filter(|_| self.classes.iter().all(|other| other.0 != net)) {
            self.classes.push((net, class.name.clone()));
        }
        if let Some(clearance) = clearance.filter(|_| self.spacing.iter().all(|other| other.0 != net)) {
            self.spacing.push((net, clearance));
        }
    }

    /// Takes nets out of the plan, for the router to leave them alone.
    fn leave_alone(&mut self, off: &[usize]) {
        let on = |net: &usize| !off.contains(net);
        let keep: Vec<bool> = self.plan.orders.iter().map(|order| on(&order.net)).collect();
        let mut kept = keep.iter();
        self.orders.retain(|_| kept.next() == Some(&true));
        self.plan.orders.retain(|order| on(&order.net));
        let keep: Vec<bool> = self.plan.pairs.iter().map(|pair| pair.nets.iter().all(on)).collect();
        let mut kept = keep.iter();
        self.pairs.retain(|_| kept.next() == Some(&true));
        self.plan.pairs.retain(|pair| pair.nets.iter().all(on));
        self.plan.near.retain(|near| on(&near.net));
        self.plan.matches.iter_mut().for_each(|group| group.nets.retain(on));
    }

    /// What to tell about a board that was routed.
    pub fn warnings(&self, board: &PcbBoard, routed: &pcb::Routed) -> Vec<Diagnostic> {
        // A net without a name of its own has a made-up one.
        let name = |net: usize| {
            let name = board.net_name(net);
            match Uuid::try_parse(name).is_ok() {
                true => {
                    let pads = board.pads().find(|(_, pad)| pad.net == net);
                    pads.map(|(f, pad)| format!("{}.{}", f.reference, pad.number)).unwrap_or_default()
                }
                false => name.to_string(),
            }
        };
        let plan = &self.plan;
        let unrouted = routed.unrouted.iter().filter_map(|(net, count)| {
            let order = plan.orders.iter().position(|order| order.net == *net);
            let pair = plan.pairs.iter().position(|pair| pair.nets.contains(net));
            let span = order.map(|i| self.orders[i]).or(pair.map(|i| self.pairs[i]))?;
            let what = match count {
                1 => "a connection".to_string(),
                count => format!("{count} connections"),
            };
            let name = name(*net);
            let message = format!("there is no way for {what} of `{name}`: give the parts more room");
            Some(Diagnostic::warning(span, message))
        });
        let uncoupled = routed.uncoupled.iter().map(|pair| {
            let [a, b] = plan.pairs[*pair].nets.map(name);
            let message = format!(
                "`{a}` and `{b}` are not side by side all the way: put their pads next to each \
                 other, and give them more room"
            );
            Diagnostic::warning(self.pairs[*pair], message)
        });
        let unmatched = routed.unmatched.iter().filter_map(|(net, short)| {
            let group = plan.matches.iter().position(|group| group.nets.contains(net))?;
            let name = name(*net);
            let message = format!(
                "`{name}` is {short:.2} mm shorter than what it is to match: there is no room to \
                 make it longer"
            );
            Some(Diagnostic::warning(self.matches[group], message))
        });
        let mut warnings: Vec<Diagnostic> = unrouted.chain(uncoupled).chain(unmatched).collect();
        // Where all found a way, there may be layers that nothing is on.
        let tracks = board.segments.iter().chain(&routed.segments).map(|track| track.layer);
        let inner = tracks.chain(board.zones.iter().map(|zone| zone.layer)).filter_map(|layer| match layer {
            PcbLayer::Inner(number) => Some(usize::from(number)),
            _ => None,
        });
        let needed = inner.max().map_or(2, |inner| (inner + 2).next_multiple_of(2));
        if let Some(span) = self.layers
            && routed.unrouted.is_empty()
            && needed < board.copper().len()
        {
            let empty: Vec<String> = board.copper()[needed - 1..board.copper().len() - 1]
                .iter()
                .map(|layer| format!("`{}`", layer_name(*layer)))
                .collect();
            let message =
                format!("nothing is on {}: `layers {needed}` is enough", empty.join(" and "));
            warnings.push(Diagnostic::warning(span, message));
        }
        warnings
    }
}

impl Lowered {
    /// Routes the board, as its `route` entries say.
    pub fn route(&mut self) {
        let Some(board) = &mut self.board else { return };
        let never = std::sync::atomic::AtomicBool::new(false);
        let Some(routed) = pcb::route(board, &self.routing.plan, &never) else { return };
        self.warnings.extend(self.routing.warnings(board, &routed));
        routed.apply(board);
    }
}

/// Lowers a project without routing its board, if it has no errors, and
/// says all that is wrong with it or looks it.
pub fn lower_project(files: &ProjectFiles) -> (Option<Lowered>, Vec<Diagnostic>) {
    let mut problems = files.diagnostics.clone();
    if !problems.is_empty() {
        return (None, problems);
    }
    match lower_unrouted(&files.document) {
        Ok(lowered) => {
            problems.extend(lowered.warnings.iter().cloned());
            let texts: Vec<&str> = files.texts.iter().map(String::as_str).collect();
            let folder = files.files.first().and_then(|entry| entry.parent());
            let rules = crate::Rules::of(folder.unwrap_or(Path::new(".")));
            problems.extend(crate::lint(&lowered, &texts, &rules));
            (Some(lowered), problems)
        }
        Err(error) => (None, vec![Diagnostic::error(error.span, error.message)]),
    }
}

/// Lower `document` into a schematic and, where it has one, a routed board.
pub fn lower(document: &ast::Document) -> Result<Lowered, LowerError> {
    let mut lowered = lower_unrouted(document)?;
    lowered.route();
    Ok(lowered)
}

/// Like [`lower`], but leaves the board without its tracks: these take the
/// longest, and [`Lowered::routing`] has what is needed for them.
pub fn lower_unrouted(document: &ast::Document) -> Result<Lowered, LowerError> {
    let mut circuit = Elaborator::new(document)?;
    let layouts = Layouts::new(document, &mut circuit);
    let whole = layouts.of(None);
    let (schematic, put) = arrange(draw(&circuit, &whole, |_| true), &circuit.library);
    if let (false, Some(span)) = (put, whole.span) {
        circuit.warnings.push(Diagnostic::warning(span, layout::ON_TOP.to_string()));
    }
    let netlist = compare(&circuit, &schematic)?;
    let meanings = {
        let part_of = part_of(&circuit, &schematic);
        let pins = netlist.nets.iter().flat_map(|net| net.pins.iter().map(move |pin| (pin, &net.name)));
        let nets = pins.filter_map(|(pin, net)| {
            Some(((*part_of.get(&pin.symbol)?, pin.number.as_str()), net.as_str()))
        });
        circuit.meanings(&nets.collect())
    };

    let mut lowered = Lowered {
        schematic: Schematic::new("circuitwright"),
        library: circuit.library.clone(),
        models: circuit.models.text(),
        project: None,
        board: None,
        routing: Routing::default(),
        tests: Vec::new(),
        firmware: Vec::new(),
        behaviours: Vec::new(),
        analog: Vec::new(),
        fpgas: Vec::new(),
        names: BTreeMap::new(),
        netlist: netlist.clone(),
        meanings,
        sections: circuit.sections(),
        paths: circuit.paths(),
        blocks: Vec::new(),
        hand: Hand::default(),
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
    let stated = !board_items.is_empty();
    let (board_items, blocks) = block::unfold(board_items, &mut circuit, &mut lowered.warnings);
    lowered.blocks = blocks;
    let mut names = Names { netlist, schematic: &schematic, circuit, pins: Pins::new() };
    for (target, span, is_net) in lowered.tests.iter().flat_map(ast::TestBlock::names) {
        let name = if is_net { names.net(target) } else { names.part(target) };
        match name {
            Some(name) => {
                lowered.names.insert(target.to_string(), name);
            }
            None => lowered.warnings.push(names.unknown(target, span)),
        }
    }
    let simulated = document.items.iter().flat_map(|item| match item {
        ast::Item::Simulate(sim) => vec![sim],
        ast::Item::Project(project) => project.body.iter().map(|ast::ProjectItem::Sim(sim)| sim).collect(),
        _ => Vec::new(),
    });
    for net in simulated.flat_map(|sim| &sim.analog) {
        match names.net(&net.name) {
            Some(name) if !lowered.analog.contains(&name) => lowered.analog.push(name),
            Some(_) => {}
            None => lowered.warnings.push(names.unknown(&net.name, net.span)),
        }
    }
    for item in &document.items {
        let (part, file, place) = match item {
            ast::Item::Firmware(ast::Firmware { part, file, place, .. }) => (part, file, place),
            ast::Item::Behaviour(ast::Behaviour { part, file, place, .. }) => (part, file, place),
            _ => continue,
        };
        let is_model = matches!(item, ast::Item::Behaviour(_));
        let Some(reference) = names.part(&part.name) else {
            lowered.warnings.push(names.unknown(&part.name, part.span));
            continue;
        };
        if lowered.firmware.iter().chain(&lowered.behaviours).any(|other| other.reference == reference) {
            let message = format!("`{}` has a program or a model already", part.name);
            lowered.warnings.push(Diagnostic::warning(part.span, message));
            continue;
        }
        let to = if is_model { &mut lowered.behaviours } else { &mut lowered.firmware };
        let clock = match item {
            ast::Item::Firmware(firmware) => firmware.clock.as_ref().map(|clock| clock.scaled()),
            _ => None,
        };
        to.push(Firmware { reference, file: file.clone(), clock, span: *place });
    }
    for item in &document.items {
        let ast::Item::Fpga(fpga) = item else { continue };
        let Some(reference) = names.part(&fpga.part.name) else {
            lowered.warnings.push(names.unknown(&fpga.part.name, fpga.part.span));
            continue;
        };
        if lowered.fpgas.iter().any(|other| other.reference == reference) {
            let message = format!("`{}` has a design already", fpga.part.name);
            lowered.warnings.push(Diagnostic::warning(fpga.part.span, message));
            continue;
        }
        let mut ports: Vec<crate::fpga::Port> = Vec::new();
        for port in &fpga.ports {
            let Some(net) = names.net(&port.net.name) else {
                lowered.warnings.push(names.unknown(&port.net.name, port.net.span));
                continue;
            };
            if ports.iter().any(|other| other.name == port.name.name) {
                let message = format!("there is a port `{}` already", port.name.name);
                lowered.warnings.push(Diagnostic::warning(port.span, message));
                continue;
            }
            ports.push(crate::fpga::Port {
                name: port.name.name.clone(),
                net,
                pull: port.pull,
                drive: port.drive.as_ref().map(|value| value.scaled()),
                clock: port.clock.as_ref().map(|value| value.scaled()),
                span: port.span,
            });
        }
        lowered.fpgas.push(crate::Fpga {
            reference,
            top: fpga.top.as_ref().map(|top| top.name.clone()),
            sources: fpga.sources.iter().map(|source| (source.file.clone(), source.span)).collect(),
            ports,
            span: fpga.part.span,
        });
    }
    if stated {
        let items = names.board(board_items, &mut lowered.warnings);
        let Lowered { library, warnings, .. } = &mut lowered;
        let start = document.items.iter().find_map(|item| match item {
            ast::Item::Board(block) => Some(Span { end: block.span.start + "board".len(), ..block.span }),
            _ => None,
        });
        let theirs = document.kicad_rules.as_deref().zip(start);
        let (board, routing, hand) = board_from(&items, &names.pins, &schematic, library, theirs, warnings);
        (lowered.board, lowered.routing) = (Some(board), routing);
        lowered.hand = hand;
    }
    lowered.schematic = schematic;
    Ok(lowered)
}

/// The parts that are `wanted` and their nets, before the sheet is laid out.
pub(crate) fn draw(circuit: &Elaborator, layout: &Layout, wanted: impl Fn(&Part) -> bool) -> Drawing {
    let mut schematic = Schematic::new("circuitwright");
    // So far apart that no pin is where another part is.
    let reach = circuit.library.iter().filter_map(cw_kicad::installed::extent);
    let reach = reach.flat_map(|(min, max)| [min[0], min[1], max[0], max[1]]);
    let reach = reach.fold(0.0, |most: f64, at| most.max(at.abs()));
    let apart = |least: f64| least.max(((2.0 * reach) / 25.4).ceil() * 25.4 + 25.4);
    let place = |index: usize| Placement {
        position: Point {
            x: Millimetres(12.7 + apart(STEP) * (index % 4) as f64),
            y: Millimetres(12.7 + apart(ROW) * index as f64),
        },
        rotation: Degrees(0.0),
        mirror: None,
    };
    let source =
        |span: Span| SourceSpan { file: span.file, start: span.start, end: span.end };
    let mut parts = Vec::new();
    for (index, part) in circuit.parts.iter().enumerate() {
        if !wanted(part) {
            parts.push(None);
            continue;
        }
        let mut at = place(index);
        // Upright, with the anode above, for chains run down the sheet.
        if circuit.library.iter().any(|lib| lib.lib_id == part.symbol && symbol::lies(lib)) {
            at.rotation = Degrees(90.0);
        }
        let mut symbol = SymbolInstance::new(&part.symbol, at);
        symbol.source = Some(source(part.span));
        symbol.dnp = !part.fitted;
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
        // The fields KiCad has for this; the pins are in the model's order.
        if let Some(model) = &part.model {
            let pins = model.pins.iter().map(|(pin, connection)| format!("{pin}={connection}"));
            let pins = pins.collect::<Vec<_>>().join(" ");
            let fields =
                [("Sim.Device", &model.device), ("Sim.Name", &model.name), ("Sim.Pins", &pins)];
            let hidden = |(name, value): (&str, &String)| Property { hidden: true, ..prop(name, value) };
            symbol.properties.extend(fields.map(hidden));
        }
        parts.push(Some(symbol));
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

    let whole = parts.iter().all(Option::is_some);
    // The symbols on the sheet, and which each part and each supply is.
    let mut spots = Vec::new();
    for symbol in parts.into_iter() {
        spots.push(symbol.is_some().then_some(schematic.items.len()));
        schematic.items.extend(symbol.map(Item::Symbol));
    }
    let on_sheet = |end: &End| matches!(end, End::Pin(part, _) if spots[*part].is_some());
    let mut stated = circuit.nets();
    stated.retain(|net| whole || net.ends.iter().any(on_sheet));
    let used: BTreeSet<usize> = stated
        .iter()
        .flat_map(|net| &net.ends)
        .filter_map(|end| match end {
            End::Rail(rail) => Some(*rail),
            End::Pin(..) => None,
        })
        .collect();
    let mut supplies = BTreeMap::new();
    for (index, symbol) in rails.into_iter().enumerate() {
        if whole || used.contains(&index) {
            supplies.insert(index, schematic.items.len());
            schematic.items.push(Item::Symbol(symbol));
        }
    }

    let puts = spots.iter().enumerate().filter_map(|(part, spot)| Some(((*spot)?, *layout.parts.get(&part)?)));
    let puts = puts.collect();
    let nets = stated.iter().map(|stated| {
        let way = layout.nets.iter().find(|(end, _)| stated.ends.contains(end)).map(|net| net.1);
        let mut net = Net { way: way.unwrap_or_default(), ..Net::default() };
        // The pin it is best called by, of the part with the most of them.
        let mut most = 0;
        // One that goes on elsewhere says where to.
        let mut away = None;
        let mut feeds = false;
        for end in &stated.ends {
            match end {
                End::Rail(rail) => net.supplies.extend(supplies.get(rail)),
                End::Pin(part, number) => {
                    let part_of = &circuit.parts[*part];
                    let name = format!("{}.{number}", part_of.reference);
                    let Some(symbol) = spots[*part] else {
                        away.get_or_insert(name);
                        continue;
                    };
                    net.pins.push((symbol, number.clone()));
                    let lib = circuit.library.iter().find(|lib| lib.lib_id == part_of.symbol);
                    let pins = lib.map_or(&[][..], |lib| lib.pins.as_slice());
                    feeds |= pins.iter().any(|pin| {
                        pin.number == *number
                            && matches!(pin.pin_type, PinType::PowerIn | PinType::PowerOut)
                    });
                    if pins.len() > most {
                        most = pins.len();
                        net.spare = called(pins, number)
                            .map_or(name, |pin| format!("{}.{pin}", part_of.reference));
                    }
                }
            }
        }
        // The names of a supplied net are second to its supply's.
        let supplied: Vec<&str> = stated
            .ends
            .iter()
            .filter_map(|end| match end {
                End::Rail(rail) => Some(circuit.rails[*rail].net.as_str()),
                End::Pin(..) => None,
            })
            .collect();
        let names = stated.names.iter().filter(|name| !supplied.contains(&name.as_str()));
        net.names = names.cloned().collect();
        if stated.names.is_empty() && supplied.is_empty() {
            net.names.extend(away);
        } else if let Some(name) = net.names.first() {
            // Of two or three pins, a wire tells more.
            net.feeds = is_ground(name) || (feeds && stated.ends.len() > 3);
        }
        net
    });
    let nets = nets.collect();
    Drawing { schematic, nets, puts }
}

/// The name of a pin, if it has one that no other has and that can be read.
fn called<'a>(pins: &'a [cw_kicad::sch::LibPin], number: &str) -> Option<&'a str> {
    let name = pins.iter().find(|pin| pin.number == number)?.name.as_str();
    let alone = pins.iter().filter(|pin| pin.name == name).count() == 1;
    let plain = name.chars().all(|c| c.is_alphanumeric() || "_+-".contains(c));
    (alone && plain && !name.is_empty() && name.len() <= 12).then_some(name)
}

/// The part that each symbol is: they come first on the sheet, in their
/// order.
fn part_of(circuit: &Elaborator, schematic: &Schematic) -> BTreeMap<Uuid, usize> {
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol.uuid),
        _ => None,
    });
    symbols.take(circuit.parts.len()).enumerate().map(|(part, uuid)| (uuid, part)).collect()
}

/// Checks that the sheet, as every tool will read it, joins the pins that
/// the code joins and no others.
fn compare(
    circuit: &Elaborator,
    schematic: &Schematic,
) -> Result<cw_netlist::Netlist, LowerError> {
    let part_of = part_of(circuit, schematic);
    let netlist = cw_netlist::resolve(schematic, &circuit.library);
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
    Ok(netlist)
}

fn prop(name: &str, value: &str) -> Property {
    Property { name: name.to_string(), value: value.to_string(), hidden: false }
}

/// From the names of the code to those of the schematic.
struct Names<'a, 'c> {
    circuit: Elaborator<'c>,
    schematic: &'a Schematic,
    /// The schematic's nets.
    netlist: cw_netlist::Netlist,
    /// The pins that tracks laid by hand go to.
    pins: Pins,
}

impl Names<'_, '_> {
    /// The reference of the part at `path`.
    fn part(&mut self, path: &str) -> Option<String> {
        match self.circuit.known_as(path)? {
            Named::Part(part) => Some(self.circuit.parts[part].reference.clone()),
            _ => None,
        }
    }

    /// The name of the net at `path`.
    fn net(&mut self, path: &str) -> Option<String> {
        let Named::Node(node) = self.circuit.known_as(path)? else { return None };
        let (part, number) = match self.circuit.end_on(node)? {
            End::Rail(rail) => return Some(self.circuit.rails[*rail].net.clone()),
            End::Pin(part, number) => (*part, number.clone()),
        };
        let symbol = self.symbol(part)?;
        let on = |net: &&cw_netlist::Net| {
            net.pins.iter().any(|pin| pin.symbol == symbol && pin.number == number)
        };
        self.netlist.nets.iter().find(on).map(|net| net.name.clone())
    }

    fn symbol(&self, part: usize) -> Option<Uuid> {
        // The parts are the sheet's first symbols, in the same order.
        let mut symbols = self.schematic.items.iter().filter_map(|item| match item {
            Item::Symbol(symbol) => Some(symbol.uuid),
            _ => None,
        });
        symbols.nth(part)
    }

    /// What `route` can name: a net, all nets of a part or of a circuit in
    /// use, those that supply something with `power`, and `all`.
    fn routed(&mut self, path: &str) -> Option<Vec<String>> {
        if let Some(net) = self.net(path) {
            return Some(vec![net]);
        }
        let parts = match (self.circuit.known_as(path), path) {
            (Some(Named::Part(part)), _) => vec![part],
            (Some(Named::Instance(scope)), _) => self.circuit.parts_in(scope),
            (_, "all") => return Some(self.netlist.nets.iter().map(|net| net.name.clone()).collect()),
            (_, "power") => return Some(self.supplies()),
            _ => return None,
        };
        let symbols: Vec<Uuid> = parts.into_iter().filter_map(|part| self.symbol(part)).collect();
        let on = |net: &&cw_netlist::Net| net.pins.iter().any(|pin| symbols.contains(&pin.symbol));
        Some(self.netlist.nets.iter().filter(on).map(|net| net.name.clone()).collect())
    }

    /// The nets that a supply, or a pin for the power of a chip, is on.
    fn supplies(&self) -> Vec<String> {
        let rails: Vec<&str> = self.circuit.rails.iter().map(|rail| rail.net.as_str()).collect();
        let mut powered = Vec::new();
        for (index, part) in self.circuit.parts.iter().enumerate() {
            let lib = self.circuit.library.iter().find(|lib| lib.lib_id == part.symbol);
            let pins = lib.iter().flat_map(|lib| &lib.pins);
            let power = pins.filter(|pin| matches!(pin.pin_type, PinType::PowerIn | PinType::PowerOut));
            let symbol = self.symbol(index);
            powered.extend(power.map(|pin| (symbol, pin.number.as_str())));
        }
        let supplies = |net: &&cw_netlist::Net| {
            rails.contains(&net.name.as_str())
                || net.pins.iter().any(|pin| powered.contains(&(Some(pin.symbol), pin.number.as_str())))
        };
        self.netlist.nets.iter().filter(supplies).map(|net| net.name.clone()).collect()
    }

    /// The part and the numbers of the pin at `path`.
    fn pin(&mut self, path: &str) -> Option<(String, Vec<String>)> {
        let (part, name) = path.rsplit_once('.')?;
        let Named::Part(part) = self.circuit.known_as(part)? else { return None };
        let pins = self.circuit.pins_of(part);
        let numbers = pin_called(&pins, name).into_iter().map(|pin| pins[pin].0.clone()).collect::<Vec<_>>();
        (!numbers.is_empty()).then(|| (self.circuit.parts[part].reference.clone(), numbers))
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
        let areas: Vec<ast::Ident> = items
            .iter()
            .filter_map(|item| match item {
                ast::BoardItem::Area(area) => Some(area.name.clone()),
                _ => None,
            })
            .collect();
        for (index, area) in areas.iter().enumerate() {
            if self.part(&area.name).is_some() || areas[..index].iter().any(|other| other.name == area.name) {
                let message = format!("`{}` is something else already: give the area a name of its own", area.name);
                warnings.push(Diagnostic::warning(area.span, message));
            }
        }
        for item in items {
            match item {
                ast::BoardItem::Place(mut place) => {
                    let Some(reference) = self.part(&place.part.name) else {
                        warnings.push(self.unknown(&place.part.name, place.part.span));
                        continue;
                    };
                    place.part.name = reference;
                    if let Some(layer) = &place.layer
                        && !matches!(side(layer), Some(PcbLayer::Fcu | PcbLayer::Bcu))
                    {
                        let message = format!("there is no layer `{layer}`: write `top` or `bottom`");
                        warnings.push(Diagnostic::warning(place.span, message));
                    }
                    known.push(ast::BoardItem::Place(place));
                }
                ast::BoardItem::Route(mut route) => {
                    let mut entries = Vec::new();
                    for entry in route.entries {
                        let Some(nets) = self.routed(&entry.net.name) else {
                            warnings.push(self.unknown(&entry.net.name, entry.span));
                            continue;
                        };
                        let mut near = Vec::new();
                        for part in &entry.near {
                            match self.part(&part.name) {
                                Some(name) => near.push(ast::Ident { name, span: part.span }),
                                None if areas.iter().any(|area| area.name == part.name) => near.push(part.clone()),
                                None => warnings.push(self.unknown(&part.name, part.span)),
                            }
                        }
                        if near.is_empty() && !entry.near.is_empty() {
                            continue;
                        }
                        entries.extend(nets.into_iter().map(|name| ast::RouteEntry {
                            net: ast::Ident { name, span: entry.net.span },
                            near: near.clone(),
                            ..entry.clone()
                        }));
                    }
                    route.entries = entries;
                    known.push(ast::BoardItem::Route(route));
                }
                ast::BoardItem::Label(mut label) => match self.part(&label.part.name) {
                    Some(reference) => {
                        label.part.name = reference;
                        known.push(ast::BoardItem::Label(label));
                    }
                    None => warnings.push(self.unknown(&label.part.name, label.part.span)),
                },
                ast::BoardItem::Plane(mut plane) => {
                    self.nets(&mut plane.nets, warnings);
                    known.push(ast::BoardItem::Plane(plane));
                }
                ast::BoardItem::Match(mut group) => {
                    self.nets(&mut group.nets, warnings);
                    known.push(ast::BoardItem::Match(group));
                }
                ast::BoardItem::Pair(mut pair) => {
                    let mut nets = pair.nets.to_vec();
                    self.nets(&mut nets, warnings);
                    if let Ok(nets) = <[ast::Ident; 2]>::try_from(nets) {
                        pair.nets = nets;
                        known.push(ast::BoardItem::Pair(pair));
                    }
                }
                ast::BoardItem::Via(mut via) => {
                    let Some(net) = self.net(&via.net.name) else {
                        warnings.push(self.unknown(&via.net.name, via.net.span));
                        continue;
                    };
                    via.net.name = net;
                    known.push(ast::BoardItem::Via(via));
                }
                ast::BoardItem::Track(mut track) => {
                    let mut named = Vec::from_iter(track.net.take());
                    let stated = named.len();
                    self.nets(&mut named, warnings);
                    if named.len() < stated {
                        continue;
                    }
                    track.net = named.pop();
                    let pins = track.corners.iter().filter_map(|corner| match &corner.at {
                        ast::Spot::Pin(pin) => Some(pin),
                        ast::Spot::Point(_) => None,
                    });
                    let mut sound = true;
                    for pin in pins {
                        match self.pin(&pin.name) {
                            Some(found) => _ = self.pins.insert(pin.name.clone(), found),
                            None => {
                                let message = format!(
                                    "`{}` is no pin of a part: a track goes to a pin or to a place, \
                                     as in `to R1.2 to 15, 8`",
                                    pin.name
                                );
                                warnings.push(Diagnostic::warning(pin.span, message));
                                sound = false;
                            }
                        }
                    }
                    if sound {
                        known.push(ast::BoardItem::Track(track));
                    }
                }
                other => known.push(other),
            }
        }
        known
    }

    /// Nets in the names of the schematic, without those there are not.
    fn nets(&mut self, nets: &mut Vec<ast::Ident>, warnings: &mut Vec<Diagnostic>) {
        nets.retain_mut(|net| match self.net(&net.name) {
            Some(name) => {
                net.name = name;
                true
            }
            None => {
                warnings.push(self.unknown(&net.name, net.span));
                false
            }
        });
    }
}

/// The copper a part is on, by its name or as the side of the board.
pub(crate) fn side(layer: &str) -> Option<PcbLayer> {
    match layer {
        "top" | "front" => Some(PcbLayer::Fcu),
        "bottom" | "back" => Some(PcbLayer::Bcu),
        other => match other.strip_prefix("inner").and_then(|number| number.parse().ok()) {
            Some(number) => (1..=pcb::MOST_INNER).contains(&number).then_some(PcbLayer::Inner(number)),
            None => PcbLayer::from_name(other),
        },
    }
}

/// How the code calls a layer.
pub(crate) fn layer_name(layer: PcbLayer) -> String {
    match layer {
        PcbLayer::Fcu => "top".into(),
        PcbLayer::Inner(number) => format!("inner{number}"),
        PcbLayer::Bcu => "bottom".into(),
    }
}

/// The copper of a board that is to have `count` layers.
fn stack(count: &cw_lang::units::Value, span: Span, warnings: &mut Vec<Diagnostic>) -> Vec<PcbLayer> {
    let count = count.scaled();
    let most = f64::from(pcb::MOST_INNER) + 2.0;
    let fits = (2.0..=most).contains(&count) && count.fract() == 0.0;
    let used = if fits { count as usize } else { (count.clamp(2.0, most)).ceil() as usize };
    let used = used + used % 2;
    if !fits || used as f64 != count {
        let message =
            format!("a board has an even number of layers, from 2 to {most}: this one gets {used}");
        warnings.push(Diagnostic::warning(span, message));
    }
    PcbLayer::stack(used)
}

/// The net of a plane, its layer and its region, if that is not all of the
/// board.
type Plane = (usize, PcbLayer, Region);
type Region = Option<Vec<[f64; 2]>>;

/// The planes of a board with these `layers`, and where their nets are in
/// the code.
fn planes_on(
    items: &[ast::BoardItem],
    layers: &[PcbLayer],
    nets: &[PcbNet],
    warnings: &mut Vec<Diagnostic>,
) -> (Vec<Plane>, Vec<(usize, Span)>, Vec<Span>) {
    let index = |name: &str| nets.iter().find(|n| n.name == name).map(|n| n.index);
    let mut planes: Vec<Plane> = Vec::new();
    let (mut implied, mut spans) = (Vec::new(), Vec::new());
    for item in items {
        let ast::BoardItem::Plane(plane) = item else { continue };
        let wanted = plane.layer.as_ref().map(|layer| (layer, side(&layer.name)));
        if let Some((layer, on)) = wanted
            && on.is_none_or(|on| !layers.contains(&on))
        {
            let there: Vec<String> =
                layers.iter().map(|layer| format!("`{}`", layer_name(*layer))).collect();
            let mut message = format!(
                "there is no layer `{}`: this board has {}",
                layer.name,
                there.join(", ")
            );
            if let Some(PcbLayer::Inner(number)) = on {
                let needed = usize::from(number) + 2;
                message += &format!(", and more with `layers {}`", needed.max(4).next_multiple_of(2));
            }
            warnings.push(Diagnostic::warning(layer.span, message));
            continue;
        }
        for net in &plane.nets {
            let Some(number) = index(&net.name).filter(|net| *net != 0) else { continue };
            // Two planes can be on one layer when each says where.
            let region = plane.within.as_ref().map(|corners| region(corners));
            let shared = |other: &(usize, PcbLayer, Region)| {
                matches!((&other.2, &region), (Some(a), Some(b)) if !pcb::overlap(a, b))
            };
            let free = |layer: &PcbLayer| {
                planes.iter().all(|plane| plane.1 != *layer || shared(plane))
            };
            let on = wanted.and_then(|wanted| wanted.1).unwrap_or_else(|| {
                let inner = layers.iter().filter(|l| matches!(l, PcbLayer::Inner(_)));
                inner.copied().find(free).unwrap_or(PcbLayer::Bcu)
            });
            let whole = |plane: &&(usize, PcbLayer, Region)| {
                plane.1 == on && plane.2.is_none() && region.is_none()
            };
            if let Some(other) = planes.iter().find(whole) {
                if other.0 != number {
                    let message = format!(
                        "the plane of `{}` is on `{}` already: put `{}` on another layer, or say \
                         where on this one with `within`",
                        nets[other.0].name,
                        layer_name(on),
                        net.name
                    );
                    warnings.push(Diagnostic::warning(net.span, message));
                }
                continue;
            }
            planes.push((number, on, region));
            implied.push((number, net.span));
            spans.push(plane.span);
        }
    }
    (planes, implied, spans)
}

/// The areas without copper, and where the code says them.
fn keepouts(
    items: &[ast::BoardItem],
    layers: &[PcbLayer],
    warnings: &mut Vec<Diagnostic>,
) -> (Vec<pcb::Keepout>, Vec<Span>) {
    let (mut areas, mut spans) = (Vec::new(), Vec::new());
    for item in items {
        let ast::BoardItem::Keepout(said) = item else { continue };
        let Some(on) = layers_of(&said.layers, layers, warnings) else { continue };
        let bars = |what: &str| said.what.is_empty() || said.what.iter().any(|word| word.name == what);
        areas.push(pcb::Keepout {
            layers: on,
            polygon: region(&said.within),
            tracks: bars("tracks"),
            vias: bars("vias"),
            planes: bars("planes"),
        });
        spans.push(said.span);
    }
    (areas, spans)
}

/// The layers of an area by their names. `None` when there is none of them,
/// for that is not the same as on all.
fn layers_of(
    names: &[ast::Ident],
    layers: &[PcbLayer],
    warnings: &mut Vec<Diagnostic>,
) -> Option<Vec<PcbLayer>> {
    let mut on = Vec::new();
    for layer in names {
        match side(&layer.name).filter(|on| layers.contains(on)) {
            Some(layer) => on.push(layer),
            None => {
                let message = format!("there is no layer `{}` on this board", layer.name);
                warnings.push(Diagnostic::warning(layer.span, message));
            }
        }
    }
    (!on.is_empty() || names.is_empty()).then_some(on)
}

/// The parts of the board that have a name.
fn areas(items: &[ast::BoardItem], layers: &[PcbLayer], warnings: &mut Vec<Diagnostic>) -> Vec<pcb::Area> {
    let mut areas = Vec::new();
    for item in items {
        let ast::BoardItem::Area(said) = item else { continue };
        let Some(on) = layers_of(&said.layers, layers, warnings) else { continue };
        areas.push(pcb::Area {
            name: said.name.name.clone(),
            layers: on,
            polygon: region(&said.within),
            clearance: said.clearance.as_ref().map(|least| least.length_mm()).filter(|least| *least > 0.0),
        });
    }
    areas
}

/// `planes` as what the board has. `whole` is the region of one that has
/// none of its own.
fn zones(planes: Vec<Plane>, whole: &[[f64; 2]], clearance: f64) -> Vec<pcb::Zone> {
    let zone = |(net, layer, region): Plane| pcb::Zone {
        net,
        layer,
        polygon: region.unwrap_or_else(|| whole.to_vec()),
        min_thickness: 0.2,
        clearance,
        priority: 0,
        fill: Vec::new(),
    };
    let mut zones: Vec<pcb::Zone> = planes.into_iter().map(zone).collect();
    // The smaller one is on top.
    let sizes: Vec<f64> = zones.iter().map(|zone| pcb::area(&zone.polygon)).collect();
    for (i, zone) in zones.iter_mut().enumerate() {
        let below = |j: usize| sizes[j] > sizes[i] || sizes[j] == sizes[i] && j < i;
        zone.priority = (0..sizes.len()).filter(|j| below(*j)).count() as u32;
    }
    zones
}

/// The least layers that the code names one of.
fn named_layers(items: &[ast::BoardItem]) -> usize {
    let named = items.iter().flat_map(|item| match item {
        ast::BoardItem::Plane(plane) => plane.layer.iter().collect::<Vec<_>>(),
        ast::BoardItem::Keepout(area) => area.layers.iter().collect(),
        ast::BoardItem::Area(area) => area.layers.iter().collect(),
        ast::BoardItem::Track(track) => track.corners.iter().filter_map(|c| c.layer.as_ref()).collect(),
        _ => Vec::new(),
    });
    let inner = named.filter_map(|layer| match side(&layer.name) {
        Some(PcbLayer::Inner(number)) => Some(usize::from(number)),
        _ => None,
    });
    inner.max().map_or(2, |inner| (inner + 2).next_multiple_of(2))
}

/// Lower the items of a `board` block into a typed [`PcbBoard`]: a net
/// table resolved from the schematic, one footprint per `place` entry that
/// matches a placed part, and what its `route` entries and `rules` ask for.
///
/// Coordinates are millimetres on the board plane; `place` positions are
/// absolute board coordinates, rotation is the part's rotation in degrees.
fn board_from(
    items: &[ast::BoardItem],
    pins: &Pins,
    schematic: &Schematic,
    library: &[LibSymbol],
    // KiCad's design rules, and where to tell what is wrong with them.
    theirs: Option<(&str, Span)>,
    warnings: &mut Vec<Diagnostic>,
) -> (PcbBoard, Routing, Hand) {
    // Resolve the schematic's nets, so pads can point at net indices.
    let netlist = cw_netlist::resolve(schematic, library);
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
    let mut track_width = 0.2;
    let mut rules = pcb::Rules::default();
    for item in items {
        if let ast::BoardItem::Rules(block) = item {
            for rule in &block.rules {
                if let Err(message) = apply(rule, &mut rules, &mut track_width) {
                    warnings.push(Diagnostic::warning(rule.span, message));
                }
            }
        }
    }
    let mut routing = Routing::default();
    let mut layers = PcbLayer::stack(2);
    let stacks = items.iter().filter_map(|item| match item {
        ast::BoardItem::Stackup(said) => Some((said.span, impedance::stackup(said, warnings)?)),
        _ => None,
    });
    let stackup = stacks.last();
    // What the board may have more, if it needs them.
    let mut wider = None;
    for item in items {
        match item {
            ast::BoardItem::Layers(ast::Layers { count: Some(count), span }) => {
                layers = stack(count, *span, warnings);
                (routing.layers, wider) = (Some(*span), None);
            }
            ast::BoardItem::Layers(ast::Layers { count: None, .. }) => {
                let least = named_layers(items);
                (layers, routing.layers) = (PcbLayer::stack(least), None);
                wider = (least == 2).then(|| PcbLayer::stack(4));
            }
            ast::BoardItem::Stackup(said) => {
                if let Some(count) = &said.count {
                    layers = stack(count, said.span, warnings);
                }
            }
            _ => {}
        }
    }
    let stackup = stackup.map(|(span, stackup)| {
        let count = stackup.copper.len();
        let says = |item: &ast::BoardItem| match item {
            ast::BoardItem::Layers(said) => Some(said.span),
            _ => None,
        };
        if let Some(said) = items.iter().find_map(says)
            && layers.len() != count
        {
            let message = format!("the `stackup` has {count} layers: that counts, not what is said here");
            warnings.push(Diagnostic::warning(said, message));
        }
        (layers, wider) = (PcbLayer::stack(count), None);
        routing.layers.get_or_insert(span);
        stackup
    });
    routing.plan.rules = rules;
    let index = |name: &str| nets.iter().find(|n| n.name == name).map(|n| n.index);
    // Nets that are to be routed though no `route` says so.
    let mut implied: Vec<(usize, Span)> = Vec::new();
    let (planes, over, plane_spans) = planes_on(items, &layers, &nets, warnings);
    // The parts whose footprints only KiCad has, when it is not there.
    let mut missing: Vec<(String, Span)> = Vec::new();
    let mut off: Vec<usize> = Vec::new();
    let mut areas = areas(items, &layers, warnings);
    routing.width = track_width;
    let length = |value: &Option<cw_lang::units::Value>| {
        value.as_ref().map(|value| value.length_mm()).filter(|length| *length > 0.0)
    };
    // The nets that have another width near some parts.
    // What the code wants of them as lines.
    let mut asks: Vec<Ask> = Vec::new();
    let mut nears: Vec<(usize, &[ast::Ident], f64, Span)> = Vec::new();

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
                    .filter(|layer| !matches!(layer, PcbLayer::Inner(_)))
                    .unwrap_or(PcbLayer::Fcu);
                let rotation = place.rot.as_ref().map(|v| v.scaled()).unwrap_or(0.0);
                let at = [place.x.length_mm(), place.y.length_mm()];
                let footprint_uuid = format!("fp-{}", Uuid::new_v4());
                let lib = library.iter().find(|lib| lib.lib_id == symbol.lib_id);
                let named = symbol.properties.iter().find(|p| p.name == "Footprint");
                let said = named.map(|p| p.value.as_str()).filter(|name| !name.is_empty());
                let pins = lib.map_or(0, |lib| lib.pins.len());
                let mut named = package::footprint(&symbol.lib_id, pins, said);
                if let (None, Some(said), true) =
                    (&named, said, symbol.lib_id.starts_with("elec-seed:"))
                {
                    named = package::footprint(&symbol.lib_id, pins, None);
                    let message = format!(
                        "there is no package `{said}` for `{reference}`: name a size, as in \
                         `pkg=0603`, or a footprint of KiCad, as in `pkg=\"Library:Name\"`"
                    );
                    warnings.push(Diagnostic::warning(place.span, message));
                }
                let found = named.as_deref().map(pcb::library::footprint);
                if let (Some(Err(_)), false) = (&found, pcb::library::installed()) {
                    missing.push((reference.to_string(), place.span));
                } else if let Some(Err(why)) = &found {
                    let message = format!("{why}: `{reference}` gets simple pads");
                    warnings.push(Diagnostic::warning(place.span, message));
                }
                let numbers: Vec<&str> =
                    lib.iter().flat_map(|lib| &lib.pins).map(|pin| pin.number.as_str()).collect();
                let found = found.and_then(Result::ok);
                let library_id = match &found {
                    Some(_) => named.unwrap_or_default(),
                    None => symbol.lib_id.clone(),
                };
                if let Some(found) = &found
                    && let Some(pin) = numbers.iter().find(|n| found.pads.iter().all(|p| p.number != **n))
                {
                    let message = format!("`{library_id}` has no pad for pin {pin} of `{reference}`");
                    warnings.push(Diagnostic::warning(place.span, message));
                }
                let (mut pads, mut windows, models, bare) = match found {
                    Some(found) => (found.pads, found.windows, found.models, found.keepouts),
                    None => (lib.map(simple_pads).unwrap_or_default(), Vec::new(), Vec::new(), Vec::new()),
                };
                for pad in &mut windows {
                    if layer == PcbLayer::Bcu {
                        *pad = pad.flipped();
                    }
                    pad.rotation += rotation;
                    pad.footprint = footprint_uuid.clone();
                }
                for pad in &mut pads {
                    // The bottom is seen through the board.
                    if layer == PcbLayer::Bcu {
                        *pad = pad.flipped();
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
                    windows,
                    models,
                    keepouts: bare.iter().map(|area| area.placed(at, rotation, layer)).collect(),
                });
            }
            ast::BoardItem::Route(route) => {
                for entry in &route.entries {
                    let width = entry.width.as_ref().map(|v| v.length_mm());
                    let net = index(&entry.net.name);
                    if entry.off {
                        off.extend(net);
                        if width.is_none() && entry.ohms.is_none() && entry.clearance.is_none() && entry.class.is_none() {
                            continue;
                        }
                    }
                    if !entry.near.is_empty() && (entry.clearance.is_some() || entry.class.is_some()) {
                        let message = "a clearance or a class is for all of a net: give an `area` a clearance of its own";
                        if !warnings.iter().any(|warning| warning.span == entry.span && warning.message == message) {
                            warnings.push(Diagnostic::warning(entry.span, message.to_string()));
                        }
                    }
                    if let (Some(net), Some(width)) = (net, width.filter(|width| *width > 0.0))
                        && !entry.near.is_empty()
                    {
                        nears.push((net, &entry.near, width, entry.span));
                        continue;
                    }
                    // The first entry for a net counts: `route VCC 1mm`,
                    // then `route all 0.25mm`.
                    if let Some(net) = net.filter(|net| *net != 0)
                        && routing.plan.orders.iter().all(|order| order.net != net)
                    {
                        let width = width.filter(|width| *width > 0.0).unwrap_or(track_width);
                        if let Some(ohms) = entry.ohms.as_ref().map(|ohms| ohms.scaled()) {
                            asks.push(Ask { nets: vec![net], ohms, width: None, gap: None, span: entry.span });
                        }
                        routing.plan.orders.push(pcb::Order::new(net, width));
                        routing.orders.push(entry.span);
                        routing.keep(net, &entry.class, length(&entry.clearance));
                    }
                }
            }
            ast::BoardItem::Pair(pair) => {
                let size = |value: &Option<cw_lang::units::Value>, otherwise: f64| {
                    let size = value.as_ref().map(|value| value.length_mm());
                    size.filter(|size| *size > 0.0).unwrap_or(otherwise)
                };
                let pads = |net: &ast::Ident| index(&net.name).filter(|net| *net != 0);
                let (Some(first), Some(second)) = (pads(&pair.nets[0]), pads(&pair.nets[1])) else {
                    continue;
                };
                let taken = |net| routing.plan.pairs.iter().any(|pair| pair.nets.contains(&net));
                if first == second || taken(first) || taken(second) {
                    let message = "a pair is of two nets that are in no other pair";
                    warnings.push(Diagnostic::warning(pair.span, message.to_string()));
                    continue;
                }
                if let Some(ohms) = pair.ohms.as_ref().map(|ohms| ohms.scaled()) {
                    let size = |size: &Option<cw_lang::units::Value>| {
                        size.as_ref().map(|size| size.length_mm()).filter(|size| *size > 0.0)
                    };
                    let (width, gap) = (size(&pair.width), size(&pair.gap));
                    asks.push(Ask { nets: vec![first, second], ohms, width, gap, span: pair.span });
                }
                routing.plan.pairs.push(pcb::Pair {
                    on: Vec::new(),
                    nets: [first, second],
                    width: size(&pair.width, track_width),
                    gap: size(&pair.gap, routing.plan.rules.clearance),
                });
                routing.pairs.push(pair.span);
                for net in [first, second] {
                    routing.keep(net, &pair.class, length(&pair.clearance));
                }
                if pair.off {
                    off.extend([first, second]);
                }
            }
            ast::BoardItem::Match(group) => {
                let mut members: Vec<usize> = group.nets.iter().filter_map(|n| index(&n.name)).collect();
                members.retain(|net| *net != 0);
                implied.extend(members.iter().map(|net| (*net, group.span)));
                let within = group.within.as_ref().map(|within| within.length_mm());
                let within = within.filter(|within| *within > 0.0).unwrap_or(WITHIN);
                routing.plan.matches.push(pcb::Match { nets: members, within });
                routing.matches.push(group.span);
            }
            ast::BoardItem::Shape(_)
            | ast::BoardItem::Holes(_)
            | ast::BoardItem::Plane(_)
            | ast::BoardItem::Keepout(_)
            | ast::BoardItem::Area(_)
            | ast::BoardItem::Track(_)
            | ast::BoardItem::Via(_)
            | ast::BoardItem::Text(_)
            | ast::BoardItem::Label(_)
            | ast::BoardItem::Layers(_)
            | ast::BoardItem::Stackup(_)
            | ast::BoardItem::Rules(_) => {}
        }
    }
    // One message, not one for each of them.
    if let Some((_, span)) = missing.first() {
        let parts: Vec<&str> = missing.iter().map(|part| part.0.as_str()).collect();
        let more = parts.len().saturating_sub(8);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        let message = format!(
            "install KiCad 10 first (https://www.kicad.org/download): the footprints of its libraries are missing, \
             so these parts have simple pads and the board cannot be made: {}{more}",
            parts[..parts.len().min(8)].join(", ")
        );
        warnings.push(Diagnostic::warning(*span, message));
    }
    implied.extend(over);
    for (net, parts, width, span) in nears {
        for part in parts {
            if let Some(area) = areas.iter().find(|area| area.name == part.name) {
                let (polygon, layers) = (area.polygon.clone(), area.layers.clone());
                routing.plan.near.push(pcb::Near { net, polygon, layers, width, reach: 0.0 });
                implied.push((net, span));
                continue;
            }
            let Some(part) = footprints.iter().find(|f| f.reference == part.name) else { continue };
            if !part.pads.iter().any(|pad| pad.net == net) {
                continue;
            }
            let edge = |pick: fn(f64, f64) -> f64, from: f64, out: f64| {
                [0, 1].map(|axis| {
                    let at = |pad: &pcb::Pad| part.pad_centre(pad)[axis] + out * pad.extent()[axis] / 2.0;
                    part.pads.iter().map(at).fold(from, pick) + out * NEAR
                })
            };
            let (low, high) = (edge(f64::min, f64::INFINITY, -1.0), edge(f64::max, f64::NEG_INFINITY, 1.0));
            let polygon = vec![low, [high[0], low[1]], high, [low[0], high[1]]];
            routing.plan.near.push(pcb::Near { net, polygon, layers: Vec::new(), width, reach: 0.0 });
            implied.push((net, span));
        }
    }
    for (net, span) in implied {
        let plan = &mut routing.plan;
        if plan.orders.iter().all(|order| order.net != net)
            && plan.pairs.iter().all(|pair| !pair.nets.contains(&net))
        {
            plan.orders.push(pcb::Order::new(net, track_width));
            routing.orders.push(span);
        }
    }

    let mut spacing = routing.spacing.clone();
    if let Some((text, start)) = theirs {
        let strange = dru::apply(text, &nets, &mut routing, &mut areas, &mut spacing);
        warnings.extend(strange.map(|message| Diagnostic::warning(start, message)));
    }

    routing.asked = routing.plan.clone();
    routing.leave_alone(&off);

    let outline = shape(items, &symbols, &mut footprints, warnings);
    let thickness = stackup.as_ref().map_or(1.6, |stackup| stackup.thickness());
    let mut board = PcbBoard { layers, nets, footprints, outline, thickness, stackup, ..PcbBoard::default() };
    let unfitted = symbols.iter().filter(|symbol| symbol.dnp);
    board.unfitted = unfitted.filter_map(|symbol| symbol_reference(symbol)).collect();
    let usual = routing.plan.rules.clearance;
    board.coupled = routing.asked.pairs.iter().map(|pair| (pair.nets, pair.gap.min(usual))).collect();
    (board.areas, board.spacing) = (areas, spacing);
    let (keepouts, area_spans) = keepouts(items, &board.layers, warnings);
    board.keepouts = keepouts;
    for item in items {
        let ast::BoardItem::Place(place) = item else { continue };
        if let Some(part) = board.footprint_by_reference(&place.part.name)
            && let Some(pad) = pcb::outside(&board, part)
        {
            let message = format!("pad {pad} of `{}` is not on the board", part.reference);
            warnings.push(Diagnostic::warning(place.span, message));
        }
    }
    if let Some([min, max]) = pcb::extent(&board) {
        let whole = match board.outline.is_empty() {
            true => vec![min, [max[0], min[1]], max, [min[0], max[1]]],
            false => board.outline.clone(),
        };
        let clearance = routing.plan.rules.clearance;
        board.zones = zones(planes, &whole, clearance);
        if let Some(layers) = wider {
            // Its warnings are those of the planes above.
            let (planes, ..) = planes_on(items, &layers, &board.nets, &mut Vec::new());
            routing.plan.wider = Some(pcb::Wider { layers, zones: zones(planes, &whole, clearance) });
        }
    }
    let gap = routing.plan.rules.clearance;
    let Routing { plan, asked, .. } = &mut routing;
    let impedances = impedance::fit(&asks, &board, gap, [plan, asked], warnings);
    routing.impedances = impedances;
    let mut hand = track::lay(items, pins, &routing.asked, track_width, &mut board, warnings);
    hand.zones = plane_spans;
    hand.keepouts = area_spans;
    letter(items, &mut board, &mut hand, warnings);
    (board, routing, hand)
}

/// Puts the texts and the names of the parts on the silkscreen.
fn letter(items: &[ast::BoardItem], board: &mut PcbBoard, hand: &mut Hand, warnings: &mut Vec<Diagnostic>) {
    let angle = |value: &Option<cw_lang::units::Value>| value.as_ref().map_or(0.0, |value| value.scaled());
    let height = |value: &Option<cw_lang::units::Value>| {
        value.as_ref().map(|value| value.length_mm()).filter(|size| *size > 0.0).unwrap_or(pcb::board::LETTERS)
    };
    for item in items {
        match item {
            ast::BoardItem::Text(text) => {
                let on = text.layer.as_ref().map(|layer| (layer, side(&layer.name)));
                let layer = match on {
                    None => PcbLayer::Fcu,
                    Some((_, Some(layer @ (PcbLayer::Fcu | PcbLayer::Bcu)))) => layer,
                    Some((layer, _)) => {
                        let message = format!("a text is on `top` or on `bottom`, not on `{}`", layer.name);
                        warnings.push(Diagnostic::warning(layer.span, message));
                        PcbLayer::Fcu
                    }
                };
                hand.texts.push(text.span);
                board.texts.push(pcb::Text {
                    text: text.text.clone(),
                    at: text.at.each_ref().map(|value| value.length_mm()),
                    rotation: angle(&text.rot),
                    size: height(&text.size),
                    layer,
                });
            }
            ast::BoardItem::Label(label) => {
                if board.footprint_by_reference(&label.part.name).is_none() {
                    let message = format!("`{}` is not placed: it has no label", label.part.name);
                    warnings.push(Diagnostic::warning(label.span, message));
                    continue;
                }
                board.labels.push(pcb::Label {
                    part: label.part.name.clone(),
                    shown: label.shown,
                    at: label.at.as_ref().map(|at| at.each_ref().map(|value| value.length_mm())),
                    rotation: angle(&label.rot),
                    size: height(&label.size),
                });
            }
            _ => {}
        }
    }
}

/// The corners of a region; two are those of a rectangle.
fn region(corners: &[[cw_lang::units::Value; 2]]) -> Vec<[f64; 2]> {
    let corners: Vec<[f64; 2]> =
        corners.iter().map(|corner| corner.each_ref().map(|value| value.length_mm())).collect();
    match corners[..] {
        [a, b] => vec![a, [b[0], a[1]], b, [a[0], b[1]]],
        _ => corners,
    }
}

/// The edge of the board, whose holes are added to its parts.
fn shape(
    items: &[ast::BoardItem],
    symbols: &[&SymbolInstance],
    footprints: &mut Vec<Footprint>,
    warnings: &mut Vec<Diagnostic>,
) -> Vec<[f64; 2]> {
    use pcb::format;
    let mut shape = format::Shape::default();
    let mut warn = |span: Span, message: String| warnings.push(Diagnostic::warning(span, message));
    for item in items {
        let ast::BoardItem::Shape(said) = item else { continue };
        if !shape.outline.is_empty() {
            warn(said.span, "the board has its size already: this one is left out".into());
            continue;
        }
        let found = match &said.kind {
            ast::ShapeKind::Size { size, corner } => {
                let size = size.each_ref().map(|value| value.length_mm());
                let corner = corner.as_ref().map_or(0.0, |corner| corner.length_mm());
                format::Shape { outline: format::rectangle(size, corner), holes: Vec::new() }
            }
            ast::ShapeKind::Outline(corners) => {
                format::Shape { outline: region(corners), holes: Vec::new() }
            }
            ast::ShapeKind::Format { name, length } => {
                let Some(format) = format::format(&name.name) else {
                    let known = pcb::FORMATS.iter().map(|format| format.name.to_string()).collect();
                    let hint = did_you_mean(&name.name, known);
                    warn(name.span, format!("there is no format `{}`{hint}", name.name));
                    continue;
                };
                if length.is_some() && !format.any_length {
                    warn(said.span, format!("`{}` has one length only", format.name));
                }
                format.shape(length.as_ref().map(|length| length.length_mm()).filter(|l| *l > 0.0))
            }
        };
        let turn = said.rot.as_ref().map_or(0.0, |turn| turn.scaled()) / 90.0;
        if turn.fract() != 0.0 {
            warn(said.span, "a board is rotated by quarters: 90, 180 or 270".into());
        }
        let at = said.at.as_ref().map_or([0.0; 2], |at| at.each_ref().map(|value| value.length_mm()));
        let found = found.turned(turn.round() as i32).moved(at);
        let area = pcb::area(&found.outline);
        if area.is_nan() || area <= 0.0 {
            warn(said.span, "a board of this size has no room".into());
            continue;
        }
        shape = found;
    }
    for item in items {
        let ast::BoardItem::Holes(said) = item else { continue };
        let size = match &said.size {
            ast::HoleSize::Wide(size) => size.length_mm(),
            ast::HoleSize::Screw(name) => match format::screw(&name.name.to_lowercase()) {
                Some(size) => size,
                None => {
                    let known: Vec<String> =
                        format::SCREWS.iter().map(|screw| format!("`{}`", screw.0)).collect();
                    let message =
                        format!("there is no screw `{}`: write a diameter, or {}", name.name, known.join(", "));
                    warn(said.span, message);
                    continue;
                }
            },
        };
        if size <= 0.0 {
            warn(said.span, "a hole has a diameter, as `3.2mm`".into());
            continue;
        }
        if let Some(at) = &said.at {
            shape.holes.push((at.each_ref().map(|value| value.length_mm()), size));
            continue;
        }
        if shape.outline.is_empty() {
            warn(said.span, "holes in the corners need a board with a `size` or a `format`".into());
            continue;
        }
        let inset = said.inset.as_ref().map_or(format::inset(size), |inset| inset.length_mm());
        let end = |axis: usize, pick: fn(f64, f64) -> f64, from: f64| {
            shape.outline.iter().map(|corner| corner[axis]).fold(from, pick)
        };
        let low = [0, 1].map(|axis| end(axis, f64::min, f64::INFINITY) + inset);
        let high = [0, 1].map(|axis| end(axis, f64::max, f64::NEG_INFINITY) - inset);
        let corners = [low, [high[0], low[1]], [low[0], high[1]], high];
        shape.holes.extend(corners.map(|at| (at, size)));
    }
    let taken: Vec<String> = symbols.iter().filter_map(|symbol| symbol_reference(symbol)).collect();
    let free = (1..).map(|number| format!("H{number}")).filter(|name| !taken.contains(name));
    let holes = shape.holes.iter().zip(free).map(|((at, size), name)| {
        format::hole(&name, &format!("fp-{}", Uuid::new_v4()), *at, *size)
    });
    footprints.extend(holes);
    shape.outline
}

/// How much matched lengths may differ when the code does not say, in
/// millimetres.
const WITHIN: f64 = 0.5;

/// How far around the pads of a part a width that is `at` it counts.
const NEAR: f64 = 2.0;

/// Takes one line of a `rules` block: `clearance 0.2mm`, or by its older
/// form `clearance min = 150um`.
fn apply(
    rule: &ast::Rule,
    rules: &mut pcb::Rules,
    track_width: &mut f64,
) -> Result<(), String> {
    // The numbers, and those that follow a word by it.
    let (mut plain, mut named) = (Vec::new(), BTreeMap::new());
    let mut word = None;
    for value in &rule.values {
        match value {
            ast::ParamValue::Num(value) => match word.take() {
                Some(word) => _ = named.insert(word, value.length_mm()),
                None => plain.push(value.length_mm()),
            },
            ast::ParamValue::Word(name) | ast::ParamValue::Str(name) => word = Some(name.as_str()),
        }
    }
    let name = rule.name.name.as_str();
    if plain.iter().chain(named.values()).any(|value| *value <= 0.0) {
        return Err(format!("`{name}` has to be more than 0"));
    }
    let first = plain.first().or(named.get("default")).or(named.get("min")).copied();
    let missing = || format!("`{name}` needs a size, as in `{name} 0.2mm`");
    match name {
        "clearance" => rules.clearance = first.ok_or_else(missing)?,
        "track_width" | "trace_width" => {
            *track_width = first.ok_or_else(missing)?;
            if let Some(least) = named.get("min") {
                rules.least_width = *least;
            }
        }
        "via" => {
            let size = plain.first().or(named.get("pad")).copied().unwrap_or(rules.via_size);
            let drill = plain.get(1).or(named.get("drill")).copied().unwrap_or(size / 2.0);
            if drill >= size {
                return Err("the drill of a via, its second size, has to be the smaller one".into());
            }
            (rules.via_size, rules.via_drill) = (size, drill);
        }
        other => {
            let known = "`clearance`, `track_width` and `via`";
            return Err(format!("there is no rule `{other}`: there are {known}"));
        }
    }
    Ok(())
}

/// The `Reference` property of a symbol, if it carries one.
pub(crate) fn symbol_reference(symbol: &SymbolInstance) -> Option<String> {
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
    let place = |(index, pin): (usize, &cw_kicad::sch::LibPin)| Pad {
        slot: None,
        round: None,
        own: Vec::new(),
        finish: None,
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
fn pad_net(netlist: &cw_netlist::Netlist, nets: &[PcbNet], uuid: Uuid, number: &str) -> usize {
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
    use cw_core::schematic::Wire;

    /// Whatever the reason, a drawing with other nets than the code's must
    /// not pass for the circuit.
    #[test]
    fn a_drawing_that_differs_from_the_code_is_an_error() {
        let code = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- a\nVCC -- R2 -- b\n";
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty());
        let circuit = Elaborator::new(&document).unwrap();
        let (sheet, _) = arrange(draw(&circuit, &Layout::default(), |_| true), &circuit.library);
        assert!(compare(&circuit, &sheet).is_ok());

        let pin = |part: usize| {
            let Item::Symbol(symbol) = &sheet.items[part] else { panic!() };
            cw_netlist::pin_at(symbol, &circuit.library, "2").unwrap()
        };
        let mut joined = sheet.clone();
        joined.items.push(Item::Wire(Wire::new(vec![pin(0), pin(1)])));
        let error = compare(&circuit, &joined).unwrap_err();
        assert!(error.message.contains("joins `R1"), "{error}");

        let mut cut = sheet.clone();
        cut.items.retain(|item| matches!(item, Item::Symbol(_)));
        let error = compare(&circuit, &cut).unwrap_err();
        assert!(error.message.contains("does not join"), "{error}");
    }
}
