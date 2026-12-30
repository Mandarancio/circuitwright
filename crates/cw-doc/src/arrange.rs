//! Lays a lowered schematic out as one is drawn by hand. Supplies and
//! grounds are signs at the pins, not wires. The small parts are around the
//! chip they belong to, and chips that have much to do with each other are
//! side by side. What is near is wired, along the sheet's axes and around
//! the parts; what is far, or has no clear way, has the name of its net at
//! both ends.
//!
//! The netlist is read off the sheet's geometry, so a wire that touched a
//! pin or ran along a wire of another net would join the two. The router
//! never does that, and the result is compared with the connections the
//! code states before it is accepted.

mod place;
mod router;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use cw_core::geometry::{Degrees, Millimetres, Mirror, Placement, Point};
use cw_core::schematic::{Item, Junction, Label, LabelKind, Schematic, SymbolInstance, Wire};
use uuid::Uuid;

use cw_kicad::sch::LibSymbol;

use crate::layout::{Put, Way};
use crate::symbol::GRID;
use router::Router;

/// A place on the schematic's grid, y growing downwards.
type Cell = (i32, i32);

/// The four ways a wire goes.
const WAYS: [Cell; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// The symbols of a circuit, and what is to be joined.
#[derive(Debug)]
pub(crate) struct Drawing {
    /// Has nothing but the symbols, in the order the nets count them.
    pub schematic: Schematic,
    pub nets: Vec<Net>,
    /// The symbols that the code puts somewhere.
    pub puts: Vec<(usize, Put)>,
}

/// What is to be one net on the sheet.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Net {
    /// Pins, by the symbol and their number.
    pub pins: Vec<(usize, String)>,
    /// The symbols of the supplies that feed it.
    pub supplies: Vec<usize>,
    /// The names to be seen on the sheet, beside those of its supplies.
    pub names: Vec<String>,
    /// What to call it where it has no name and is not in one piece.
    pub spare: String,
    /// Whether it feeds parts, though the code has no supply for it: the
    /// output of a regulator. It is drawn as one.
    pub feeds: bool,
    /// How the code wants it drawn.
    pub way: Way,
}

/// Some cells, up to and with the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Area {
    from: Cell,
    to: Cell,
}

impl Area {
    fn new(a: Cell, b: Cell) -> Self {
        Self { from: (a.0.min(b.0), a.1.min(b.1)), to: (a.0.max(b.0), a.1.max(b.1)) }
    }

    fn at(self, by: Cell) -> Self {
        Self { from: add(self.from, by), to: add(self.to, by) }
    }

    fn grown(self, by: i32) -> Self {
        Self { from: (self.from.0 - by, self.from.1 - by), to: (self.to.0 + by, self.to.1 + by) }
    }

    fn meets(&self, other: &Self) -> bool {
        self.from.0 <= other.to.0
            && other.from.0 <= self.to.0
            && self.from.1 <= other.to.1
            && other.from.1 <= self.to.1
    }

    fn with(self, other: Self) -> Self {
        Self {
            from: (self.from.0.min(other.from.0), self.from.1.min(other.from.1)),
            to: (self.to.0.max(other.to.0), self.to.1.max(other.to.1)),
        }
    }

    fn has(&self, at: Cell) -> bool {
        self.meets(&Self { from: at, to: at })
    }

    fn wide(&self) -> i32 {
        self.to.0 - self.from.0
    }

    fn high(&self) -> i32 {
        self.to.1 - self.from.1
    }
}

fn add(a: Cell, b: Cell) -> Cell {
    (a.0 + b.0, a.1 + b.1)
}

fn times(way: Cell, by: i32) -> Cell {
    (way.0 * by, way.1 * by)
}

fn distance(a: Cell, b: Cell) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// A symbol to place.
#[derive(Debug, Clone, PartialEq)]
struct Part {
    /// The pins' numbers.
    pins: Vec<String>,
    /// The ways it may be put, the usual one first.
    poses: Vec<Pose>,
    /// For a supply, what is drawn at each pin it feeds.
    sign: Option<Sign>,
    /// The file it is placed in.
    file: Option<u32>,
}

/// One way to put a symbol. Cells are from its position.
#[derive(Debug, Clone, PartialEq)]
struct Pose {
    at: Placement,
    /// The pins, and the way that leads from each away from the body.
    pins: Vec<(Cell, Cell)>,
    /// The body: one for each unit.
    bodies: Vec<Area>,
    /// The fields.
    text: Vec<Area>,
}

/// The sign of a supply.
#[derive(Debug, Clone, PartialEq)]
struct Sign {
    name: String,
    /// Whether it hangs from what it is on: ground, or a negative supply.
    low: bool,
}

