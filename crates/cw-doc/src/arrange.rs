//! Lays a lowered schematic out as one is drawn by hand: supplies at the
//! top, ground at the bottom, chains running down in columns, and wires
//! along the sheet's axes around the parts.
//!
//! The netlist is read off the sheet's geometry, so a wire that touched a
//! pin or ran along a wire of another net would join the two. The router
//! never does that, and the result is compared with the connections the
//! code states before it is accepted.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use cw_core::geometry::{Millimetres, Mirror, Placement, Point};
use cw_core::schematic::{Item, Junction, LabelKind, Schematic};
use uuid::Uuid;

use cw_kicad::sch::LibSymbol;

use crate::symbol::{GRID, box_of};

/// The cells between two columns and between two rows of parts.
const COLUMN: i32 = 16;
const ROW: i32 = 14;
/// The parts side by side before a rank goes on in another row.
const COLUMNS: usize = 12;
/// The first cell used, so that the sheet has a margin.
const MARGIN: i32 = 16;

type Cell = (i32, i32);

/// Where a wire's point or a label is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Anchor {
    /// A pin of a symbol, by their indices.
    Pin(usize, usize),
    /// A symbol's own position, where a rail connects.
    Centre(usize),
    /// A point of its own, such as a bare net name.
    Free(usize),
}

/// A symbol to place.
struct Part {
    item: usize,
    /// The pins' numbers and their cells from the symbol's position.
    pins: Vec<(String, Cell)>,
    /// The ways that lead from the pins away from the body.
    ways: Vec<Cell>,
    kind: Kind,
    /// Half the width and height of a big part's box.
    size: Option<(i32, i32)>,
    /// The columns within that box that are free from top to bottom: those
    /// between the units of a symbol.
    gaps: Vec<i32>,
}

impl Part {
    /// Whether it may be turned over, for a chain to go through it.
    fn turns(&self) -> bool {
        self.size.is_none() || self.pins.len() == 2
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Part,
    Supply,
    Ground,
}

/// Lays `schematic` out.
pub(crate) fn arrange(schematic: &mut Schematic, library: &[LibSymbol]) {
    let parts = parts(schematic, library);
    let (points, free) = anchors(schematic, &parts, library);
    let nets = joined(schematic, &points);
    let shape = Shape::of(schematic, &parts, &points);
    let known = LAST.with_borrow(|last| {
        last.iter().find(|last| last.0 == shape).map(|last| last.1.clone())
    });
    if let Some(sheet) = known {
        sheet.put(schematic);
        return;
    }
    let wanted = stated(&nets, &parts, schematic);
    let original = schematic.clone();
    // More room between the parts, should the wires not fit.
    for spread in 0..3 {
        *schematic = original.clone();
        lay_out(schematic, &parts, &points, free, &nets, 1 + spread);
        if drawn(schematic, library) == wanted {
            break;
        }
    }
    LAST.with_borrow_mut(|last| {
        last.insert(0, (shape, Sheet::of(schematic)));
        last.truncate(KEPT);
    });
}

thread_local! {
    /// The last sheets laid out. Most keys typed change a value or a
    /// comment, and leave everything where it is.
    static LAST: RefCell<Vec<(Shape, Sheet)>> = const { RefCell::new(Vec::new()) };
}

/// How many are kept: the whole circuit, and the parts of it that are shown.
const KEPT: usize = 8;

/// All of a schematic that its layout depends on.
#[derive(Debug, PartialEq)]
struct Shape {
    /// Each symbol, and its pins: a part's definition may change.
    symbols: Vec<(String, Vec<(String, Cell)>)>,
    wires: Vec<Vec<Anchor>>,
    labels: Vec<(LabelKind, String, Anchor)>,
}

impl Shape {
    fn of(
        schematic: &Schematic,
        parts: &[Part],
        points: &HashMap<(i64, i64), Anchor>,
    ) -> Self {
        let mut pins = parts.iter().map(|part| part.pins.clone());
        let mut shape = Self { symbols: Vec::new(), wires: Vec::new(), labels: Vec::new() };
        for item in &schematic.items {
            match item {
                Item::Symbol(symbol) => {
                    shape.symbols.push((symbol.lib_id.clone(), pins.next().unwrap_or_default()));
                }
                Item::Wire(wire) => {
                    shape.wires.push(wire.points.iter().map(|at| points[&key(*at)]).collect());
                }
                Item::Label(label) => {
                    shape.labels.push((label.kind, label.text.clone(), points[&key(label.at)]));
                }
                _ => {}
            }
        }
        shape
    }
}

/// Where everything of a schematic is, in its items' order.
#[derive(Debug, Clone)]
struct Sheet {
    symbols: Vec<Placement>,
    wires: Vec<Vec<Point>>,
    labels: Vec<Point>,
    junctions: Vec<Point>,
}

impl Sheet {
    fn of(schematic: &Schematic) -> Self {
        let mut sheet = Self {
            symbols: Vec::new(),
            wires: Vec::new(),
            labels: Vec::new(),
            junctions: Vec::new(),
        };
        for item in &schematic.items {
            match item {
                Item::Symbol(symbol) => sheet.symbols.push(symbol.at),
                Item::Wire(wire) => sheet.wires.push(wire.points.clone()),
                Item::Label(label) => sheet.labels.push(label.at),
                Item::Junction(junction) => sheet.junctions.push(junction.at),
                _ => {}
            }
        }
        sheet
    }

