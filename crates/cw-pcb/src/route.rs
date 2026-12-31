//! The autorouter: tracks and vias that join the pads of nets, on all
//! layers of the board.
//!
//! [`route`] does everything a [`Plan`] asks for, in this order: the
//! differential pairs (`pair`), all other nets, the lengths that have to
//! match (`tune`), and the planes. What follows is about the second.
//!
//! The board is a grid of nodes on each layer. A connection is the cheapest
//! path over it, in steps of 45°, where turns, vias and narrow copper cost
//! extra. All nets are first routed as if they could overlap; then those
//! that do are routed again and again, while what they compete for gets
//! dearer, until each has a way of its own (the PathFinder method). So no net
//! is stuck because another happened to be first.
//!
//! The grid says only where the middle of a track may be. That a node is
//! free is decided by the distance to the copper itself.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BinaryHeap, HashMap};
use std::sync::atomic::AtomicBool;

use crate::board::{Board, Layer, Pad, Segment, Via, Zone};
use crate::drc::pad_on;
use crate::geometry::{inside, line_to_pad, sides, to_line};
use crate::ratsnest::{on_plane, pad_groups, tracks};

mod pair;
pub(crate) mod tune;

/// What the copper has to keep to, in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Rules {
    /// The least distance between copper of different nets.
    pub clearance: f64,
    pub via_size: f64,
    pub via_drill: f64,
    /// The least width a track narrows to where it enters a small pad.
    pub least_width: f64,
}

impl Default for Rules {
    fn default() -> Self {
        Self { clearance: 0.2, via_size: 0.6, via_drill: 0.3, least_width: 0.15 }
    }
}

/// A net to route, and how wide.
#[derive(Debug, Clone, PartialEq)]
pub struct Order {
    pub net: usize,
    pub width: f64,
    /// The layers it may be on, each with the width it has there, as an
    /// impedance needs. Empty for all, with `width`.
    pub on: Vec<(Layer, f64)>,
}

impl Order {
    /// One that may be on any layer.
    pub fn new(net: usize, width: f64) -> Self {
        Self { net, width, on: Vec::new() }
    }

    /// How wide its tracks are on a layer.
    pub fn width_on(&self, layer: Layer) -> f64 {
        self.on.iter().find(|on| on.0 == layer).map_or(self.width, |on| on.1)
    }
}

/// Two nets to run side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct Pair {
    pub nets: [usize; 2],
    /// The width of each track, and what is between the two.
    pub width: f64,
    pub gap: f64,
    /// The layers they may be on side by side; empty for all. What joins
    /// further pads to them may be anywhere.
    pub on: Vec<Layer>,
}

impl Pair {
    /// One of its nets, by itself.
    fn order(&self, net: usize, width: f64) -> Order {
        Order { net, width, on: self.on.iter().map(|layer| (*layer, width)).collect() }
    }
}

/// Nets whose tracks are to be equally long.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub nets: Vec<usize>,
    /// How much they may differ.
    pub within: f64,
}

/// Another width for a net in a part of the board, such as around a chip.
#[derive(Debug, Clone, PartialEq)]
pub struct Near {
    pub net: usize,
    /// The corners of that part.
    pub polygon: Vec<[f64; 2]>,
    /// The layers it is on; empty for all.
    pub layers: Vec<Layer>,
    /// How far around it the width goes on.
    pub reach: f64,
    pub width: f64,
}

/// More layers for a board, and its planes with those.
#[derive(Debug, Clone, PartialEq)]
pub struct Wider {
    pub layers: Vec<Layer>,
    pub zones: Vec<Zone>,
}

impl Wider {
    pub(crate) fn of(&self, board: &Board) -> Board {
        Board { layers: self.layers.clone(), zones: self.zones.clone(), ..board.clone() }
    }
}

/// All there is to route on a board. Its planes are the board's zones.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub orders: Vec<Order>,
    pub pairs: Vec<Pair>,
    pub matches: Vec<Match>,
    pub rules: Rules,
    /// Of two for the same place the first counts.
    pub near: Vec<Near>,
    /// What the board may become when not all finds a way on it.
    pub wider: Option<Wider>,
}

/// What the router did.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Routed {
    pub segments: Vec<Segment>,
    pub vias: Vec<Via>,
    /// The copper of each of the board's zones.
    pub fills: Vec<Vec<Vec<[f64; 2]>>>,
    /// The pairs of the plan, by number, that are not side by side all the
    /// way: what of them is joined is so by single tracks.
    pub uncoupled: Vec<usize>,
    /// Nets that stayed shorter than those they have to match, and by how
    /// much.
    pub unmatched: Vec<(usize, f64)>,
    /// The nets with connections that found no way, and how many.
    pub unrouted: Vec<(usize, usize)>,
    /// The plan's [`Plan::wider`], where it took that.
    pub wider: Option<Wider>,
}

impl Routed {
    /// Puts the copper on the board it was found for.
    pub fn apply(&self, board: &mut Board) {
        if let Some(wider) = &self.wider {
            board.layers.clone_from(&wider.layers);
            board.zones.clone_from(&wider.zones);
        }
        board.segments.extend(self.segments.iter().cloned());
        board.vias.extend(self.vias.iter().cloned());
        for (zone, fill) in board.zones.iter_mut().zip(&self.fills) {
            zone.fill.clone_from(fill);
        }
    }

    pub(crate) fn missing(&self) -> usize {
        self.unrouted.iter().map(|net| net.1).sum()
    }
}

/// The grids tried, the finer ones only when something is left over.
const PITCHES: [f64; 3] = [0.2, 0.1, 0.05];
/// The most nodes a layer may have.
const MOST_NODES: f64 = 2e6;
/// How far copper may be outside of the outermost pads. The board's edge is
/// a little further out.
pub const REACH: f64 = 1.5;
/// The least between copper and the edge of a board with an outline, and how
/// far around its pads a way is looked for there.
pub const EDGE: f64 = 0.5;
const ROOM: f64 = 6.0;
/// How far from its pad a track may be narrow.
const NECK: f64 = 2.5;
/// What things cost, in millimetres of track.
const VIA_COST: f32 = 3.0;
const TURNS: [f32; 5] = [0.0, 0.1, 0.6, 4.0, 8.0];
const NARROW: f32 = 1.5;
/// Copper below the top is a little dearer, to use one side where it does,
/// and much more so where it cuts a plane.
const BELOW: f32 = 1.05;
const ON_PLANE: f32 = 2.5;
/// How much a search is drawn to its goal while nets are negotiated: quicker
/// than looking for the very cheapest way, which the last rounds do.
const EAGER: f32 = 1.5;
/// Instead of the class of a width: that of the net.
const USUAL: usize = usize::MAX;
/// The least between the edges of two holes.
const HOLES: f64 = 0.25;
/// The rounds of negotiation, and those without progress to give up after.
const ROUNDS: usize = 60;
const PATIENCE: usize = 14;
/// The same while there is a finer grid to go to, where only getting better
/// by a tenth counts as progress.
const COARSE: usize = 5;
/// How many times the work of the first grid the finer ones may take, and
/// what they may in any case, in nodes looked at. Where the room is short a
/// finer grid seldom helps, and takes long to show it.
const FINER: usize = 3;
const LEAST_WORK: usize = 3_000_000;

/// Routes `orders` on `board`, clear of all copper it has and using what is
/// of the same net. A net ordered twice is routed as first ordered.
pub fn autoroute(board: &Board, orders: &[Order], rules: &Rules) -> Routed {
    let plan = Plan { orders: orders.to_vec(), rules: rules.clone(), ..Plan::default() };
    route(board, &plan, &AtomicBool::new(false)).unwrap_or_default()
}

/// Does all of `plan` on `board`; gives up with `None` soon after `stop` is
/// set.
pub fn route(board: &Board, plan: &Plan, stop: &AtomicBool) -> Option<Routed> {
    let routed = route_on(board, plan, stop)?;
    let Some(wider) = plan.wider.as_ref().filter(|_| routed.missing() > 0) else {
        return Some(routed);
    };
    let mut other = route_on(&wider.of(board), plan, stop)?;
    if other.missing() >= routed.missing() {
        return Some(routed);
    }
    other.wider = Some(wider.clone());
    Some(other)
}