/// What is put on a net: the sign of a supply or a name.
#[derive(Debug, Clone, Copy)]
enum Flag<'a> {
    Sign(&'a Sign),
    Name(&'a str, LabelKind),
}

/// How many cells a text takes, in steps: a letter more or less is no reason
/// to move everything.
fn length(text: &str) -> i32 {
    let cells = (text.chars().count() as f64 * 0.7).ceil() as i32;
    (cells + 2) / 3 * 3
}

impl Flag<'_> {
    /// The cells it takes beside the one it is attached to, from there,
    /// going `way`.
    fn area(&self, way: Cell) -> Area {
        match self {
            Self::Sign(sign) if way.0 == 0 => {
                let half = (length(&sign.name) / 2).max(1);
                Area::new((-half, way.1), (half, 4 * way.1))
            }
            Self::Sign(sign) => Area::new(way, times(way, 2 + length(&sign.name))),
            Self::Name(name, _) => Area::new(way, times(way, 2 + length(name))),
        }
    }

    /// How much worse it reads going `way` than as it is best.
    fn slant(&self, way: Cell) -> i32 {
        match self {
            Self::Sign(sign) => slant(sign.low, way),
            Self::Name(..) if way.0 == 0 => 6,
            Self::Name(..) => 0,
        }
    }

    fn label(&self, at: Cell, way: Cell) -> Label {
        // Quarter turns, counter-clockwise from the right.
        let turns = [(1, 0), (0, -1), (-1, 0), (0, 1)].iter().position(|w| *w == way);
        let turns = turns.unwrap_or(0) as i32;
        let (kind, text, turns) = match self {
            // As drawn, a ground points down and any other supply up.
            Self::Sign(sign) => {
                let usual = if cw_core::schematic::is_ground(&sign.name) { 3 } else { 1 };
                (LabelKind::Power, sign.name.as_str(), (turns - usual).rem_euclid(4))
            }
            Self::Name(name, kind) => (*kind, *name, turns),
        };
        Label::new(kind, text, point(at), Degrees(f64::from(turns) * 90.0))
    }
}

/// How much worse the sign of a supply reads going `way` than as it is
/// best: down when it is `low`, else up.
fn slant(low: bool, way: Cell) -> i32 {
    match way.1 {
        0 => 4,
        y if (y > 0) == low => 0,
        _ => 9,
    }
}

/// All of a circuit that its layout depends on.
#[derive(Debug, Clone, PartialEq)]
struct Shape {
    parts: Vec<Part>,
    nets: Vec<Net>,
    /// For each net that is drawn as a supply, its sign.
    signs: Vec<Option<Sign>>,
}

impl Shape {
    fn new(parts: Vec<Part>, nets: Vec<Net>) -> Self {
        let sign = |net: &Net| {
            if let Some(supply) = net.supplies.first() {
                return parts[*supply].sign.clone();
            }
            let name = net.names.first().filter(|_| net.feeds)?.clone();
            // A negative one is at the foot of what it feeds.
            let ways = net.pins.iter().filter_map(|(part, number)| {
                let part = parts.get(*part).filter(|part| part.pins.len() > 2)?;
                let pin = part.pins.iter().position(|pin| pin == number)?;
                Some(part.poses[0].pins[pin].1.1)
            });
            let low = cw_core::schematic::is_ground(&name) || ways.sum::<i32>() > 0;
            Some(Sign { name, low })
        };
        let signs = nets.iter().map(sign).collect();
        Self { parts, nets, signs }
    }
}

/// Where the symbols are, and all else that is on the sheet.
#[derive(Debug, Clone, Default)]
struct Sheet {
    symbols: Vec<Placement>,
    items: Vec<Item>,
    /// The pose and the cell of each part, and the block it is in.
    placed: Vec<(usize, Cell)>,
    block: Vec<usize>,
    /// The top left of all that is drawn.
    corner: Cell,
}

thread_local! {
    /// The last sheets laid out. Most keys typed change a value or a
    /// comment, and leave everything where it is.
    static LAST: RefCell<Vec<(Shape, Sheet)>> = const { RefCell::new(Vec::new()) };
}

/// How many are kept: the whole circuit, and the parts of it that are shown.
const KEPT: usize = 8;