    /// Puts a schematic of the same shape there.
    fn put(self, schematic: &mut Schematic) {
        let mut symbols = self.symbols.into_iter();
        let mut wires = self.wires.into_iter();
        let mut labels = self.labels.into_iter();
        for item in &mut schematic.items {
            match item {
                Item::Symbol(symbol) => symbol.at = symbols.next().unwrap_or(symbol.at),
                Item::Wire(wire) => wire.points = wires.next().unwrap_or_default(),
                Item::Label(label) => label.at = labels.next().unwrap_or(label.at),
                _ => {}
            }
        }
        let junctions = self.junctions.into_iter().map(|at| Item::Junction(Junction::new(at)));
        schematic.items.extend(junctions);
    }
}

fn parts(schematic: &Schematic, library: &[LibSymbol]) -> Vec<Part> {
    let symbols = schematic.items.iter().enumerate().filter_map(|(item, it)| match it {
        Item::Symbol(symbol) => Some((item, symbol)),
        _ => None,
    });
    symbols
        .map(|(item, symbol)| {
            let lib = library.iter().find(|lib| lib.lib_id == symbol.lib_id);
            let cell = |v: f64| (v / GRID).round() as i32;
            let pins = lib.iter().flat_map(|lib| &lib.pins).map(|pin| {
                let at = pin.at.position;
                let (x, y) = (cell(at.x.0), -cell(at.y.0));
                // A quarter turn, counter-clockwise, with y down.
                let turned = symbol.at.rotation.0 == 90.0;
                (pin.number.clone(), if turned { (y, -x) } else { (x, y) })
            });
            let ways = lib.iter().flat_map(|lib| &lib.pins).map(|pin| {
                let quarter = (pin.at.rotation.0 / 90.0).round() as i32;
                let turned = i32::from(symbol.at.rotation.0 == 90.0);
                // A pin's line leads into the body.
                [(-1, 0), (0, 1), (1, 0), (0, -1)][(quarter + turned).rem_euclid(4) as usize]
            });
            let turned = symbol.at.rotation.0 == 90.0;
            let size = lib.and_then(box_of).map(|(x, y)| if turned { (y, x) } else { (x, y) });
            let kind = match symbol.lib_id.rsplit(':').next() {
                Some("GND") => Kind::Ground,
                Some("PWR_FLAG") => Kind::Supply,
                _ => Kind::Part,
            };
            let gaps = lib.filter(|_| size.is_some() && !turned).map(gaps).unwrap_or_default();
            Part { item, pins: pins.collect(), ways: ways.collect(), kind, size, gaps }
        })
        .collect()
}

/// The columns of a symbol that nothing is in, with something on both sides.
fn gaps(lib: &LibSymbol) -> Vec<i32> {
    let spans = cw_kicad::installed::spans(lib);
    let cells = |(from, to): &(f64, f64)| ((from / GRID).floor() as i32, (to / GRID).ceil() as i32);
    let spans: Vec<(i32, i32)> = spans.iter().map(cells).collect();
    let first = spans.iter().map(|span| span.0).min().unwrap_or(0);
    let last = spans.iter().map(|span| span.1).max().unwrap_or(0);
    let free = |x: &i32| !spans.iter().any(|(from, to)| (*from..=*to).contains(x));
    (first..=last).filter(free).collect()
}

/// A point as something to look up.
fn key(point: Point) -> (i64, i64) {
    let key = |v: f64| (v * 1000.0).round() as i64;
    (key(point.x.0), key(point.y.0))
}

/// What every point used by a wire or a label is attached to, and how many
/// are attached to nothing.
fn anchors(
    schematic: &Schematic,
    parts: &[Part],
    library: &[LibSymbol],
) -> (HashMap<(i64, i64), Anchor>, usize) {
    let mut anchors = HashMap::new();
    for (index, part) in parts.iter().enumerate() {
        let Item::Symbol(symbol) = &schematic.items[part.item] else { continue };
        anchors.insert(key(symbol.at.position), Anchor::Centre(index));
        for (pin, (number, _)) in part.pins.iter().enumerate() {
            if let Some(at) = cw_netlist::pin_at(symbol, library, number) {
                // Several at one point are one: the first.
                anchors.entry(key(at)).or_insert(Anchor::Pin(index, pin));
            }
        }
    }
    let mut free = 0;
    let used = schematic.items.iter().flat_map(|item| match item {
        Item::Wire(wire) => wire.points.clone(),
        Item::Label(label) => vec![label.at],
        _ => Vec::new(),
    });
    for point in used {
        anchors.entry(key(point)).or_insert_with(|| {
            free += 1;
            Anchor::Free(free - 1)
        });
    }
    (anchors, free)
}

/// The net each anchor is on, as the wires and the labels say.
fn joined(schematic: &Schematic, points: &HashMap<(i64, i64), Anchor>) -> BTreeMap<Anchor, usize> {
    let mut nets: BTreeMap<Anchor, usize> = BTreeMap::new();
    for item in &schematic.items {
        let Item::Wire(wire) = item else { continue };
        let on: Vec<Anchor> = wire.points.iter().map(|point| points[&key(*point)]).collect();
        let fresh = nets.values().max().map_or(0, |net| net + 1);
        let merged: HashSet<usize> = on.iter().filter_map(|a| nets.get(a).copied()).collect();
        for net in nets.values_mut().filter(|net| merged.contains(net)) {
            *net = fresh;
        }
        nets.extend(on.into_iter().map(|anchor| (anchor, fresh)));
    }
    // A pin with nothing but a label on it is a net too.
    for item in &schematic.items {
        let Item::Label(label) = item else { continue };
        let fresh = nets.values().max().map_or(0, |net| net + 1);
        nets.entry(points[&key(label.at)]).or_insert(fresh);
    }
    nets
}

type Nets = BTreeSet<BTreeSet<(Uuid, String)>>;

/// The nets the code states, as the pins on each.
fn stated(nets: &BTreeMap<Anchor, usize>, parts: &[Part], schematic: &Schematic) -> Nets {
    let mut pins: BTreeMap<usize, BTreeSet<(Uuid, String)>> = BTreeMap::new();
    for (anchor, net) in nets {
        if let Anchor::Pin(part, pin) = anchor {
            let Item::Symbol(symbol) = &schematic.items[parts[*part].item] else { continue };
            let at = parts[*part].pins[*pin].1;
            let there = parts[*part].pins.iter().filter(|pin| pin.1 == at);
            let there = there.map(|pin| (symbol.uuid, pin.0.clone()));
            pins.entry(*net).or_default().extend(there);
        }
    }
    pins.into_values().collect()
}

/// The nets the sheet shows, as the pins on each.
fn drawn(schematic: &Schematic, library: &[LibSymbol]) -> Nets {
    let netlist = cw_netlist::resolve(schematic, library);
    let nets = netlist.nets.into_iter().map(|net| {
        net.pins.into_iter().map(|pin| (pin.symbol, pin.number)).collect::<BTreeSet<_>>()
    });
    nets.filter(|net| !net.is_empty()).collect()
}

/// Places the parts, turning over those entered from below, and runs the
/// wires.
fn lay_out(
    schematic: &mut Schematic,
    parts: &[Part],
    points: &HashMap<(i64, i64), Anchor>,
    free: usize,
    nets: &BTreeMap<Anchor, usize>,
    spread: i32,
) {
    let (slots, flipped) = place(parts, nets);
    // A big part widens its column and heightens its row, by its box and by
    // room for the wires to its pins.
    let extra = |part: &Part| {
        let wires = part.pins.len() as i32 / 2;
        part.size.map_or((0, 0), |(x, y)| (x - 2 + wires, y - 2 + wires))
    };
    let columns = slots.iter().map(|slot| slot.0 + 1).max().unwrap_or(0);
    let rows = slots.iter().map(|slot| slot.1 + 1).max().unwrap_or(0);
    let (mut wide, mut high) = (vec![0; columns], vec![0; rows]);
    for (part, (column, row)) in parts.iter().zip(&slots) {
        let (x, y) = extra(part);
        wide[*column] = wide[*column].max(x);
        high[*row] = high[*row].max(y);
    }
    let along = |sizes: &[i32], step: i32| -> Vec<i32> {
        let mut at = MARGIN;
        let mut before = 0;
        let place = |(index, size): (usize, &i32)| {
            at += if index == 0 { *size } else { before + step * spread + size };
            before = *size;
            at
        };
        sizes.iter().enumerate().map(place).collect()
    };
    let (across, down) = (along(&wide, COLUMN), along(&high, ROW));
    let at: Vec<Cell> = slots.iter().map(|(column, row)| (across[*column], down[*row])).collect();
    let last = across.last().zip(wide.last()).map_or(MARGIN, |(at, size)| at + size);
    let right = last + COLUMN * spread;
    let pin = |part: usize, pin: usize| {
        let (x, y) = parts[part].pins[pin].1;
        (at[part].0 + x, at[part].1 + if flipped[part] { -y } else { y })
    };
    let cell = |anchor: Anchor| match anchor {
        Anchor::Pin(part, index) => pin(part, index),
        Anchor::Centre(part) => at[part],
        Anchor::Free(index) => (right, MARGIN + index as i32 * 4),
    };

    let mut router = Router::new(
        at.iter()
            .zip(parts)
            .map(|(at, part)| {
                let (x, y) = extra(part);
                (at.0 + x, at.1 + y)
            })
            .chain([(right, MARGIN + free as i32 * 4)]),
    );
    for (index, part) in parts.iter().enumerate() {
        router.part(at[index], part);
        for i in 0..part.pins.len() {
            match part.size {
                None => router.way_out(at[index], pin(index, i)),
                Some(size) => {
                    let (x, y) = part.ways[i];
                    let way = (x, if flipped[index] { -y } else { y });
                    router.way_from(at[index], size, &part.gaps, pin(index, i), way);
                }
            }
            // A pin on no wire is a net of its own, not to be touched. The
            // first of those at a point speaks for all.
            let first = part.pins.iter().position(|pin| pin.1 == part.pins[i].1).unwrap_or(i);
            let net = nets.get(&Anchor::Pin(index, first)).copied();
            router.terminal(pin(index, i), net);
        }
        if part.kind != Kind::Part {
            router.terminal(at[index], nets.get(&Anchor::Centre(index)).copied());
        }
    }
    for index in 0..free {
        let anchor = Anchor::Free(index);
        router.terminal(cell(anchor), nets.get(&anchor).copied());
    }

    // The labels, first, for wires to keep off their text.
    for item in &mut schematic.items {
        if let Item::Label(label) = item {
            let at = cell(points[&key(label.at)]);
            label.at = point(at);
            if label.kind != LabelKind::Power {
                let length = (label.text.chars().count() as f64 * 0.7).ceil() as i32 + 1;
                router.text(at, 1, length, 0..=0);
            }
        }
    }
    // Then the wires, the shortest first: they have the least choice.
    let mut jobs: Vec<(i32, usize, usize, Cell, Cell, usize)> = Vec::new();
    for (index, item) in schematic.items.iter().enumerate() {
        let Item::Wire(wire) = item else { continue };
        for (leg, pair) in wire.points.windows(2).enumerate() {
            let (a, b) = (points[&key(pair[0])], points[&key(pair[1])]);
            let (from, to) = (cell(a), cell(b));
            jobs.push((distance(from, to), index, leg, from, to, nets[&a]));
        }
    }
    jobs.sort_unstable();
    let mut routes: BTreeMap<(usize, usize), Vec<Cell>> = BTreeMap::new();
    for (_, item, leg, from, to, net) in jobs {
        // Unable to route, a straight line still says what is joined.
        let route = router.route(from, to, net).unwrap_or_else(|| vec![from, to]);
        routes.insert((item, leg), route);
    }
    let mut paths: BTreeMap<usize, Vec<Cell>> = BTreeMap::new();
    for ((item, _), route) in routes {
        paths.entry(item).or_default().extend(route);
    }
    for (item, mut path) in paths {
        path.dedup();
        if let Item::Wire(wire) = &mut schematic.items[item] {
            wire.points = path.into_iter().map(point).collect();
        }
    }
    for (index, part) in parts.iter().enumerate() {
        if let Item::Symbol(symbol) = &mut schematic.items[part.item] {
            symbol.at.position = point(at[index]);
            symbol.at.mirror = flipped[index].then_some(Mirror::X);
        }
    }
    let dots = router.junctions();
    schematic.items.extend(dots.into_iter().map(|at| Item::Junction(Junction::new(point(at)))));
}

fn point((x, y): Cell) -> Point {
    // To the micrometre: a sum of steps must equal the pin it ends on.
    let mm = |cell: i32| Millimetres((f64::from(cell) * GRID * 1000.0).round() / 1000.0);
    Point { x: mm(x), y: mm(y) }
}

fn distance(a: Cell, b: Cell) -> i32 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// The column and the row of every part, and whether it is turned over.
///
/// A part's rank is how many parts it is from a supply. A chain stays in
/// its column; what is parallel to it goes to the right.
fn place(parts: &[Part], nets: &BTreeMap<Anchor, usize>) -> (Vec<(usize, usize)>, Vec<bool>) {
    let count = parts.len();
    let mut on: BTreeMap<usize, Vec<(usize, Option<usize>)>> = BTreeMap::new();
    for (anchor, net) in nets {
        match anchor {
            Anchor::Pin(part, pin) => on.entry(*net).or_default().push((*part, Some(*pin))),
            Anchor::Centre(part) => on.entry(*net).or_default().push((*part, None)),
            Anchor::Free(_) => {}
        }
    }
    for members in on.values_mut() {
        members.sort_unstable();
    }
    let mut of: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (net, members) in &on {
        for (part, _) in members {
            of[*part].push(*net);
        }
    }
    let grounded: HashSet<usize> = (0..count)
        .filter(|part| parts[*part].kind == Kind::Ground)
        .flat_map(|part| of[part].iter().copied())
        .collect();

    let mut rank: Vec<Option<usize>> = vec![None; count];
    let mut parent: Vec<Option<usize>> = vec![None; count];
    let mut flipped = vec![false; count];
    let mut order = Vec::new();
    let mut seen: HashSet<usize> = HashSet::new();
    let supplies = (0..count).filter(|part| parts[*part].kind == Kind::Supply);
    let others = (0..count).filter(|part| parts[*part].kind == Kind::Part);
    // Everything a supply feeds, supply by supply; then what none does.
    for start in supplies.chain(others) {
        if rank[start].is_some() {
            continue;
        }
        rank[start] = Some(usize::from(parts[start].kind == Kind::Part));
        let mut queue = VecDeque::from([start]);
        while let Some(part) = queue.pop_front() {
            order.push(part);
            for net in &of[part] {
                if grounded.contains(net) || !seen.insert(*net) {
                    continue;
                }
                for (next, pin) in &on[net] {
                    if rank[*next].is_some() || parts[*next].kind != Kind::Part {
                        continue;
                    }
                    rank[*next] = rank[part].map(|rank| rank + 1);
                    parent[*next] = Some(part);
                    flipped[*next] = parts[*next].turns() && pin.is_some_and(|pin| parts[*next].pins[pin].1.1 > 0);
                    queue.push_back(*next);
                }
            }
        }
    }
    // A part on its own from ground up stands on it.
    for part in 0..count {
        if parent[part].is_none() && parts[part].kind == Kind::Part && parts[part].turns() {
            let top = parts[part].pins.iter().position(|pin| pin.1.1 < 0);
            let net = top.and_then(|pin| nets.get(&Anchor::Pin(part, pin)));
            flipped[part] = net.is_some_and(|net| grounded.contains(net));
        }
    }

    let ranks = rank.iter().flatten().max().map_or(0, |rank| rank + 1);
    let mut slots = vec![(0, 0); count];
    let mut row = 0;
    for level in 0..ranks {
        let mut taken: HashSet<usize> = HashSet::new();
        let mut rows = 1;
        for part in order.iter().copied().filter(|part| rank[*part] == Some(level)) {
            let wanted = parent[part].map_or(0, |parent: usize| slots[parent].0);
            let slot = (wanted..).find(|slot| !taken.contains(slot)).expect("there is no last one");
            taken.insert(slot);
            slots[part] = (slot % COLUMNS, row + slot / COLUMNS);
            rows = rows.max(slot / COLUMNS + 1);
        }
        row += rows;
    }
    let grounds = (0..count).filter(|part| parts[*part].kind == Kind::Ground);
    for (column, part) in grounds.enumerate() {
        slots[part] = (column, row);
    }
    (slots, flipped)
}

/// The four ways a wire goes.
const WAYS: [Cell; 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];

/// What a step costs beyond its length, in tenths of one: following a wire
/// of the same net is nearly free, so that nets branch rather than run
/// side by side.
const STEP: i32 = 10;
const FOLLOW: i32 = 2;
const TURN: i32 = 25;
const CROSS: i32 = 40;
const TEXT: i32 = 60;

/// A net's wires through a cell: the net, and a bit for each way they leave.
type Through = Option<(usize, u8)>;

/// Who may end or pass at a cell where wires end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Terminal {
    None,
    /// The end of a wire of this net, or of none.
    Of(Option<usize>),
}