/// Does all of `plan` with the layers that `board` has.
fn route_on(board: &Board, plan: &Plan, stop: &AtomicBool) -> Option<Routed> {
    let rules = &plan.rules;
    let mut work = board.clone();
    let mut routed = Routed::default();
    let mut lanes = Vec::new();
    let begun = |net: &usize| board.segments.iter().any(|track| track.net == *net);
    for (number, pair) in plan.pairs.iter().enumerate() {
        // One that is begun by hand is not laid again beside that.
        if pair.nets.iter().any(begun) {
            let whole = pair.nets.iter().all(|net| apart(board, *net) == 0);
            if !whole {
                routed.uncoupled.push(number);
            }
            lanes.push(pair::Lane { links: Vec::new(), whole });
            continue;
        }
        let lane = pair::route(&mut work, pair, rules, stop)?;
        if !lane.whole {
            routed.uncoupled.push(number);
        }
        // Those that are lengthened as a pair later are evened out then.
        if !plan.matches.iter().any(|group| pair.nets.iter().any(|net| group.nets.contains(net))) {
            tune::even_out(&mut work, board, pair, rules);
        }
        lanes.push(lane);
    }

    // What the pairs left over goes the usual way.
    let mut orders: Vec<Order> = Vec::new();
    for pair in &plan.pairs {
        orders.extend(pair.nets.map(|net| Order::new(net, pair.width)));
    }
    orders.extend(plan.orders.iter().cloned());
    let planes: Vec<usize> = board.zones.iter().map(|zone| zone.net).collect();
    orders.extend(planes.iter().map(|net| Order::new(*net, 0.25)));
    let found = negotiate(&work, &orders, plan, true, stop)?;
    work.segments.extend(found.segments);
    work.vias.extend(found.vias);
    routed.unrouted = found.unrouted;

    for group in &plan.matches {
        routed.unmatched.extend(tune::equalise(&mut work, board, group, plan, &mut lanes));
    }

    if !board.zones.is_empty() {
        // A plane that tracks have cut up is joined by tracks of its own.
        for _ in 0..3 {
            crate::plane::pour_all(&mut work);
            let cut = |order: &&Order| planes.contains(&order.net) && apart(&work, order.net) > 0;
            let cut: Vec<Order> = orders.iter().filter(cut).cloned().collect();
            if cut.is_empty() {
                break;
            }
            let found = negotiate(&work, &cut, plan, false, stop)?;
            if found.segments.is_empty() && found.vias.is_empty() {
                break;
            }
            work.segments.extend(found.segments);
            work.vias.extend(found.vias);
        }
        crate::plane::pour_all(&mut work);
        routed.unrouted.retain(|(net, _)| !planes.contains(net));
        let mut planes = planes;
        planes.sort_unstable();
        planes.dedup();
        let missing = planes.into_iter().map(|net| (net, apart(&work, net)));
        routed.unrouted.extend(missing.filter(|(_, count)| *count > 0));
        routed.fills = work.zones.into_iter().map(|zone| zone.fill).collect();
    }
    routed.segments = work.segments.split_off(board.segments.len());
    routed.vias = work.vias.split_off(board.vias.len());
    Some(routed)
}

/// How many connections a net lacks.
pub(crate) fn apart(board: &Board, net: usize) -> usize {
    let mut groups: Vec<usize> = pad_groups(board, net).iter().map(|pad| pad.2).collect();
    groups.sort_unstable();
    groups.dedup();
    groups.len().saturating_sub(1)
}

/// The box copper can be in: around the pads, [`REACH`] further out, or on a
/// board with an outline what that leaves within [`EDGE`] of it. It goes
/// further where there are tracks already.
pub fn extent(board: &Board) -> Option<[[f64; 2]; 2]> {
    let (mut min, mut max) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    let outlined = board.outline.len() >= 3;
    let reach = if outlined { ROOM } else { REACH };
    for (footprint, pad) in board.pads() {
        let centre = footprint.pad_centre(pad);
        for axis in 0..2 {
            min[axis] = min[axis].min(centre[axis] - pad.extent()[axis] / 2.0 - reach);
            max[axis] = max[axis].max(centre[axis] + pad.extent()[axis] / 2.0 + reach);
        }
    }
    // As far as the tracks go that there are.
    let tracks = board.segments.iter().flat_map(|track| [track.start, track.end]);
    for at in tracks.chain(board.vias.iter().map(|via| via.at)) {
        for axis in 0..2 {
            min[axis] = min[axis].min(at[axis]);
            max[axis] = max[axis].max(at[axis]);
        }
    }
    if outlined {
        for axis in 0..2 {
            let along = || board.outline.iter().map(|corner| corner[axis]);
            min[axis] = min[axis].max(along().fold(f64::INFINITY, f64::min) + EDGE);
            max[axis] = max[axis].min(along().fold(f64::NEG_INFINITY, f64::max) - EDGE);
        }
    }
    (min[0] <= max[0] && min[1] <= max[1]).then_some([min, max])
}

/// Where the grid of a pitch begins and how many nodes it has either way.
/// `None` when the board has nothing to route or is too large for it.
fn size(board: &Board, pitch: f64) -> Option<([f64; 2], [usize; 2])> {
    let [min, max] = extent(board)?;
    // The nodes are on the middle of the pads of the largest part.
    let largest = board.footprints.iter().rev().max_by_key(|part| part.pads.len())?;
    let middle = largest.pad_centre(largest.pads.first()?);
    let origin =
        [0, 1].map(|axis| middle[axis] - ((middle[axis] - min[axis]) / pitch).floor() * pitch);
    let count = [0, 1].map(|axis| ((max[axis] - origin[axis]) / pitch).floor() + 1.0);
    let nodes = count[0] * count[1];
    (nodes <= MOST_NODES).then(|| (origin, count.map(|count| count as usize)))
}

/// Routes single nets. With `planes`, the nets that have one go down to it
/// rather than from pad to pad. Inner layers are used only when the others
/// do not do, two more at a time.
fn negotiate(
    board: &Board,
    orders: &[Order],
    plan: &Plan,
    planes: bool,
    stop: &AtomicBool,
) -> Option<Routed> {
    let mut wanted: Vec<Order> = Vec::new();
    for order in orders {
        let known = wanted.iter().any(|other| other.net == order.net);
        if order.net != 0 && !known && apart(board, order.net) > 0 {
            wanted.push(order.clone());
        }
    }
    if wanted.is_empty() {
        return Some(Routed::default());
    }
    let mut best: Option<Routed> = None;
    'depths: for depth in depths(board) {
        let mut budget = usize::MAX;
        for pitch in PITCHES {
            let Some(mut router) = Router::new(board, &wanted, plan, pitch, planes, depth) else {
                break;
            };
            router.budget = budget;
            router.last = !PITCHES.iter().any(|finer| *finer < pitch && size(board, *finer).is_some());
            let routed = router.run(stop)?;
            budget = budget.min((FINER * router.work).max(LEAST_WORK));
            if best.as_ref().is_none_or(|best| routed.missing() < best.missing()) {
                best = Some(routed);
            }
            if best.as_ref().is_some_and(|best| best.missing() == 0) {
                break 'depths;
            }
        }
    }
    Some(best.unwrap_or_else(|| {
        // Too large a board for any grid.
        let unrouted = wanted.iter().map(|order| (order.net, apart(board, order.net)));
        Routed { unrouted: unrouted.filter(|net| net.1 > 0).collect(), ..Routed::default() }
    }))
}

/// How many of the inner layers to route on: first only those that have
/// tracks already, then two more each time.
fn depths(board: &Board) -> impl Iterator<Item = usize> + use<> {
    let used = board.segments.iter().filter_map(|track| match track.layer {
        Layer::Inner(number) => Some(usize::from(number)),
        _ => None,
    });
    let used = used.max().unwrap_or(0).next_multiple_of(2);
    (used..=board.copper().len().saturating_sub(2).max(used)).step_by(2)
}

/// Whose copper a node is too near to: nobody's, one net's, or several's.
const FREE: u32 = u32::MAX;
const TAKEN: u32 = u32::MAX - 1;

fn take(node: &mut u32, net: usize) {
    let net = if net == 0 { TAKEN } else { net as u32 };
    if *node == FREE {
        *node = net;
    } else if *node != net {
        *node = TAKEN;
    }
}

fn open(node: u32, net: usize) -> bool {
    node == FREE || node == net as u32
}