/// Lays a circuit out and joins its nets. Also returns whether the parts are
/// where the code puts them, which they are not when that would short nets.
pub(crate) fn arrange(drawing: Drawing, library: &[LibSymbol]) -> (Schematic, bool) {
    let Drawing { mut schematic, mut nets, puts } = drawing;
    let ways: Vec<Way> = nets.iter_mut().map(|net| std::mem::take(&mut net.way)).collect();
    let plain = Shape::new(parts(&schematic, library), nets);
    // As if nobody had put anything anywhere, for the rest to stay where it
    // is when something is moved.
    let sheet = usual(&plain, &schematic, library);
    if puts.is_empty() && ways.iter().all(|way| *way == Way::Usual) {
        sheet.put(&mut schematic);
        return (schematic, true);
    }
    let mut shape = plain;
    for (net, way) in shape.nets.iter_mut().zip(ways) {
        net.way = way;
    }
    let wanted = stated(&shape, &schematic);
    let mut placed = sheet.placed.clone();
    for (index, put) in &puts {
        let Some(Item::Symbol(symbol)) = schematic.items.get(*index) else { continue };
        let mirror = put.mirrored.then_some(Mirror::Y);
        let at = Placement { rotation: Degrees(f64::from(put.turns) * 90.0), mirror, ..symbol.at };
        let pose = part(&SymbolInstance { at, ..symbol.clone() }, library).poses.swap_remove(0);
        shape.parts[*index].poses.push(pose);
        placed[*index] = (shape.parts[*index].poses.len() - 1, put.at);
    }
    let fixed: BTreeSet<usize> = puts.iter().map(|put| put.0).collect();
    make_room(&shape, &fixed, &mut placed);
    let own = draw(&shape, placed, sheet.block.clone());
    let mut drawn_so = schematic.clone();
    own.put(&mut drawn_so);
    if drawn(&drawn_so, library) == wanted {
        return (drawn_so, true);
    }
    sheet.put(&mut schematic);
    (schematic, false)
}

/// Moves the parts that nobody has put anywhere off those that someone has.
fn make_room(shape: &Shape, fixed: &BTreeSet<usize>, placed: &mut [(usize, Cell)]) {
    let areas = |index: usize, (pose, at): (usize, Cell)| {
        let pose = &shape.parts[index].poses[pose];
        let pins = pose.pins.iter().map(|pin| Area::new(pin.0, pin.0));
        let all = pose.bodies.iter().chain(&pose.text).copied().chain(pins);
        all.map(|area| area.at(at)).collect::<Vec<_>>()
    };
    let mut taken: Vec<Area> = fixed.iter().flat_map(|index| areas(*index, placed[*index])).collect();
    let free = |own: &[Area], taken: &[Area]| own.iter().all(|a| !taken.iter().any(|b| a.meets(b)));
    let others = || (0..shape.parts.len()).filter(|i| !fixed.contains(i) && shape.parts[*i].sign.is_none());
    let (stay, go): (Vec<usize>, Vec<usize>) =
        others().partition(|index| free(&areas(*index, placed[*index]), &taken));
    taken.extend(stay.iter().flat_map(|index| areas(*index, placed[*index])));
    for index in go {
        let (pose, at) = placed[index];
        // Around where it was, ever farther out.
        let rings = (2..200).step_by(2).flat_map(|far| {
            (-far..=far).step_by(2).flat_map(move |along| {
                [(along, far), (along, -far), (far, along), (-far, along)]
            })
        });
        let mut spots = rings.map(|by| add(at, by));
        if let Some(spot) = spots.find(|spot| free(&areas(index, (pose, *spot)), &taken)) {
            placed[index].1 = spot;
        }
        taken.extend(areas(index, placed[index]));
    }
}

/// The sheet of a circuit whose parts nobody has put anywhere.
fn usual(shape: &Shape, schematic: &Schematic, library: &[LibSymbol]) -> Sheet {
    let known = LAST.with_borrow(|last| {
        last.iter().find(|last| last.0 == *shape).map(|last| last.1.clone())
    });
    if let Some(sheet) = known {
        return sheet;
    }
    let wanted = stated(shape, schematic);
    let mut sheet = Sheet::default();
    // More room between the parts, should the sheet not say what it is to.
    for spread in 1..=3 {
        sheet = lay_out(shape, spread);
        let mut drawn_so = schematic.clone();
        sheet.clone().put(&mut drawn_so);
        if drawn(&drawn_so, library) == wanted {
            break;
        }
    }
    LAST.with_borrow_mut(|last| {
        last.insert(0, (shape.clone(), sheet.clone()));
        last.truncate(KEPT);
    });
    sheet
}

impl Sheet {
    fn put(self, schematic: &mut Schematic) {
        for (item, at) in schematic.items.iter_mut().zip(self.symbols) {
            if let Item::Symbol(symbol) = item {
                symbol.at = at;
            }
        }
        schematic.items.extend(self.items);
    }
}

fn point((x, y): Cell) -> Point {
    // To the micrometre: a sum of steps must equal the pin it ends on.
    let mm = |cell: i32| Millimetres((f64::from(cell) * GRID * 1000.0).round() / 1000.0);
    Point { x: mm(x), y: mm(y) }
}