/// The states to go on from, the one of the least estimate first and of
/// those the latest, which is the furthest. Estimates are small numbers, so
/// there is a stack for each: a heap takes most of the time of a long wire.
struct Queue {
    first: i32,
    /// No stack before this one has anything.
    at: usize,
    stacks: Vec<Vec<(i32, u32)>>,
}

impl Queue {
    /// For estimates of `first` and up.
    fn from(first: i32) -> Self {
        Self { first, at: 0, stacks: Vec::new() }
    }

    fn push(&mut self, estimate: i32, cost: i32, state: usize) {
        let stack = (estimate - self.first).max(0) as usize;
        if stack >= self.stacks.len() {
            self.stacks.resize_with(stack + 1, Vec::new);
        }
        self.stacks[stack].push((cost, state as u32));
        self.at = self.at.min(stack);
    }

    /// The cost and the state.
    fn pop(&mut self) -> Option<(i32, usize)> {
        while self.at < self.stacks.len() {
            if let Some((cost, state)) = self.stacks[self.at].pop() {
                return Some((cost, state as usize));
            }
            self.at += 1;
        }
        None
    }
}

/// Runs wires over the grid. What it knows of each cell is kept in rows:
/// this runs on every key typed.
struct Router {
    width: i32,
    height: i32,
    /// The bodies of the parts.
    solid: Vec<bool>,
    /// The text on the sheet, better avoided.
    text: Vec<bool>,
    terminals: Vec<Terminal>,
    /// The wires so far. Two nets at most: they cross square.
    wires: Vec<[Through; 2]>,
    /// The least cost known to be at a cell going a way, for the search
    /// numbered `search`, and the state before.
    best: Vec<(u32, i32, u32)>,
    search: u32,
}