/// The steps from a node, in turn around it, so that the difference of two
/// directions is the angle between them.
const STEPS: [(i32, i32); 8] =
    [(1, 0), (1, 1), (0, 1), (-1, 1), (-1, 0), (-1, -1), (0, -1), (1, -1)];
const NO_STEP: u8 = 8;

/// How far apart the places are where a track that is there already can be
/// joined, in millimetres.
const JOINTS: f64 = 1.0;

/// A pad a net has to reach, or a place on a track or via it has.
struct Goal {
    centre: [f64; 2],
    group: usize,
    /// Its smaller side.
    size: f64,
    /// For a place on a track, its layer, or `None` for a via: on all.
    track: Option<Option<Layer>>,
    /// Whether it is on a plane of its net.
    on_plane: bool,
    /// The nodes on its copper, each with how far it is from the centre.
    nodes: Vec<(u32, f32)>,
}

/// A way between two pads, or from a pad to the net's other tracks.
#[derive(Clone)]
struct Path {
    nodes: Vec<u32>,
    /// The goals at its two ends, where there are.
    ends: [Option<usize>; 2],
}

/// A net while it is routed.
struct Net {
    net: usize,
    /// The distance it keeps from others, and the class of its vias, which
    /// goes by that.
    space: f64,
    via: usize,
    /// The classes of its width and of where it narrows.
    wide: usize,
    narrow: usize,
    /// The class of its width on each layer, and `None` where it may not be.
    /// Empty for one that is the same on all.
    on: Vec<Option<usize>>,
    /// The class of its width at the nodes that have one of their own, or
    /// [`USUAL`]; empty when there are none.
    local: Vec<usize>,
    goals: Vec<Goal>,
    /// The groups of pads that there is a way between, once known.
    islands: Vec<Vec<usize>>,
    paths: Vec<Path>,
    /// The layers with a plane of this net; empty for nets without.
    planes: Vec<usize>,
    /// The boxes around those planes, in nodes.
    regions: Vec<[i32; 4]>,
    missing: usize,
    /// The nodes of either layer near enough to its pads for a neck.
    necks: Vec<bool>,
    /// The nodes its copper keeps others from, per class; then for vias.
    cover: Vec<Vec<u32>>,
}

/// A piece of new copper; on both layers when it is a via.
struct Piece {
    from: [f64; 2],
    to: [f64; 2],
    width: f64,
    layer: Option<usize>,
}

struct Router<'a> {
    /// The nodes looked at, and how many may be before it settles.
    work: usize,
    budget: usize,
    /// Whether there is no finer grid to go to.
    last: bool,
    rules: &'a Rules,
    layers: Vec<Layer>,
    /// What a track on each layer costs where there is no plane.
    price: Vec<f32>,
    /// Whose plane each node is on, or 0, and whether a via there is well
    /// within it; empty for a board without planes.
    over: Vec<(u32, bool)>,
    pitch: f64,
    origin: [f64; 2],
    across: usize,
    down: usize,
    /// The classes: every width there is, with the distance that nets of this
    /// width keep.
    widths: Vec<f64>,
    spaces: Vec<f64>,
    /// The distances that vias keep.
    via_spaces: Vec<f64>,
    /// The distance that an area asks for at each node, or not a number;
    /// empty when none does.
    tight: Vec<f32>,
    /// Per class, whose fixed copper each node is too near to.
    fixed: Vec<Vec<u32>>,
    fixed_vias: Vec<Vec<u32>>,
    /// Where a via would be on a pad, even of its own net.
    on_pad: Vec<bool>,
    /// Per class, how many nets' new copper each node is too near to.
    used: Vec<Vec<u8>>,
    used_vias: Vec<Vec<u8>>,
    /// How much each node has been competed for.
    history: Vec<f32>,
    nets: Vec<Net>,
    // What a search writes on; an entry counts when its stamp is current.
    seen: Vec<Seen>,
    now: u32,
    queue: Queue,
}

/// What a search knows of a node: what it costs, the node before and the
/// step from there. Together, for they are read together.
#[derive(Clone, Copy)]
struct Seen {
    cost: f32,
    parent: u32,
    stamp: u32,
    step: u8,
    /// Whether the search may end here.
    end: bool,
    /// Whether a via would be too near to another hole of the net, for the
    /// nodes of the first layer.
    hole: bool,
}

/// A node to go on from, the cheapest first.
struct Open {
    total: f32,
    cost: f32,
    node: u32,
}

impl PartialEq for Open {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Open {}
impl PartialOrd for Open {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Open {
    fn cmp(&self, other: &Self) -> Ordering {
        // Of equals the one further on, then any, but always the same.
        other
            .total
            .total_cmp(&self.total)
            .then(self.cost.total_cmp(&other.cost))
            .then(other.node.cmp(&self.node))
    }
}

/// The nodes to go on from. They are kept in buckets by what they cost: to
/// put one in and to take one out is a step each, where a heap has to sort.
/// Within a bucket the last one comes first, which is further on.
struct Queue {
    buckets: Vec<Vec<Open>>,
    /// What the first bucket begins at, and the first that may have any.
    base: f32,
    at: usize,
    count: usize,
    /// Those beyond the last bucket.
    far: BinaryHeap<Open>,
}

/// What a bucket is wide, in millimetres of track, and how many there are.
const BUCKET: f32 = 0.05;
const BUCKETS: usize = 4096;

impl Queue {
    fn new() -> Self {
        let buckets = (0..BUCKETS).map(|_| Vec::new()).collect();
        Self { buckets, base: 0.0, at: 0, count: 0, far: BinaryHeap::new() }
    }

    fn clear(&mut self) {
        if self.count > 0 {
            self.buckets.iter_mut().for_each(Vec::clear);
        }
        (self.base, self.at, self.count) = (0.0, 0, 0);
        self.far.clear();
    }

    fn push(&mut self, open: Open) {
        let bucket = ((open.total - self.base) / BUCKET) as usize;
        if bucket >= BUCKETS {
            return self.far.push(open);
        }
        self.at = self.at.min(bucket);
        self.count += 1;
        self.buckets[bucket].push(open);
    }