fn parts(schematic: &Schematic, library: &[LibSymbol]) -> Vec<Part> {
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    });
    symbols.map(|symbol| part(symbol, library)).collect()
}

fn part(symbol: &SymbolInstance, library: &[LibSymbol]) -> Part {
    let field = |name| symbol.properties.iter().find(|p| p.name == name).map(|p| p.value.as_str());
    let file = symbol.source.as_ref().map(|source| source.file);
    let ground = symbol.lib_id.ends_with(":GND");
    if ground || symbol.lib_id.ends_with(":PWR_FLAG") {
        let volts = field("Voltage").and_then(|volts| volts.parse::<f64>().ok());
        let low = ground || volts.is_some_and(|volts| volts < 0.0);
        let sign = Sign { name: field("Value").unwrap_or_default().to_string(), low };
        let at = Placement { position: point((0, 0)), rotation: Degrees(0.0), mirror: None };
        let pose = Pose { at, pins: Vec::new(), bodies: Vec::new(), text: Vec::new() };
        return Part { pins: Vec::new(), poses: vec![pose], sign: Some(sign), file };
    }
    let Some(lib) = library.iter().find(|lib| lib.lib_id == symbol.lib_id) else {
        let pose = Pose {
            at: Placement { position: point((0, 0)), ..symbol.at },
            pins: Vec::new(),
            bodies: vec![Area::new((-2, -2), (2, 2))],
            text: Vec::new(),
        };
        return Part { pins: Vec::new(), poses: vec![pose], sign: None, file };
    };
    let bodies = bodies(lib);
    let fields: Vec<i32> = symbol
        .properties
        .iter()
        .filter(|p| !p.hidden && !p.value.is_empty())
        .map(|p| length(&p.value))
        .collect();
    let base = symbol.at.rotation.0;
    let pose = |rotation: f64, mirror: Option<Mirror>| {
        let at = Placement { position: point((0, 0)), rotation: Degrees(rotation), mirror };
        let placed = SymbolInstance { at, ..symbol.clone() };
        let turn = |at: Cell| turned(at, rotation, mirror);
        let pins = lib.pins.iter().map(|pin| {
            let at = cw_netlist::pin_at(&placed, library, &pin.number).unwrap_or(point((0, 0)));
            let cell = |v: f64| (v / GRID).round() as i32;
            let quarter = (pin.at.rotation.0 / 90.0).round() as i32;
            // A pin's line leads into the body.
            let out = [(-1, 0), (0, 1), (1, 0), (0, -1)][quarter.rem_euclid(4) as usize];
            ((cell(at.x.0), cell(at.y.0)), turn(out))
        });
        let pins: Vec<(Cell, Cell)> = pins.collect();
        let bodies: Vec<Area> =
            bodies.iter().map(|body| Area::new(turn(body.from), turn(body.to))).collect();
        let text = beside(&bodies, &pins, &fields);
        Pose { at, pins, bodies, text }
    };
    let usual = pose(base, symbol.at.mirror);
    let ends = match usual.pins.as_slice() {
        [a, b] => Some((a.1, b.1)),
        _ => None,
    };
    let more = match ends {
        // A chain goes through it, along the sheet or down.
        Some((a, b)) if a == times(b, -1) => {
            let over = if a.0 == 0 { Mirror::X } else { Mirror::Y };
            vec![pose(base, Some(over)), pose(base + 90.0, None), pose((base + 270.0) % 360.0, None)]
        }
        // Its pins to the other side, as of a connector.
        _ if usual.pins.iter().all(|pin| pin.1 == (-1, 0)) => vec![pose(base, Some(Mirror::Y))],
        _ => Vec::new(),
    };
    let poses = std::iter::once(usual).chain(more).collect();
    Part { pins: lib.pins.iter().map(|pin| pin.number.clone()).collect(), poses, sign: None, file }
}

/// A cell of a symbol, with y growing downwards, where the symbol's placement
/// puts it.
fn turned(at: Cell, rotation: f64, mirror: Option<Mirror>) -> Cell {
    let quarters = (rotation / 90.0).round() as i32;
    // Counter-clockwise, with y down.
    let (x, y) = (0..quarters.rem_euclid(4)).fold(at, |(x, y), _| (y, -x));
    match mirror {
        Some(Mirror::X) => (x, -y),
        Some(Mirror::Y) => (-x, y),
        None => (x, y),
    }
}