impl Router {
    fn new(places: impl Iterator<Item = Cell>) -> Self {
        let mut high = (MARGIN, MARGIN);
        for at in places {
            high = (high.0.max(at.0), high.1.max(at.1));
        }
        let (width, height) = (high.0 + MARGIN, high.1 + MARGIN);
        let count = (width * height) as usize;
        Self {
            width,
            height,
            solid: vec![false; count],
            text: vec![false; count],
            terminals: vec![Terminal::None; count],
            wires: vec![[None; 2]; count],
            best: vec![(0, 0, 0); 4 * count],
            search: 0,
        }
    }

    fn index(&self, (x, y): Cell) -> Option<usize> {
        let inside = x >= 0 && y >= 0 && x < self.width && y < self.height;
        inside.then(|| (y * self.width + x) as usize)
    }

    fn cell(&self, index: usize) -> Cell {
        (index as i32 % self.width, index as i32 / self.width)
    }

    fn part(&mut self, (x, y): Cell, part: &Part) {
        let kind = part.kind;
        if let Some((wide, high)) = part.size {
            // The box and a cell around it, but for the pins' ends.
            for dy in -high - 1..=high + 1 {
                for dx in -wide - 1..=wide + 1 {
                    if let Some(index) = self.index((x + dx, y + dy)) {
                        self.solid[index] = !part.gaps.contains(&dx);
                    }
                }
            }
            // Its reference above and its value below.
            self.text((x, y), -wide, 2 * wide, -high - 3..=-high - 2);
            self.text((x, y), -wide, 2 * wide, high + 2..=high + 3);
            return;
        }
        let rows = match kind {
            Kind::Part => -2..=2,
            // The sign, beside the point the wire comes to.
            Kind::Supply => -4..=-1,
            Kind::Ground => 1..=4,
        };
        let mut body: Vec<Cell> =
            rows.flat_map(|dy| (-2..=2).map(move |dx| (x + dx, y + dy))).collect();
        if kind == Kind::Part {
            // The pins' own lines, up to but not with their ends.
            body.extend(WAYS.map(|(dx, dy)| (x + 3 * dx, y + 3 * dy)));
            self.text((x, y), 3, 4, -1..=1);
        }
        for at in body {
            if let Some(index) = self.index(at) {
                self.solid[index] = true;
            }
        }
    }