    fn pop(&mut self) -> Option<Open> {
        if self.count == 0 {
            let first = self.far.pop()?;
            (self.base, self.at) = (first.total, 0);
            self.push(first);
            while self.far.peek().is_some_and(|open| (open.total - self.base) / BUCKET < BUCKETS as f32) {
                let next = self.far.pop()?;
                self.push(next);
            }
        }
        while self.buckets[self.at].is_empty() {
            self.at += 1;
        }
        self.count -= 1;
        self.buckets[self.at].pop()
    }
}

/// What a search is to find.
#[derive(Default)]
struct Task {
    /// The nodes it may begin at, each with what that costs already.
    sources: Vec<(u32, f32)>,
    /// Where it may end: which goal that is, and what it costs still.
    targets: HashMap<u32, Vec<(usize, f32)>>,
    /// Whether it may end on any plane of the net.
    plane: bool,
}

/// The goal of a path that ends on a plane or on the net's own tracks.
const NO_GOAL: usize = usize::MAX;

/// How the copper of others counts while a net is routed.
#[derive(Clone, Copy)]
enum Others {
    /// It makes a node dearer.
    Cost(f32),
    Block,
}

impl<'a> Router<'a> {
    /// `None` when the board has nothing to route or is too large. Of its
    /// inner layers the first `depth` are for tracks.
    fn new(
        board: &Board,
        orders: &[Order],
        plan: &'a Plan,
        pitch: f64,
        planes: bool,
        depth: usize,
    ) -> Option<Self> {
        let rules = &plan.rules;
        let (origin, [across, down]) = size(board, pitch)?;
        let layers = board.copper();
        let price = layers.iter().map(|layer| if *layer == Layer::Fcu { 1.0 } else { BELOW });
        let price: Vec<f32> = price.collect();
        let nodes = across * down;
        let all = layers.len() * nodes;

        let mut kinds: Vec<(f64, f64)> = Vec::new();
        let mut via_spaces: Vec<f64> = Vec::new();
        let mut nets = Vec::new();
        for order in orders {
            let space = board.space(order.net, rules.clearance).max(rules.clearance);
            let mut class = |width: f64| {
                let same = |kind: &(f64, f64)| (kind.0 - width).abs() < 1e-6 && (kind.1 - space).abs() < 1e-6;
                kinds.iter().position(same).unwrap_or_else(|| {
                    kinds.push((width, space));
                    kinds.len() - 1
                })
            };
            let via = via_spaces.iter().position(|other| (other - space).abs() < 1e-6).unwrap_or_else(|| {
                via_spaces.push(space);
                via_spaces.len() - 1
            });
            let pads = pad_groups(board, order.net);
            let joined = on_plane(board, order.net);
            let own = |layer: &Layer| {
                planes && board.zones.iter().any(|z| z.net == order.net && z.layer == *layer)
            };
            let own: Vec<usize> = (0..layers.len()).filter(|layer| own(&layers[*layer])).collect();
            let mut goals: Vec<Goal> = pads
                .iter()
                .zip(joined)
                .map(|((pad, centre, group), joined)| Goal {
                    centre: *centre,
                    group: *group,
                    size: pad.size[0].min(pad.size[1]),
                    track: None,
                    on_plane: !own.is_empty() && joined,
                    nodes: Vec::new(),
                })
                .collect();
            let smallest = goals.iter().map(|goal| goal.size).fold(f64::INFINITY, f64::min);
            let narrow = (0.6 * smallest).max(rules.least_width).min(order.width);
            for track in tracks(board, order.net) {
                let run = [track.end[0] - track.start[0], track.end[1] - track.start[1]];
                let parts = (run[0].hypot(run[1]) / JOINTS).ceil();
                goals.extend((0..=parts as usize).map(|part| {
                    let along = if parts > 0.0 { part as f64 / parts } else { 0.0 };
                    Goal {
                        centre: [track.start[0] + along * run[0], track.start[1] + along * run[1]],
                        group: track.group,
                        size: track.width,
                        track: Some(track.layer),
                        on_plane: !own.is_empty() && track.on_plane,
                        nodes: Vec::new(),
                    }
                }));
            }
            let mut local = Vec::new();
            // Of two areas the first counts.
            for near in plan.near.iter().rev().filter(|near| near.net == order.net) {
                if local.is_empty() {
                    local = vec![USUAL; all];
                }
                let number = class(near.width);
                let layers = layers.iter().enumerate();
                let on: Vec<usize> = layers
                    .filter(|(_, layer)| near.layers.is_empty() || near.layers.contains(layer))
                    .map(|(number, _)| number)
                    .collect();
                for node in 0..nodes {
                    let at = [(0, node % across), (1, node / across)].map(|(axis, at)| origin[axis] + at as f64 * pitch);
                    let within = inside(at, &near.polygon)
                        || near.reach > 0.0 && crate::board::off(&near.polygon, at, at) <= near.reach;
                    if within {
                        on.iter().for_each(|layer| local[node + layer * nodes] = number);
                    }
                }
            }
            let narrow = order.on.iter().map(|on| on.1).fold(narrow, f64::min);
            let on = |layer: &Layer| {
                order.on.iter().find(|on| on.0 == *layer).map(|on| on.1)
            };
            let on = match order.on.is_empty() {
                true => Vec::new(),
                false => layers.iter().map(|layer| on(layer).map(&mut class)).collect(),
            };
            nets.push(Net {
                on,
                net: order.net,
                space,
                via,
                wide: class(order.width),
                narrow: class(narrow),
                local,
                goals,
                islands: Vec::new(),
                paths: Vec::new(),
                planes: own,
                regions: Vec::new(),
                missing: 0,
                necks: Vec::new(),
                cover: Vec::new(),
            });
        }
        let classes = kinds.len();
        let (widths, spaces) = kinds.into_iter().unzip();
        let mut router = Self {
            work: 0,
            budget: usize::MAX,
            last: false,
            rules,
            layers,
            price,
            over: Vec::new(),
            pitch,
            origin,
            across,
            down,
            widths,
            spaces,
            tight: Vec::new(),
            fixed: vec![vec![FREE; all]; classes],
            fixed_vias: vec![vec![FREE; nodes]; via_spaces.len()],
            on_pad: vec![false; nodes],
            used: vec![vec![0; all]; classes],
            used_vias: vec![vec![0; nodes]; via_spaces.len()],
            via_spaces,
            history: vec![0.0; all],
            nets,
            seen: vec![Seen { cost: 0.0, parent: 0, stamp: 0, step: NO_STEP, end: false, hole: false }; all],
            now: 0,
            queue: Queue::new(),
        };
        router.find_areas(board);
        router.fix(board);
        router.fix_edge(board);
        router.fix_planes(board);
        router.fix_keepouts(board);
        router.close(depth);
        router.find_necks();
        router.find_goal_nodes(board);
        Some(router)
    }

    fn nodes(&self) -> usize {
        self.across * self.down
    }

    fn position(&self, node: u32) -> [f64; 2] {
        let node = node as usize % self.nodes();
        let (x, y) = (node % self.across, node / self.across);
        [self.origin[0] + x as f64 * self.pitch, self.origin[1] + y as f64 * self.pitch]
    }

    /// The nodes of one layer in a box around `from` and `to`.
    fn around(&self, from: [f64; 2], to: [f64; 2], reach: f64) -> impl Iterator<Item = u32> + use<> {
        let range = |axis: usize, count: usize| {
            let low = (from[axis].min(to[axis]) - reach - self.origin[axis]) / self.pitch;
            let high = (from[axis].max(to[axis]) + reach - self.origin[axis]) / self.pitch;
            (low.ceil().max(0.0) as usize)..((high.floor() + 1.0).clamp(0.0, count as f64) as usize)
        };
        let (columns, across) = (range(0, self.across), self.across);
        range(1, self.down)
            .flat_map(move |y| columns.clone().map(move |x| (y * across + x) as u32))
    }

    /// How far a node has to be from other copper for a track of `width` that
    /// keeps `space`. Between two nodes a track may come nearer than at them;
    /// that is in it.
    fn room(&self, width: f64, space: f64) -> f64 {
        let room = width / 2.0 + space;
        (room * room + self.pitch * self.pitch / 2.0).sqrt()
    }

    /// Notes which distances the areas of the board ask for.
    fn find_areas(&mut self, board: &Board) {
        let nodes = self.nodes();
        let widest = self.widths.iter().copied().fold(self.rules.via_size, f64::max);
        for area in &board.areas {
            let Some(clearance) = area.clearance else { continue };
            if self.tight.is_empty() {
                self.tight = vec![f32::NAN; self.layers.len() * nodes];
            }
            // What is beside an area that asks for more has to keep that from
            // what is in it.
            let reach = if clearance > self.rules.clearance { clearance + widest / 2.0 } else { 0.0 };
            for (node, _) in self.near(&area.polygon, reach + 1e-6) {
                for layer in (0..self.layers.len()).filter(|layer| area.on(self.layers[*layer])) {
                    self.tight[node + layer * nodes] = clearance as f32;
                }
            }
        }
    }

    /// The distance between two nets that keep `one` and `other`, at a node.
    fn space(&self, node: usize, one: f64, other: f64) -> f64 {
        match self.tight.get(node) {
            Some(tight) if !tight.is_nan() => f64::from(*tight),
            _ => one.max(other),
        }
    }

    /// The same for a via, which is on all layers.
    fn via_space(&self, node: usize, one: f64, other: f64) -> f64 {
        if self.tight.is_empty() {
            return one.max(other);
        }
        let on = (0..self.layers.len()).map(|layer| self.space(node + layer * self.nodes(), one, other));
        on.fold(0.0, f64::max)
    }

    /// The most that any two nets keep.
    fn most(&self, board: &Board) -> f64 {
        let areas = board.areas.iter().filter_map(|area| area.clearance);
        board.spacing.iter().map(|own| own.1).chain(areas).fold(self.rules.clearance, f64::max)
    }