/// The boxes around the body of a symbol as its library has it: one for each
/// of the units that are side by side.
fn bodies(lib: &LibSymbol) -> Vec<Area> {
    const NEARLY: f64 = 0.05;
    let mut boxes: Vec<Area> = Vec::new();
    for graphic in &lib.graphics {
        let one = LibSymbol { graphics: vec![graphic.clone()], pins: Vec::new(), ..lib.clone() };
        let Some((min, max)) = cw_kicad::installed::extent(&one) else { continue };
        let low = |v: f64| (v / GRID + NEARLY).floor() as i32;
        let high = |v: f64| (v / GRID - NEARLY).ceil() as i32;
        let mut area = Area::new((low(min[0]), -high(max[1])), (high(max[0]), -low(min[1])));
        // What it is beside, over or in, is of the same unit.
        while let Some(index) =
            boxes.iter().position(|b| b.from.0 <= area.to.0 && area.from.0 <= b.to.0)
        {
            area = area.with(boxes.swap_remove(index));
        }
        boxes.push(area);
    }
    if boxes.is_empty() {
        boxes.push(Area::new((-1, -1), (1, 1)));
    }
    boxes.sort_by_key(|area| area.from);
    boxes
}

/// Where the fields of a symbol are drawn, from their lengths: to the right
/// of one with pins only above and below, else above and below it.
fn beside(bodies: &[Area], pins: &[(Cell, Cell)], fields: &[i32]) -> Vec<Area> {
    let body = bodies.iter().copied().reduce(Area::with).unwrap_or(Area::new((0, 0), (0, 0)));
    let centre = ((body.from.0 + body.to.0) / 2, (body.from.1 + body.to.1) / 2);
    let Some(longest) = fields.iter().max() else { return Vec::new() };
    let lines = |count: usize| (count as f64 * 1.4).ceil() as i32;
    if !pins.is_empty() && pins.iter().all(|pin| pin.1.0 == 0) {
        let half = lines(fields.len()) / 2;
        let from = (body.to.0 + 1, centre.1 - half);
        return vec![Area::new(from, (from.0 + longest, centre.1 + half))];
    }
    // Past the pins above and below, where there are any.
    let past = pins.iter().filter(|pin| pin.1.0 == 0).map(|pin| pin.0.0).max();
    let across = |long: i32| match past {
        Some(past) => (past + 1, past + 1 + long),
        None => (centre.0 - long / 2, centre.0 + long / 2),
    };
    let (left, right) = across(fields[0]);
    let mut text = vec![Area::new((left, body.from.1 - 2), (right, body.from.1 - 1))];
    if let Some(longest) = fields[1..].iter().max() {
        let (left, right) = across(*longest);
        let last = body.to.1 + lines(fields.len() - 1);
        text.push(Area::new((left, body.to.1 + 1), (right, last)));
    }
    text
}

type Nets = BTreeSet<BTreeSet<(Uuid, String)>>;

/// The nets the code states, as the pins on each.
fn stated(shape: &Shape, schematic: &Schematic) -> Nets {
    let uuid = |symbol: usize| match &schematic.items[symbol] {
        Item::Symbol(symbol) => symbol.uuid,
        _ => Uuid::nil(),
    };
    let nets = shape.nets.iter().map(|net| {
        let pins = net.pins.iter().flat_map(|(symbol, number)| {
            let part = &shape.parts[*symbol];
            let cells = &part.poses[0].pins;
            // Those at the same point are one.
            let at = part.pins.iter().position(|pin| pin == number).map(|pin| cells[pin].0);
            let there = part.pins.iter().zip(cells).filter(move |pin| Some(pin.1.0) == at);
            there.map(|pin| (uuid(*symbol), pin.0.clone()))
        });
        pins.collect::<BTreeSet<_>>()
    });
    nets.filter(|net| !net.is_empty()).collect()
}

/// The nets the sheet shows, as the pins of parts on each.
fn drawn(schematic: &Schematic, library: &[LibSymbol]) -> Nets {
    let netlist = cw_netlist::resolve(schematic, library);
    let supplies: BTreeSet<Uuid> = schematic
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Symbol(symbol) if symbol.lib_id.contains("power:") => Some(symbol.uuid),
            _ => None,
        })
        .collect();
    let nets = netlist.nets.into_iter().map(|net| {
        let pins = net.pins.into_iter().filter(|pin| !supplies.contains(&pin.symbol));
        pins.map(|pin| (pin.symbol, pin.number)).collect::<BTreeSet<_>>()
    });
    nets.filter(|net| !net.is_empty()).collect()
}

/// A place where wires of a net end: a pin, or several at one point.
#[derive(Debug, Clone, Copy)]
struct End {
    part: usize,
    at: Cell,
    way: Cell,
}