    /// Lets wires out to a pin that is nearer to its part's centre than the
    /// body is taken to reach: straight away from the centre.
    fn way_out(&mut self, centre: Cell, pin: Cell) {
        let (dx, dy) = (pin.0 - centre.0, pin.1 - centre.1);
        let step = if dx.abs() > dy.abs() { (dx.signum(), 0) } else { (0, dy.signum()) };
        if step == (0, 0) {
            return;
        }
        let mut at = pin;
        while (at.0 - centre.0).abs() <= 3 && (at.1 - centre.1).abs() <= 3 {
            if let Some(index) = self.index(at) {
                self.solid[index] = false;
            }
            at = (at.0 + step.0, at.1 + step.1);
        }
    }

    /// Lets wires out to a pin whose end is within the box around a part of
    /// `size`: the way its line comes from, as far as one of the `gaps`.
    fn way_from(&mut self, centre: Cell, size: (i32, i32), gaps: &[i32], pin: Cell, way: Cell) {
        let mut at = pin;
        while (at.0 - centre.0).abs() <= size.0 + 1 && (at.1 - centre.1).abs() <= size.1 + 1 {
            if let Some(index) = self.index(at) {
                self.solid[index] = false;
            }
            if gaps.contains(&(at.0 - centre.0)) {
                break;
            }
            at = (at.0 + way.0, at.1 + way.1);
        }
    }