    /// Notes the copper the board has.
    fn fix(&mut self, board: &Board) {
        let most = self.most(board);
        let widest = self.widths.iter().map(|width| self.room(*width, most)).fold(self.rules.via_size / 2.0 + most, f64::max);
        let nodes = self.nodes();
        let fix = |router: &mut Self,
                       from: [f64; 2],
                       to: [f64; 2],
                       reach: f64,
                       net: usize,
                       layers: &[usize],
                       hole: bool,
                       distance: &dyn Fn([f64; 2]) -> f64| {
            let own = board.space(net, router.rules.clearance);
            let classes = 0..router.widths.len();
            let rooms: Vec<f64> =
                classes.map(|class| router.room(router.widths[class], router.spaces[class].max(own))).collect();
            for node in router.around(from, to, reach + widest) {
                let distance = distance(router.position(node));
                for (class, room) in rooms.iter().enumerate() {
                    for layer in layers {
                        let node = node as usize + layer * nodes;
                        let room = match router.tight.get(node) {
                            Some(tight) if !tight.is_nan() => router.room(router.widths[class], f64::from(*tight)),
                            _ => *room,
                        };
                        if distance < room - 1e-9 {
                            take(&mut router.fixed[class][node], net);
                        }
                    }
                }
                for kind in 0..router.via_spaces.len() {
                    let space = router.via_space(node as usize, router.via_spaces[kind], own);
                    if distance < router.rules.via_size / 2.0 + space - 1e-9 {
                        take(&mut router.fixed_vias[kind][node as usize], net);
                    }
                }
                if hole && distance < router.rules.via_size / 2.0 + 0.05 {
                    router.on_pad[node as usize] = true;
                }
            }
        };
        let stack = self.layers.clone();
        let on = |has: &dyn Fn(Layer) -> bool| -> Vec<usize> {
            (0..stack.len()).filter(|layer| has(stack[*layer])).collect()
        };
        for (footprint, pad) in board.pads() {
            let centre = footprint.pad_centre(pad);
            let reach = pad.reach();
            let layers = on(&|layer| pad_on(pad, layer));
            let distance = |at: [f64; 2]| line_to_pad(at, at, pad, centre);
            fix(self, centre, centre, reach, pad.net, &layers, true, &distance);
        }
        for track in &board.segments {
            let layers = on(&|layer| layer == track.layer);
            let half = track.width / 2.0;
            let distance = |at: [f64; 2]| (to_line(at, track.start, track.end) - half).max(0.0);
            fix(self, track.start, track.end, half, track.net, &layers, false, &distance);
        }
        for via in &board.vias {
            let half = via.size / 2.0;
            let distance = |at: [f64; 2]| (to_line(at, via.at, via.at) - half).max(0.0);
            fix(self, via.at, via.at, half, via.net, &on(&|layer| via.on(layer)), true, &distance);
        }
    }

    /// Keeps the copper off the edge of a board that has an outline. A pad
    /// may be nearer to it than that, and is reached all the same.
    fn fix_edge(&mut self, board: &Board) {
        if board.outline.len() < 3 {
            return;
        }
        let nodes = self.nodes();
        let mut near = vec![f64::INFINITY; nodes];
        let widest = self.widths.iter().copied().fold(self.rules.via_size, f64::max);
        for (from, to) in sides(&board.outline) {
            for node in self.around(from, to, EDGE + widest / 2.0) {
                let off = to_line(self.position(node), from, to);
                near[node as usize] = near[node as usize].min(off);
            }
        }
        for (node, off) in near.iter_mut().enumerate() {
            if !inside(self.position(node as u32), &board.outline) {
                *off = -1.0;
            }
        }
        for (footprint, pad) in board.pads().filter(|(_, pad)| pad.net != 0) {
            let centre = footprint.pad_centre(pad);
            for node in self.around(centre, centre, pad.reach()) {
                let at = self.position(node);
                if near[node as usize] >= 0.0 && line_to_pad(at, at, pad, centre) == 0.0 {
                    near[node as usize] = f64::INFINITY;
                }
            }
        }
        for (node, off) in near.into_iter().enumerate() {
            for (class, width) in self.widths.iter().enumerate() {
                if off < EDGE + width / 2.0 - 1e-9 {
                    for layer in 0..self.layers.len() {
                        self.fixed[class][node + layer * nodes] = TAKEN;
                    }
                }
            }
            if off < EDGE + self.rules.via_size / 2.0 - 1e-9 {
                self.fixed_vias.iter_mut().for_each(|fixed| fixed[node] = TAKEN);
            }
        }
    }

    /// Notes where the planes are. On an inner layer they are for their own
    /// nets only.
    fn fix_planes(&mut self, board: &Board) {
        if board.zones.is_empty() {
            return;
        }
        let nodes = self.nodes();
        self.over = vec![(0, false); self.layers.len() * nodes];
        // The one on top comes last.
        let mut zones: Vec<&Zone> = board.zones.iter().collect();
        zones.sort_by_key(|zone| zone.priority);
        for zone in zones {
            let Some(layer) = self.layers.iter().position(|layer| *layer == zone.layer) else {
                continue;
            };
            let corner = |pick: fn(f64, f64) -> f64, from: f64| {
                [0, 1].map(|axis| zone.polygon.iter().map(|at| at[axis]).fold(from, pick))
            };
            let (min, max) = (corner(f64::min, f64::INFINITY), corner(f64::max, f64::NEG_INFINITY));
            for node in self.around(min, max, 0.0) {
                if inside(self.position(node), &zone.polygon) {
                    self.over[node as usize + layer * nodes] = (zone.net as u32, true);
                }
            }
            let within = self.rules.via_size / 2.0 + zone.clearance;
            for (from, to) in sides(&zone.polygon) {
                for node in self.around(from, to, within) {
                    if to_line(self.position(node), from, to) < within {
                        self.over[node as usize + layer * nodes].1 = false;
                    }
                }
            }
            let node = |at: [f64; 2], axis: usize| ((at[axis] - self.origin[axis]) / self.pitch) as i32;
            let region = [node(min, 0), node(min, 1), node(max, 0), node(max, 1)];
            for net in self.nets.iter_mut().filter(|net| net.planes.contains(&layer)) {
                if net.net == zone.net {
                    net.regions.push(region);
                }
            }
        }
        // Where there is no copper of it, there is nothing to end on.
        let edge = self.rules.via_size / 2.0;
        for (area, layer) in board.keepouts.iter().filter(|area| area.planes).flat_map(|area| {
            (0..self.layers.len()).filter(|layer| area.on(self.layers[*layer])).map(move |layer| (area, layer))
        }) {
            for (node, off) in self.near(&area.polygon, edge) {
                let over = &mut self.over[node + layer * nodes];
                *over = if off <= 0.0 { (0, false) } else { (over.0, false) };
            }
        }
        for (node, (net, _)) in self.over.iter().enumerate().filter(|(_, over)| over.0 != 0) {
            if matches!(self.layers[node / nodes], Layer::Inner(_)) {
                self.fixed.iter_mut().for_each(|fixed| take(&mut fixed[node], *net as usize));
            }
        }
    }

    /// The nodes in an area and up to `reach` from it, each with how far it is
    /// off.
    fn near(&self, polygon: &[[f64; 2]], reach: f64) -> Vec<(usize, f64)> {
        let corner = |pick: fn(f64, f64) -> f64, from: f64| {
            [0, 1].map(|axis| polygon.iter().map(|at| at[axis]).fold(from, pick))
        };
        let (min, max) = (corner(f64::min, f64::INFINITY), corner(f64::max, f64::NEG_INFINITY));
        let nodes = self.around(min, max, reach).map(|node| (node as usize, self.position(node)));
        nodes.map(|(node, at)| (node, crate::board::off(polygon, at, at))).filter(|(_, off)| *off < reach).collect()
    }

    /// Keeps tracks and vias out of the areas that are to be free of them.
    fn fix_keepouts(&mut self, board: &Board) {
        let nodes = self.nodes();
        // Between two nodes a track may come nearer than at them.
        let room = |width: f64| (width * width / 4.0 + self.pitch * self.pitch / 2.0).sqrt();
        let rooms: Vec<f64> = self.widths.iter().map(|width| room(*width)).collect();
        let via = self.rules.via_size / 2.0;
        let widest = rooms.iter().copied().fold(via, f64::max);
        for area in &board.keepouts {
            for (node, off) in self.near(&area.polygon, widest) {
                for (class, _) in rooms.iter().enumerate().filter(|(_, room)| area.tracks && off < **room) {
                    for layer in (0..self.layers.len()).filter(|layer| area.on(self.layers[*layer])) {
                        self.fixed[class][node + layer * nodes] = TAKEN;
                    }
                }
                if area.vias && off < via {
                    self.fixed_vias.iter_mut().for_each(|fixed| fixed[node] = TAKEN);
                }
            }
        }
    }