/// The longest wire that is drawn between two pins, within the parts around
/// one chip and between those of different ones. Beyond that the eye finds a
/// name faster than the other end.
const WITHIN: i32 = 60;
const BETWEEN: i32 = 40;
/// The longest wire that joins two pins of a supply.
const RAIL: i32 = 16;

/// A wire crossing more others than this is not drawn.
const CROSSINGS: usize = 2;

/// Places the parts and joins their nets, at the top left of the sheet.
fn lay_out(shape: &Shape, spread: i32) -> Sheet {
    let (placed, block) = place::place(shape, spread);
    let mut sheet = draw(shape, placed, block);
    sheet.move_to_margin();
    sheet
}

/// Joins the nets of parts that are placed.
fn draw(shape: &Shape, placed: Vec<(usize, Cell)>, block: Vec<usize>) -> Sheet {
    let Shape { parts, nets, signs } = shape;
    let ends: Vec<Vec<End>> = nets
        .iter()
        .map(|net| {
            let mut ends: Vec<End> = Vec::new();
            for (part, number) in &net.pins {
                let Some(pin) = parts[*part].pins.iter().position(|pin| pin == number) else {
                    continue;
                };
                let (pose, at) = placed[*part];
                let (cell, way) = parts[*part].poses[pose].pins[pin];
                let end = End { part: *part, at: add(at, cell), way };
                if !ends.iter().any(|other| other.at == end.at) {
                    ends.push(end);
                }
            }
            ends
        })
        .collect();

    // All that is drawn, and room around it for names.
    let names = nets.iter().flat_map(|net| net.names.iter().chain([&net.spare]));
    let longest = names.map(|name| length(name)).max().unwrap_or(0);
    let mut router = Router::new(router::sheet(shape, &placed), 12 + longest);
    for (part, (pose, at)) in parts.iter().zip(&placed) {
        router.part(&part.poses[*pose], *at);
    }
    for (index, part) in parts.iter().enumerate() {
        let (pose, at) = placed[index];
        for (number, (cell, _)) in part.pins.iter().zip(&part.poses[pose].pins) {
            // One on no net is not to be touched.
            router.terminal(add(at, *cell), None);
            debug_assert!(!number.is_empty());
        }
    }
    for (net, ends) in ends.iter().enumerate() {
        for end in ends {
            router.terminal(end.at, Some(net));
        }
    }

    let mut sheet = Pen { router, shape, items: Vec::new(), signed: HashMap::new() };
    // What could be a wire, the shortest first: they have the least choice.
    let mut jobs: Vec<(i32, usize, usize, usize)> = Vec::new();
    for (net, ends) in ends.iter().enumerate() {
        jobs.extend(links(signs[net].is_some(), nets[net].way, ends, &block).map(|(d, a, b)| (d, net, a, b)));
    }
    jobs.sort_unstable();
    let mut pieces: Vec<Pieces> = ends.iter().map(|ends| Pieces::new(ends)).collect();
    // A pin that no wire goes to has its name first, for wires to keep off.
    let mut wired: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (_, net, a, b) in &jobs {
        wired.extend([(*net, *a), (*net, *b)]);
    }
    for (net, ends) in ends.iter().enumerate() {
        for (index, _) in ends.iter().enumerate() {
            if ends.len() > 1 && !wired.contains(&(net, index)) {
                pieces[net].flagged[index] = true;
                sheet.name(net, &[ends[index]], &[]);
            }
        }
    }
    for (_, net, a, b) in jobs {
        if pieces[net].joined(a, b) {
            continue;
        }
        let supply = signs[net].is_some();
        let far = nets[net].way == Way::Wires;
        if let Some(path) = sheet.wire(ends[net][a].at, ends[net][b].at, net, supply, far) {
            pieces[net].join(a, b, path);
        }
    }
    for (net, pieces) in pieces.into_iter().enumerate() {
        sheet.finish(net, &ends[net], pieces);
    }
    // A supply that nothing here is on.
    let mut spot = (0, sheet.router.bottom() + 6);
    let mut symbols = Vec::new();
    for (index, (part, (pose, at))) in parts.iter().zip(&placed).enumerate() {
        let pose = &part.poses[*pose];
        let mut at = *at;
        if let Some(sign) = &part.sign {
            at = sheet.signed.get(&index).copied().unwrap_or_else(|| {
                let flag = Flag::Sign(sign);
                let way = if sign.low { (0, 1) } else { (0, -1) };
                sheet.items.push(Item::Label(flag.label(spot, way)));
                let here = spot;
                spot.0 += 6 + length(&sign.name);
                here
            });
        }
        symbols.push(Placement { position: point(at), ..pose.at });
    }
    let Pen { router, mut items, .. } = sheet;
    let dots = router.junctions().into_iter();
    items.extend(dots.map(|at| Item::Junction(Junction::new(point(at)))));
    Sheet { symbols, items, placed, corner: router.corner(), block }
}