    fn text(&mut self, (x, y): Cell, from: i32, length: i32, rows: std::ops::RangeInclusive<i32>) {
        for dy in rows {
            for dx in from..from + length {
                if let Some(index) = self.index((x + dx, y + dy)) {
                    self.text[index] = true;
                }
            }
        }
    }

    fn terminal(&mut self, at: Cell, net: Option<usize>) {
        if let Some(index) = self.index(at) {
            self.solid[index] = false;
            self.terminals[index] = Terminal::Of(net);
        }
    }

    /// What going through a cell costs a wire of `net` that comes in by
    /// `way` and leaves by `next`; `None` when it must not.
    fn cost(&self, at: usize, way: usize, next: usize, net: usize) -> Option<i32> {
        let mut cost = if way == next { 0 } else { TURN };
        for (other, ways) in self.wires[at].iter().flatten() {
            if *other == net {
                continue;
            }
            // Another net is only crossed, straight and square.
            let across = if WAYS[way].1 == 0 { 0b1010 } else { 0b0101 };
            if way != next || *ways != across {
                return None;
            }
            cost += CROSS;
        }
        Some(cost)
    }

    fn open(&self, at: usize, net: usize) -> bool {
        !self.solid[at]
            && match self.terminals[at] {
                Terminal::None => true,
                Terminal::Of(there) => there == Some(net),
            }
    }