    /// Keeps tracks off the inner layers but the first `depth`. What a net
    /// has there, such as its plane, it still reaches.
    fn close(&mut self, depth: usize) {
        let nodes = self.nodes();
        for (layer, kind) in self.layers.iter().enumerate() {
            if !matches!(kind, Layer::Inner(number) if usize::from(*number) > depth) {
                continue;
            }
            for fixed in &mut self.fixed {
                let free = fixed[layer * nodes..][..nodes].iter_mut().filter(|node| **node == FREE);
                free.for_each(|node| *node = TAKEN);
            }
        }
    }

    /// What a track costs at a node, for its length.
    fn price(&self, node: usize, layer: usize) -> f32 {
        match self.over.get(node) {
            Some((net, _)) if *net != 0 => ON_PLANE,
            _ => self.price[layer],
        }
    }

    fn find_necks(&mut self) {
        for index in 0..self.nets.len() {
            let net = &self.nets[index];
            if net.narrow == net.wide && net.local.is_empty() && net.on.is_empty() {
                continue;
            }
            let mut necks = vec![false; self.nodes()];
            for goal in net.goals.iter().filter(|goal| goal.track.is_none()) {
                let reach = NECK + goal.size / 2.0;
                for node in self.around(goal.centre, goal.centre, reach) {
                    let at = self.position(node);
                    let near = (at[0] - goal.centre[0]).hypot(at[1] - goal.centre[1]) < reach;
                    necks[node as usize] |= near;
                }
            }
            self.nets[index].necks = necks;
        }
    }

    /// Finds the nodes from which each pad is reached.
    fn find_goal_nodes(&mut self, board: &Board) {
        for index in 0..self.nets.len() {
            let pads: Vec<(&Pad, [f64; 2], usize)> = pad_groups(board, self.nets[index].net);
            for (goal, (pad, centre, _)) in pads.into_iter().enumerate() {
                let reach = pad.reach();
                let mut found = Vec::new();
                for within in [0.0, self.pitch] {
                    for node in self.around(centre, centre, reach + within) {
                        let at = self.position(node);
                        if line_to_pad(at, at, pad, centre) > within {
                            continue;
                        }
                        let distance = (at[0] - centre[0]).hypot(at[1] - centre[1]) as f32;
                        for layer in 0..self.layers.len() {
                            if !pad_on(pad, self.layers[layer]) {
                                continue;
                            }
                            let node = node + (layer * self.nodes()) as u32;
                            if self.class(&self.nets[index], node).is_some() {
                                found.push((node, distance));
                            }
                        }
                    }
                    if !found.is_empty() {
                        break;
                    }
                }
                self.nets[index].goals[goal].nodes = found;
            }
            for goal in 0..self.nets[index].goals.len() {
                let Goal { centre, size, track, .. } = self.nets[index].goals[goal];
                let Some(on) = track else { continue };
                let within = (size / 2.0).max(0.75 * self.pitch);
                let mut found = Vec::new();
                for node in self.around(centre, centre, within) {
                    let at = self.position(node);
                    let distance = (at[0] - centre[0]).hypot(at[1] - centre[1]);
                    if distance > within {
                        continue;
                    }
                    for layer in 0..self.layers.len() {
                        let node = node + (layer * self.nodes()) as u32;
                        if on.is_none_or(|on| on == self.layers[layer])
                            && self.class(&self.nets[index], node).is_some()
                        {
                            found.push((node, distance as f32));
                        }
                    }
                }
                self.nets[index].goals[goal].nodes = found;
            }
        }
    }

    /// The class of the width a net is to have at a node.
    fn wide(&self, net: &Net, node: u32) -> usize {
        let node = node as usize;
        let local = net.local.get(node).copied().filter(|class| *class != USUAL);
        local.or_else(|| net.on.get(node / self.nodes()).copied().flatten()).unwrap_or(net.wide)
    }

    /// The class of width a net's track has at a node; `None` where it
    /// cannot be.
    fn class(&self, net: &Net, node: u32) -> Option<usize> {
        if net.on.get(node as usize / self.nodes()).is_some_and(Option::is_none) {
            return None;
        }
        let wide = self.wide(net, node);
        if open(self.fixed[wide][node as usize], net.net) {
            return Some(wide);
        }
        if net.narrow == wide || !open(self.fixed[net.narrow][node as usize], net.net) {
            return None;
        }
        net.necks[node as usize % self.nodes()].then_some(net.narrow)
    }

    // ---------------------------------------------------------- the search

    /// Where another via of a net would be too near to those it has.
    fn near_holes(&self, index: usize) -> Vec<u32> {
        let (nodes, apart) = (self.nodes() as u32, self.rules.via_drill + HOLES);
        let steps = self.nets[index].paths.iter().flat_map(|path| path.nodes.windows(2));
        let drilled = steps.filter(|two| two[0] / nodes != two[1] / nodes);
        let near = drilled.flat_map(|two| {
            let hole = self.position(two[0]);
            let far = move |at: [f64; 2]| (hole[0] - at[0]).hypot(hole[1] - at[1]) >= apart;
            self.around(hole, hole, apart).filter(move |node| !far(self.position(*node)))
        });
        near.collect()
    }

    /// The cheapest way for a net to do `task`.
    fn search(&mut self, index: usize, task: &Task, others: Others) -> Option<(Vec<u32>, usize)> {
        self.now += 1;
        self.queue.clear();
        let nodes = self.nodes();
        let ahead = Ahead::new(self, index, task, others);
        let holes = self.near_holes(index);
        holes.iter().for_each(|node| self.seen[*node as usize].hole = true);
        task.targets.keys().for_each(|node| self.seen[*node as usize].end = true);
        for &(node, cost) in &task.sources {
            let seen = &mut self.seen[node as usize];
            if seen.stamp != self.now || cost < seen.cost {
                (seen.stamp, seen.cost) = (self.now, cost);
                (seen.parent, seen.step) = (node, NO_STEP);
                let total = cost + ahead.from(self, node);
                self.queue.push(Open { total, cost, node });
            }
        }
        // The best end found: what it costs, its node and its goal.
        let mut end: Option<(f32, u32, usize)> = None;
        while let Some(Open { total, cost, node }) = self.queue.pop() {
            if end.is_some_and(|end| end.0 <= total) {
                break;
            }
            let at = node as usize;
            let Seen { cost: least, step: came, end: may_end, .. } = self.seen[at];
            if cost > least {
                continue;
            }
            self.work += 1;
            let (layer, flat) = (at / nodes, at % nodes);
            let ends = may_end.then(|| task.targets.get(&node)).flatten();
            for &(goal, extra) in ends.into_iter().flatten() {
                if end.is_none_or(|end| cost + extra < end.0) {
                    end = Some((cost + extra, node, goal));
                }
            }
            if task.plane
                && self.over[at] == (self.nets[index].net as u32, true)
                && end.is_none_or(|end| cost < end.0)
            {
                end = Some((cost, node, NO_GOAL));
            }
            let (x, y) = ((flat % self.across) as i32, (flat / self.across) as i32);
            let reach = |router: &mut Self, next: usize, cost: f32, step: u8| {
                let seen = &mut router.seen[next];
                if seen.stamp != router.now || cost < seen.cost {
                    (seen.stamp, seen.cost) = (router.now, cost);
                    (seen.parent, seen.step) = (node, step);
                    let total = cost + ahead.from(router, next as u32);
                    router.queue.push(Open { total, cost, node: next as u32 });
                }
            };
            for (step, (dx, dy)) in STEPS.iter().enumerate() {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= self.across as i32 || ny >= self.down as i32 {
                    continue;
                }
                let turn = match came {
                    NO_STEP => 0,
                    came => {
                        let turn = (step as i32 - i32::from(came)).rem_euclid(8);
                        turn.min(8 - turn) as usize
                    }
                };
                let next = ny as usize * self.across + nx as usize + layer * nodes;
                let Some(class) = self.class(&self.nets[index], next as u32) else { continue };
                let used = f32::from(self.used[class][next]);
                let dearer = match others {
                    Others::Block if used > 0.0 => continue,
                    Others::Block => 1.0,
                    Others::Cost(cost) => (1.0 + self.history[next]) * (1.0 + cost * used),
                };
                let mut length = self.pitch as f32 * self.price(next, layer);
                if step % 2 == 1 {
                    length *= std::f32::consts::SQRT_2;
                }
                if class != self.wide(&self.nets[index], next as u32) {
                    length *= NARROW;
                }
                reach(self, next, cost + length * dearer + TURNS[turn], step as u8);
            }
            // Through the board to another layer.
            let net = &self.nets[index];
            if !open(self.fixed_vias[net.via][flat], net.net) || self.on_pad[flat] || self.seen[flat].hole {
                continue;
            }
            let used = f32::from(self.used_vias[net.via][flat]);
            for other in (0..self.layers.len()).filter(|other| *other != layer) {
                let next = flat + other * nodes;
                let Some(class) = self.class(&self.nets[index], next as u32) else { continue };
                // The track that goes on from there may be wider than the via.
                let used = used.max(f32::from(self.used[class][next]));
                let dearer = match others {
                    Others::Block if used > 0.0 => continue,
                    Others::Block => 1.0,
                    Others::Cost(cost) => (1.0 + self.history[next]) * (1.0 + cost * used),
                };
                reach(self, next, cost + VIA_COST * dearer, NO_STEP);
            }
        }

        task.targets.keys().for_each(|node| self.seen[*node as usize].end = false);
        holes.iter().for_each(|node| self.seen[*node as usize].hole = false);
        let (_, mut node, goal) = end?;
        let mut path = vec![node];
        while self.seen[node as usize].parent != node {
            node = self.seen[node as usize].parent;
            path.push(node);
        }
        path.reverse();
        Some((path, goal))
    }