impl Sheet {
    /// Moves everything to the top left, but for a margin.
    fn move_to_margin(&mut self) {
        const MARGIN: i32 = 10;
        let corner = self.corner;
        let by = (MARGIN - corner.0, MARGIN - corner.1);
        let cell = |v: f64| (v / GRID).round() as i32;
        let shift = |at: &mut Point| *at = point(add((cell(at.x.0), cell(at.y.0)), by));
        self.symbols.iter_mut().for_each(|at| shift(&mut at.position));
        self.placed.iter_mut().for_each(|part| part.1 = add(part.1, by));
        for item in &mut self.items {
            match item {
                Item::Wire(wire) => wire.points.iter_mut().for_each(shift),
                Item::Label(label) => shift(&mut label.at),
                Item::Junction(junction) => shift(&mut junction.at),
                _ => {}
            }
        }
    }
}

/// The pairs of a net's ends that a wire might join, with how far apart they
/// are.
fn links<'a>(
    supply: bool,
    way: Way,
    ends: &'a [End],
    block: &'a [usize],
) -> impl Iterator<Item = (i32, usize, usize)> + 'a {
    let together = |a: &End, b: &End| block[a.part] == block[b.part];
    let mut links = Vec::new();
    if way == Way::Tags || ends.is_empty() {
        return links.into_iter();
    }
    if supply && way != Way::Wires {
        for (a, one) in ends.iter().enumerate() {
            for (b, other) in ends.iter().enumerate().skip(a + 1) {
                let far = distance(one.at, other.at);
                // Side by side, for one sign to be enough.
                let along = (other.at.0 - one.at.0, other.at.1 - one.at.1);
                let level = along.0 * one.way.0 + along.1 * one.way.1 == 0;
                if level && one.way == other.way && far <= RAIL && together(one, other) {
                    links.push((far, a, b));
                }
            }
        }
    } else {
        // The shortest tree through them all.
        let far = |a: usize, b: usize| {
            let (a, b) = (&ends[a], &ends[b]);
            distance(a.at, b.at) + if together(a, b) { 0 } else { WITHIN - BETWEEN }
        };
        let mut near: Vec<(i32, usize)> = (0..ends.len()).map(|b| (far(0, b), 0)).collect();
        let mut out: Vec<usize> = (1..ends.len()).collect();
        while let Some(at) = (0..out.len()).min_by_key(|at| near[out[*at]].0) {
            let next = out.swap_remove(at);
            let (length, from) = near[next];
            if length <= WITHIN || way == Way::Wires {
                links.push((length, from, next));
            }
            for other in &out {
                near[*other] = near[*other].min((far(next, *other), next));
            }
        }
    }
    links.into_iter()
}

/// The pieces of a net that wires hold together.
struct Pieces {
    /// Which piece each end is in, by one of its ends.
    of: Vec<usize>,
    /// The ends that have their name already.
    flagged: Vec<bool>,
    /// The cells of the wires, with an end on each.
    paths: Vec<(usize, Vec<Cell>)>,
}

impl Pieces {
    fn new(ends: &[End]) -> Self {
        Self { of: (0..ends.len()).collect(), flagged: vec![false; ends.len()], paths: Vec::new() }
    }

    fn joined(&self, a: usize, b: usize) -> bool {
        self.of[a] == self.of[b]
    }

    fn join(&mut self, a: usize, b: usize, path: Vec<Cell>) {
        let (keep, drop) = (self.of[a], self.of[b]);
        self.of.iter_mut().filter(|of| **of == drop).for_each(|of| *of = keep);
        self.paths.push((a, path));
    }
}

/// Draws the wires, the names and the signs.
struct Pen<'a> {
    router: Router,
    shape: &'a Shape,
    items: Vec<Item>,
    /// Where the symbols of the supplies go: to their first signs.
    signed: HashMap<usize, Cell>,
}