    /// Runs a wire of `net`, and returns its corners.
    fn route(&mut self, from: Cell, to: Cell, net: usize) -> Option<Vec<Cell>> {
        if from == to {
            return Some(vec![from]);
        }
        let (start, goal) = (self.index(from)?, self.index(to)?);
        self.search += 1;
        // The least a step can cost, for the estimate never to be too high:
        // only a net with wires already has any to follow.
        let step = if self.wires.iter().any(|w| w.iter().flatten().any(|w| w.0 == net)) {
            FOLLOW
        } else {
            STEP
        };
        // One that is not straight ahead takes a turn as well.
        let least = |at: Cell| {
            let turn = if at.0 != to.0 && at.1 != to.1 { TURN } else { 0 };
            distance(at, to) * step + turn
        };
        // A state is a cell and the way it was come to.
        let mut queue = Queue::from(least(from));
        for way in 0..4 {
            let state = 4 * start + way;
            self.best[state] = (self.search, 0, u32::MAX);
            queue.push(least(from), 0, state);
        }
        let mut end = None;
        while let Some((cost, state)) = queue.pop() {
            if self.best[state].1 < cost {
                continue;
            }
            let (at, way) = (state / 4, state % 4);
            if at == goal {
                end = Some(state);
                break;
            }
            let here = self.cell(at);
            for (next, step) in WAYS.iter().enumerate() {
                if next == (way + 2) % 4 {
                    continue;
                }
                let through = if at == start { Some(0) } else { self.cost(at, way, next, net) };
                let Some(through) = through else { continue };
                let there = (here.0 + step.0, here.1 + step.1);
                let Some(index) = self.index(there).filter(|index| self.open(*index, net)) else {
                    continue;
                };
                let follows = self.wires[at]
                    .iter()
                    .flatten()
                    .any(|(other, ways)| *other == net && ways & (1 << next) != 0);
                let text = if self.text[index] { TEXT } else { 0 };
                let cost = cost + through + if follows { FOLLOW } else { STEP + text };
                let state_there = 4 * index + next;
                let known = self.best[state_there];
                if known.0 != self.search || cost < known.1 {
                    self.best[state_there] = (self.search, cost, state as u32);
                    queue.push(cost + least(there), cost, state_there);
                }
            }
        }
        let mut state = end? as u32;
        let mut path = Vec::new();
        while state != u32::MAX {
            path.push(self.cell(state as usize / 4));
            state = self.best[state as usize].2;
        }
        path.reverse();
        self.keep(&path, net);
        Some(corners(&path))
    }