    /// Joins each group of pads of a net with a plane to that.
    fn route_to_plane(&mut self, index: usize, others: Others) {
        let net = &self.nets[index];
        let joined = |group: usize| net.goals.iter().any(|g| g.group == group && g.on_plane);
        let mut groups: Vec<usize> = net.goals.iter().map(|goal| goal.group).collect();
        groups.sort_unstable();
        groups.dedup();
        groups.retain(|group| !joined(*group));
        let mut missing = 0;
        for group in groups {
            let sources = self.goal_nodes(index, group);
            let mut task = Task { plane: true, ..Task::default() };
            task.sources = sources;
            for node in self.nets[index].paths.iter().flat_map(|path| &path.nodes) {
                task.targets.entry(*node).or_default().push((NO_GOAL, 0.0));
            }
            let Some((nodes, _)) = self.search(index, &task, others) else {
                missing += 1;
                continue;
            };
            let net = &self.nets[index];
            let start = net.goals.iter().position(|goal| {
                goal.group == group && goal.nodes.iter().any(|node| node.0 == nodes[0])
            });
            self.nets[index].paths.push(Path { nodes, ends: [start, None] });
        }
        self.nets[index].missing = missing;
    }

    /// Routes one net, whose copper is not on the board.
    fn route(&mut self, index: usize, others: Others) {
        let net = &mut self.nets[index];
        net.paths.clear();
        if !net.planes.is_empty() {
            return self.route_to_plane(index, others);
        }
        let first = net.islands.is_empty();
        let islands = match others {
            Others::Cost(_) if !first => net.islands.clone(),
            _ => {
                let mut groups: Vec<usize> = net.goals.iter().map(|goal| goal.group).collect();
                groups.sort_unstable();
                groups.dedup();
                vec![groups]
            }
        };
        let mut found: Vec<Vec<usize>> = Vec::new();
        for mut left in islands {
            while !left.is_empty() {
                let mut tree = vec![left.remove(0)];
                let mut sources = self.goal_nodes(index, tree[0]);
                while !left.is_empty() {
                    let mut task = Task { sources: sources.clone(), ..Task::default() };
                    for (number, goal) in self.nets[index].goals.iter().enumerate() {
                        for (node, extra) in goal.nodes.iter().filter(|_| left.contains(&goal.group)) {
                            task.targets.entry(*node).or_default().push((number, *extra));
                        }
                    }
                    let Some((nodes, goal)) = self.search(index, &task, others) else {
                        break;
                    };
                    // It begins at a pad or on a track there already is.
                    let net = &self.nets[index];
                    let on_track = net.paths.iter().any(|path| path.nodes.contains(&nodes[0]));
                    let start = (0..net.goals.len()).filter(|_| !on_track).find(|goal| {
                        let goal = &net.goals[*goal];
                        tree.contains(&goal.group) && goal.nodes.iter().any(|n| n.0 == nodes[0])
                    });
                    let group = net.goals[goal].group;
                    tree.push(group);
                    left.retain(|other| *other != group);
                    sources.extend(self.goal_nodes(index, group));
                    sources.extend(nodes.iter().map(|node| (*node, 0.0)));
                    self.nets[index].paths.push(Path { nodes, ends: [start, Some(goal)] });
                }
                found.push(tree);
            }
        }
        let net = &mut self.nets[index];
        net.missing = found.len().saturating_sub(1);
        if first && matches!(others, Others::Cost(_)) {
            net.islands = found;
        }
    }

    fn goal_nodes(&self, index: usize, group: usize) -> Vec<(u32, f32)> {
        let goals = self.nets[index].goals.iter().filter(|goal| goal.group == group);
        goals.flat_map(|goal| goal.nodes.iter().copied()).collect()
    }

    // ---------------------------------------------------------- the copper

    /// The tracks and vias of a net, each straight run as one.
    fn pieces(&self, net: &Net) -> Vec<Piece> {
        let nodes = self.nodes() as u32;
        let width = |node: u32| self.widths[self.class(net, node).unwrap_or(net.narrow)];
        let mut pieces: Vec<Piece> = Vec::new();
        for path in &net.paths {
            let ends = [(path.ends[0], path.nodes[0]), (path.ends[1], path.nodes[path.nodes.len() - 1])];
            // From where it stops on a pad to the pad's centre.
            for (goal, node) in ends {
                let Some(goal) = goal.map(|goal| &net.goals[goal]) else { continue };
                let at = self.position(node);
                if (at[0] - goal.centre[0]).hypot(at[1] - goal.centre[1]) > 1e-6 {
                    pieces.push(Piece {
                        from: at,
                        to: goal.centre,
                        width: width(node).min(goal.size),
                        layer: Some((node / nodes) as usize),
                    });
                }
            }
            // A piece ends where another distance is to be kept.
            let tight = |node: u32| self.tight.get(node as usize).map_or(0, |tight| tight.to_bits());
            let mut last: Option<(i64, f64, [u32; 2])> = None;
            for two in path.nodes.windows(2) {
                let (from, to) = (self.position(two[0]), self.position(two[1]));
                if two[0] / nodes != two[1] / nodes {
                    pieces.push(Piece { from, to, width: self.rules.via_size, layer: None });
                    last = None;
                    continue;
                }
                let run = (i64::from(two[1]) - i64::from(two[0]), width(two[0]).min(width(two[1])), [two[0], two[1]].map(tight));
                match pieces.last_mut() {
                    Some(piece) if last == Some(run) => piece.to = to,
                    _ => {
                        let layer = Some((two[0] / nodes) as usize);
                        pieces.push(Piece { from, to, width: run.1, layer });
                    }
                }
                last = Some(run);
            }
        }
        pieces
    }

    /// Puts a net's copper on the board.
    fn lay(&mut self, index: usize) {
        let pieces = self.pieces(&self.nets[index]);
        let own = self.nets[index].space;
        let nodes = self.nodes();
        let mut cover = Vec::new();
        let most = self.spaces.iter().copied().chain(self.tight.iter().map(|tight| f64::from(*tight)));
        let most = most.fold(own, f64::max);
        for class in 0..self.widths.len() + self.via_spaces.len() {
            // Vias come after the widths.
            let width = self.widths.get(class).copied();
            let space = width.map_or_else(|| self.via_spaces[class - self.widths.len()], |_| self.spaces[class]);
            let wide = width.unwrap_or(self.rules.via_size);
            let usual = self.room(wide, space.max(own));
            self.now += 1;
            let mut covered = Vec::new();
            for piece in &pieces {
                let farthest = if self.tight.is_empty() { usual } else { self.room(wide, most) } + piece.width / 2.0;
                for node in self.around(piece.from, piece.to, farthest) {
                    let off = to_line(self.position(node), piece.from, piece.to) - piece.width / 2.0 + 1e-9;
                    let layers = match piece.layer {
                        Some(layer) if width.is_some() => layer..layer + 1,
                        None if width.is_some() => 0..self.layers.len(),
                        _ => 0..1,
                    };
                    for layer in layers {
                        let node = node as usize + layer * nodes;
                        let room = match (self.tight.is_empty(), width) {
                            (true, _) => usual,
                            (_, Some(_)) => self.room(wide, self.space(node, space, own)),
                            (_, None) => self.room(wide, self.via_space(node, space, own)),
                        };
                        if off < room && self.seen[node].stamp != self.now {
                            self.seen[node].stamp = self.now;
                            covered.push(node as u32);
                        }
                    }
                }
            }
            let widths = self.widths.len();
            let used = if class < widths { &mut self.used[class] } else { &mut self.used_vias[class - widths] };
            for node in &covered {
                used[*node as usize] = used[*node as usize].saturating_add(1);
            }
            cover.push(covered);
        }
        self.nets[index].cover = cover;
    }