impl Pen<'_> {
    /// Draws a wire, if there is a good way for it. Returns its cells.
    fn wire(&mut self, from: Cell, to: Cell, net: usize, straight: bool, far: bool) -> Option<Vec<Cell>> {
        let any = far;
        let far = distance(from, to);
        let (most, crossings) = if straight { (far + 2, 0) } else { (2 * far + 16, CROSSINGS) };
        let path = self.router.route(from, to, net)?;
        if !any && (path.len() as i32 - 1 > most || self.router.crossings(&path, net) > crossings) {
            return None;
        }
        self.router.keep(&path, net);
        self.draw(&path);
        Some(path)
    }

    fn draw(&mut self, path: &[Cell]) {
        let points = router::corners(path).into_iter().map(point).collect();
        self.items.push(Item::Wire(Wire::new(points)));
    }

    /// Names a piece of a net that is in several: it has the `ends`, and
    /// wires through the cells `on`.
    fn name(&mut self, net: usize, ends: &[End], on: &[Cell]) {
        let shape = self.shape;
        let this = &shape.nets[net];
        if let Some(sign) = &shape.signs[net] {
            let at = self.flag(net, ends, on, Flag::Sign(sign));
            if let Some(supply) = this.supplies.first() {
                self.signed.entry(*supply).or_insert(at);
            }
            return;
        }
        let name = this.names.first().unwrap_or(&this.spare);
        self.flag(net, ends, on, Flag::Name(name, LabelKind::Global));
    }

    /// Puts all names and signs on a net that are still wanting.
    fn finish(&mut self, net: usize, ends: &[End], pieces: Pieces) {
        let shape = self.shape;
        let this = &shape.nets[net];
        let roots: BTreeSet<usize> = pieces.of.iter().copied().collect();
        // One in one piece needs no name but its own.
        let whole = roots.len() == 1 && this.supplies.is_empty() && this.names.is_empty();
        let mut first = None;
        for root in roots {
            let here = |index: &usize| pieces.of[*index] == root;
            let own: Vec<End> = (0..ends.len()).filter(here).map(|index| ends[index]).collect();
            let paths = pieces.paths.iter().filter(|path| here(&path.0));
            let on: Vec<Cell> = paths.flat_map(|path| path.1.iter().copied()).collect();
            if !whole && !(0..ends.len()).filter(here).any(|index| pieces.flagged[index]) {
                self.name(net, &own, &on);
            }
            first.get_or_insert((own, on));
        }
        // What else it is called, once.
        let Some((own, on)) = first else { return };
        for supply in this.supplies.iter().skip(1) {
            if let Some(sign) = &shape.parts[*supply].sign {
                let at = self.flag(net, &own, &on, Flag::Sign(sign));
                self.signed.entry(*supply).or_insert(at);
            }
        }
        let supplied = !this.supplies.is_empty();
        let kind = if supplied { LabelKind::Local } else { LabelKind::Global };
        for name in this.names.iter().skip(usize::from(!supplied)) {
            self.flag(net, &own, &on, Flag::Name(name, kind));
        }
    }

    /// Puts a flag on a piece of a net, where there is room for it, at the
    /// end of a short wire if need be. Returns where it is attached.
    fn flag(&mut self, net: usize, ends: &[End], on: &[Cell], flag: Flag) -> Cell {
        /// The longest wire to a flag.
        const REACH: i32 = 14;
        // From where, by which way, how far, and the way the flag then goes.
        let mut best: Option<(i32, Cell, Cell, i32, Cell)> = None;
        let pins = ends.iter().map(|end| (end.at, Some(end.way)));
        for (from, out) in pins.chain(on.iter().map(|cell| (*cell, None))) {
            for way in WAYS {
                // Not into the part.
                if out.is_some_and(|out| way == times(out, -1)) {
                    continue;
                }
                let start = if out.is_some() { 0 } else { 2 };
                for far in 0..=REACH {
                    let cost = start + 3 * far;
                    if best.as_ref().is_some_and(|best| best.0 <= cost) {
                        break;
                    }
                    let at = add(from, times(way, far));
                    // In the middle of a wire it would be on it.
                    if far == 0 && out.is_none() {
                        continue;
                    }
                    if far > 0 && !self.router.empty(at) {
                        break;
                    }
                    for goes in WAYS {
                        if goes == times(way, -1) || (far == 0 && goes != way) {
                            continue;
                        }
                        let bent = if goes == way { 0 } else { 2 };
                        // Right at a pin any way will do.
                        let slant = flag.slant(goes) / if far == 0 { 2 } else { 1 };
                        let cost = cost + bent + slant;
                        let better = best.as_ref().is_none_or(|best| cost < best.0);
                        if better && self.router.room(flag.area(goes).at(at)) {
                            best = Some((cost, from, way, far, goes));
                        }
                    }
                }
            }
        }
        // With no room at all it still says what is joined: at a pin.
        let end = ends[0];
        let (_, from, way, far, goes) = best.unwrap_or((0, end.at, end.way, 0, end.way));
        let at = add(from, times(way, far));
        if far > 0 {
            let path: Vec<Cell> = (0..=far).map(|step| add(from, times(way, step))).collect();
            self.router.keep(&path, net);
            self.draw(&path);
            self.router.terminal(at, Some(net));
        }
        self.router.write(flag.area(goes).at(at), goes);
        self.items.push(Item::Label(flag.label(at, goes)));
        at
    }
}