    fn keep(&mut self, path: &[Cell], net: usize) {
        for pair in path.windows(2) {
            let step = (pair[1].0 - pair[0].0, pair[1].1 - pair[0].1);
            let way = WAYS.iter().position(|way| *way == step).expect("one cell on");
            for (at, way) in [(pair[0], way), (pair[1], (way + 2) % 4)] {
                let Some(index) = self.index(at) else { continue };
                let here = &mut self.wires[index];
                let slot = here.iter().position(|w| w.is_some_and(|w| w.0 == net));
                let slot = slot.or_else(|| here.iter().position(Option::is_none));
                if let Some(slot) = slot {
                    here[slot] = Some((net, here[slot].map_or(0, |w| w.1) | 1 << way));
                }
            }
        }
    }

    /// Where three or more ways of a net meet, a pin being one.
    fn junctions(&self) -> Vec<Cell> {
        let met = |index: &usize| {
            let pin = u32::from(self.terminals[*index] != Terminal::None);
            self.wires[*index].iter().flatten().any(|(_, ways)| ways.count_ones() + pin >= 3)
        };
        (0..self.wires.len()).filter(met).map(|index| self.cell(index)).collect()
    }
}

/// The ends and the turns of a path.
fn corners(path: &[Cell]) -> Vec<Cell> {
    let straight = |a: Cell, b: Cell, c: Cell| (a.0 == b.0 && b.0 == c.0) || (a.1 == b.1 && b.1 == c.1);
    let last = path.len() - 1;
    (0..path.len())
        .filter(|i| *i == 0 || *i == last || !straight(path[i - 1], path[*i], path[i + 1]))
        .map(|i| path[i])
        .collect()
}