    /// Takes a net's copper off the board.
    fn lift(&mut self, index: usize) {
        for (class, covered) in std::mem::take(&mut self.nets[index].cover).iter().enumerate() {
            let widths = self.widths.len();
            let used = if class < widths { &mut self.used[class] } else { &mut self.used_vias[class - widths] };
            for node in covered {
                used[*node as usize] = used[*node as usize].saturating_sub(1);
            }
        }
    }

    /// The nodes of a net's tracks and vias that are too near to another's.
    fn conflicts(&self, index: usize) -> Vec<u32> {
        let (net, nodes) = (&self.nets[index], self.nodes());
        let mut found = Vec::new();
        for path in &net.paths {
            for (i, &node) in path.nodes.iter().enumerate() {
                let class = self.class(net, node).unwrap_or(net.narrow);
                let next = path.nodes.get(i + 1);
                let via = next.is_some_and(|next| *next as usize / nodes != node as usize / nodes);
                if self.used[class][node as usize] > 1
                    || via && self.used_vias[net.via][node as usize % nodes] > 1
                {
                    found.push(node);
                }
            }
        }
        found
    }

    // --------------------------------------------------------------- rounds

    fn run(&mut self, stop: &AtomicBool) -> Option<Routed> {
        let stopped = || stop.load(std::sync::atomic::Ordering::Relaxed);
        // Short nets have the least choice.
        let span = |net: &Net| {
            let side = |axis: usize| {
                let on = net.goals.iter().map(|goal| goal.centre[axis]);
                on.clone().fold(f64::NEG_INFINITY, f64::max) - on.fold(f64::INFINITY, f64::min)
            };
            if net.goals.is_empty() { 0.0 } else { side(0) + side(1) }
        };
        self.nets.sort_by(|a, b| span(a).total_cmp(&span(b)));

        let mut pressure = 0.5;
        let (mut fewest, mut since) = (usize::MAX, 0);
        for round in 0..ROUNDS {
            for index in 0..self.nets.len() {
                if stopped() {
                    return None;
                }
                if round == 0 || !self.conflicts(index).is_empty() {
                    self.lift(index);
                    self.route(index, Others::Cost(pressure));
                    self.lay(index);
                }
            }
            let conflicts: Vec<u32> =
                (0..self.nets.len()).flat_map(|index| self.conflicts(index)).collect();
            for node in &conflicts {
                self.history[*node as usize] += 0.4;
            }
            since += 1;
            let progress = match self.last {
                true => conflicts.len() < fewest,
                false => conflicts.len() * 10 <= fewest.saturating_mul(9),
            };
            if progress {
                (fewest, since) = (conflicts.len(), 0);
            }
            if conflicts.is_empty() || since > (if self.last { PATIENCE } else { COARSE }) || self.work > self.budget {
                break;
            }
            pressure = (pressure * 1.5_f32).min(100.0);
        }

        // From here on nothing overlaps. The nets most in the way go first.
        let mut lifted = Vec::new();
        while let Some((_, index)) = (0..self.nets.len())
            .map(|index| (self.conflicts(index).len(), index))
            .filter(|conflicts| conflicts.0 > 0)
            .max()
        {
            self.lift(index);
            self.nets[index].paths.clear();
            lifted.push(index);
        }
        for index in lifted.into_iter().rev() {
            self.route(index, Others::Block);
            self.lay(index);
        }
        // Without the pressure there may be shorter ways, and room for what
        // was left.
        for _ in 0..2 {
            for index in 0..self.nets.len() {
                if stopped() {
                    return None;
                }
                self.lift(index);
                let before = (self.nets[index].paths.clone(), self.nets[index].missing);
                self.route(index, Others::Block);
                if self.nets[index].missing > before.1 {
                    (self.nets[index].paths, self.nets[index].missing) = before;
                }
                self.lay(index);
            }
        }
        Some(self.result())
    }

    fn result(&self) -> Routed {
        let mut routed = Routed::default();
        let round = |at: [f64; 2]| at.map(|value| (value * 1e5).round() / 1e5);
        for net in &self.nets {
            for piece in self.pieces(net) {
                let (start, end) = (round(piece.from), round(piece.to));
                match piece.layer {
                    Some(layer) => routed.segments.push(Segment {
                        start,
                        end,
                        width: piece.width,
                        layer: self.layers[layer],
                        net: net.net,
                    }),
                    None => routed.vias.push(Via {
                        at: start,
                        size: self.rules.via_size,
                        drill: self.rules.via_drill,
                        layers: vec![Layer::Fcu, Layer::Bcu],
                        net: net.net,
                    }),
                }
            }
            if net.missing > 0 {
                routed.unrouted.push((net.net, net.missing));
            }
        }
        routed
    }
}

/// The least a way to the goals can still cost.
struct Ahead {
    /// Boxes around the goals, in nodes; none when that says nothing.
    boxes: Vec<[i32; 4]>,
    /// For many boxes, the steps to the nearest from each square of
    /// [`SQUARE`] nodes, so that not all are looked at each time.
    squares: Vec<f32>,
    /// What a step counts.
    scale: f32,
}

/// The nodes along the side of a square, and the boxes it takes to use them.
const SQUARE: usize = 8;
const MANY: usize = 4;

/// The steps between two boxes.
fn between(a: &[i32; 4], b: &[i32; 4]) -> f32 {
    let dx = (b[0] - a[2]).max(a[0] - b[2]).max(0) as f32;
    let dy = (b[1] - a[3]).max(a[1] - b[3]).max(0) as f32;
    dx.max(dy) + (std::f32::consts::SQRT_2 - 1.0) * dx.min(dy)
}

impl Ahead {
    fn new(router: &Router, index: usize, task: &Task, others: Others) -> Self {
        let eager = match others {
            Others::Block => 1.0,
            Others::Cost(_) => EAGER,
        };
        let scale = eager * router.pitch as f32;
        let mut goals: BTreeMap<usize, [i32; 4]> = BTreeMap::new();
        for (node, targets) in &task.targets {
            let node = *node as usize % router.nodes();
            let (x, y) = ((node % router.across) as i32, (node / router.across) as i32);
            for (goal, ..) in targets {
                let b = goals.entry(*goal).or_insert([x, y, x, y]);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        let mut boxes: Vec<[i32; 4]> = goals.into_values().collect();
        if task.plane {
            boxes.extend(&router.nets[index].regions);
        }
        let mut squares = Vec::new();
        if boxes.len() > MANY {
            let side = SQUARE as i32;
            for y in 0..router.down.div_ceil(SQUARE) as i32 {
                for x in 0..router.across.div_ceil(SQUARE) as i32 {
                    let (x, y) = (x * side, y * side);
                    let square = [x, y, x + side - 1, y + side - 1];
                    let steps = boxes.iter().map(|b| between(&square, b));
                    squares.push(steps.fold(f32::INFINITY, f32::min));
                }
            }
        }
        Self { boxes, squares, scale }
    }

    fn from(&self, router: &Router, node: u32) -> f32 {
        let node = node as usize % router.nodes();
        let (x, y) = (node % router.across, node / router.across);
        if !self.squares.is_empty() {
            let across = router.across.div_ceil(SQUARE);
            return self.squares[y / SQUARE * across + x / SQUARE] * self.scale;
        }
        if self.boxes.is_empty() {
            return 0.0;
        }
        let here = [x as i32, y as i32, x as i32, y as i32];
        let steps = self.boxes.iter().map(|b| between(&here, b));
        steps.fold(f32::INFINITY, f32::min) * self.scale
    }
}
