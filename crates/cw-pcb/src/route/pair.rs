//! Differential pairs: two tracks side by side all the way.
//!
//! The pair is routed as one track as wide as both, along its middle. Near
//! the pads it begins and ends at a *gate*: a place and a direction from
//! which each track has a clear straight way to its pad. Which track is on
//! the left is settled before the search, so the two never have to cross.

use std::collections::{BinaryHeap, HashMap};
use std::sync::atomic::AtomicBool;

use super::tune::Room;
use super::{Ahead, Open, Others, Pair, Plan, Router, Rules, STEPS, TURNS, Task, VIA_COST};
use crate::board::{Board, Layer, Pad, Segment, Via};
use crate::drc::pad_on;
use crate::geometry::between_lines;

/// How far from the middle of its pads, beyond them, a gate may be.
const GATE: f64 = 2.5;
/// How far apart two pads of a pair may be to begin at together.
const FARTHEST: f64 = 6.0;
/// What a millimetre costs where the tracks are not side by side, and one
/// that only one of them has.
const APART: f64 = 1.5;
const UNEVEN: f64 = 3.0;
/// How much dearer than the cheapest a way may be, at most.
const LEAN: f32 = 1.25;

type Point = [f64; 2];

/// A pair as it was routed.
pub(super) struct Lane {
    pub links: Vec<Link>,
    /// Whether that is all of it.
    pub whole: bool,
}

/// A stretch from two pads to two others.
#[derive(Clone)]
pub(super) struct Link {
    /// The corners of its middle, from gate to gate.
    pub centre: Vec<(Point, Layer)>,
    /// 1 when the first net is on the left of the way, -1 when not.
    side: f64,
    /// The pads of the two nets at both ends.
    pads: [[Point; 2]; 2],
}

/// Two pads next to each other, one of each net.
struct Ends<'a> {
    pads: [(&'a Pad, Point); 2],
    /// The parts that these are on, by number.
    parts: [usize; 2],
}

impl Ends<'_> {
    fn middle(&self) -> Point {
        let [a, b] = [self.pads[0].1, self.pads[1].1];
        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
    }
}

/// How far the middle of each track, and of each via, is from the middle of
/// the pair.
fn offsets(pair: &Pair, rules: &Rules) -> (f64, f64) {
    let track = (pair.width + pair.gap) / 2.0;
    let least = (rules.via_size + rules.clearance).max(rules.via_drill + super::HOLES);
    (track, track.max(least / 2.0))
}

/// The direction to the left of one.
fn left(step: Point) -> Point {
    [-step[1], step[0]]
}

fn towards(from: Point, to: Point) -> Point {
    let run = [to[0] - from[0], to[1] - from[1]];
    let length = run[0].hypot(run[1]).max(1e-12);
    [run[0] / length, run[1] / length]
}

fn shifted(at: Point, by: Point, distance: f64) -> Point {
    [at[0] + by[0] * distance, at[1] + by[1] * distance]
}

/// A line of corners moved to its left by `off`.
fn beside(points: &[Point], off: f64) -> Vec<Point> {
    let ways: Vec<Point> = points.windows(2).map(|two| towards(two[0], two[1])).collect();
    (0..points.len())
        .map(|i| {
            let (a, b) = (ways[i.saturating_sub(1)], ways[i.min(ways.len() - 1)]);
            // To where the two moved lines meet.
            let (a, b) = (left(a), left(b));
            let both = 1.0 + a[0] * b[0] + a[1] * b[1];
            shifted(points[i], [a[0] + b[0], a[1] + b[1]], off / both)
        })
        .collect()
}

impl Link {
    /// The tracks and vias of both nets.
    pub fn copper(&self, pair: &Pair, rules: &Rules) -> (Vec<Segment>, Vec<Via>) {
        let (track, via) = offsets(pair, rules);
        let (mut segments, mut vias) = (Vec::new(), Vec::new());
        let runs: Vec<&[(Point, Layer)]> = self.centre.chunk_by(|a, b| a.1 == b.1).collect();
        for (which, net) in pair.nets.into_iter().enumerate() {
            let side = if which == 0 { self.side } else { -self.side };
            for (number, run) in runs.iter().enumerate() {
                let middle: Vec<Point> = run.iter().map(|corner| corner.0).collect();
                let mut points = beside(&middle, side * track);
                let last = middle.len() - 1;
                let flare = via - track;
                // Next to a via the tracks part, to make room for it.
                if number + 1 < runs.len() {
                    let way = towards(middle[last - 1], middle[last]);
                    let hole = shifted(middle[last], left(way), side * via);
                    points[last] = shifted(points[last], way, -flare);
                    points.push(hole);
                    vias.push(Via {
                        at: round(hole),
                        size: rules.via_size,
                        drill: rules.via_drill,
                        layers: vec![Layer::Fcu, Layer::Bcu],
                        net,
                    });
                } else {
                    points.push(self.pads[1][which]);
                }
                if number > 0 {
                    let way = towards(middle[0], middle[1]);
                    let hole = shifted(middle[0], left(way), side * via);
                    points[0] = shifted(points[0], way, flare);
                    points.insert(0, hole);
                } else {
                    points.insert(0, self.pads[0][which]);
                }
                let points: Vec<Point> = points.into_iter().map(round).collect();
                segments.extend(points.windows(2).filter(|two| two[0] != two[1]).map(|two| {
                    Segment { start: two[0], end: two[1], width: pair.width, layer: run[0].1, net }
                }));
            }
        }
        (segments, vias)
    }
}

fn round(at: Point) -> Point {
    // To the nanometre, as KiCad does.
    at.map(|value| (value * 1e6).round() / 1e6)
}

/// Routes a pair and puts it on the board.
pub(super) fn route(
    board: &mut Board,
    pair: &Pair,
    rules: &Rules,
    stop: &AtomicBool,
) -> Option<Lane> {
    let before = board.clone();
    let ends = ends(&before, pair.nets);
    // A pad without a partner is a short join, if its part has others.
    let known = |part: usize| ends.iter().any(|ends| ends.parts.contains(&part));
    let mut parts = before.footprints.iter().enumerate();
    let whole = parts.all(|(part, footprint)| {
        known(part) || footprint.pads.iter().all(|pad| !pair.nets.contains(&pad.net))
    });
    let mut lane = Lane { links: Vec::new(), whole };

    // The nearest first, until all hang together. What is on one part counts
    // as joined, and is left to single tracks: side by side the two would go
    // around the part, and a USB-C connector has them twice, in turns.
    let mut group: Vec<usize> = (0..ends.len()).collect();
    let mut ways: Vec<(f64, usize, usize)> = Vec::new();
    for i in 0..ends.len() {
        for j in 0..i {
            let (a, b) = (ends[i].middle(), ends[j].middle());
            if ends[i].parts == ends[j].parts {
                let (old, new) = (group[i], group[j]);
                group.iter_mut().filter(|group| **group == old).for_each(|group| *group = new);
                continue;
            }
            ways.push(((a[0] - b[0]).hypot(a[1] - b[1]), j, i));
        }
    }
    ways.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, from, to) in ways {
        if group[from] == group[to] {
            continue;
        }
        if stop.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let ways = super::depths(board).flat_map(|depth| [(depth, 0.1), (depth, 0.05)]);
        let link = { ways }
            .find_map(|(depth, pitch)| connect(board, pair, rules, [&ends[from], &ends[to]], pitch, depth));
        let Some(link) = link else { continue };
        let (segments, vias) = link.copper(pair, rules);
        board.segments.extend(segments);
        board.vias.extend(vias);
        lane.links.push(link);
        let (old, new) = (group[to], group[from]);
        group.iter_mut().filter(|group| **group == old).for_each(|group| *group = new);
    }
    lane.whole &= !ends.is_empty() && group.iter().all(|one| *one == group[0]);
    Some(lane)
}

/// The pads of the two nets, each with the nearest of the other, where that
/// is near enough.
fn ends(board: &Board, nets: [usize; 2]) -> Vec<Ends<'_>> {
    let of = |net: usize| -> Vec<(&Pad, Point, usize)> {
        let parts = board.footprints.iter().enumerate();
        let pads = parts.flat_map(|(part, footprint)| {
            let pads = footprint.pads.iter().filter(move |pad| pad.net == net);
            pads.map(move |pad| (pad, footprint.pad_centre(pad), part))
        });
        pads.collect()
    };
    let (first, mut second) = (of(nets[0]), of(nets[1]));
    let mut ends = Vec::new();
    let off = |a: Point, b: Point| (a[0] - b[0]).hypot(a[1] - b[1]);
    for pad in first {
        let nearest = (0..second.len())
            .min_by(|a, b| off(pad.1, second[*a].1).total_cmp(&off(pad.1, second[*b].1)));
        if let Some(nearest) = nearest.filter(|near| off(pad.1, second[*near].1) <= FARTHEST) {
            let other = second.remove(nearest);
            ends.push(Ends { pads: [(pad.0, pad.1), (other.0, other.1)], parts: [pad.2, other.2] });
        }
    }
    ends
}

/// A gate: the node, the direction away from the pads, which side the first
/// net is on in that direction, and what the way to the pads costs.
struct Gate {
    node: u32,
    out: usize,
    side: f64,
    cost: f32,
}

fn connect(
    board: &Board,
    pair: &Pair,
    rules: &Rules,
    ends: [&Ends; 2],
    pitch: f64,
    depth: usize,
) -> Option<Link> {
    let (track, via) = offsets(pair, rules);
    let width = 2.0 * pair.width + pair.gap;
    // For the search the two nets are one, and so are their vias.
    let mut merged = board.clone();
    let one = |net: &mut usize| {
        if *net == pair.nets[1] {
            *net = pair.nets[0];
        }
    };
    // Their pads are in the way like any other: each track has to be clear
    // of those of the other net, and only from the gates it goes to its own.
    for pad in merged.footprints.iter_mut().flat_map(|footprint| &mut footprint.pads) {
        if pair.nets.contains(&pad.net) {
            pad.net = 0;
        }
    }
    merged.segments.iter_mut().for_each(|segment| one(&mut segment.net));
    merged.vias.iter_mut().for_each(|via| one(&mut via.net));
    let wide = Rules { via_size: 2.0 * via + rules.via_size, ..rules.clone() };
    let wide = Plan { rules: wide, ..Plan::default() };
    let order = pair.order(pair.nets[0], width);
    let mut router = Router::new(&merged, &[order], &wide, pitch, false, depth)?;
    router.nets[0].narrow = router.nets[0].wide;

    let gates = ends.map(|ends| gates(&router, board, pair, rules, ends, track));
    // Between two bends the inner track must not vanish; next to a via
    // there has to be room for the tracks to part.
    let bend = (2.0 * track * 0.4143 / pitch).ceil() as usize + 1;
    let flare = (via - track + pair.width).max(rules.via_drill + super::HOLES);
    let straight = ((flare / pitch).ceil() as usize + 1).max(bend);
    let mut best: Option<(f64, Link)> = None;
    for side in [1.0, -1.0] {
        // At the other end it comes in against the direction out, where left
        // is right.
        let from = gates[0].iter().filter(|gate| gate.side == side);
        let to = gates[1].iter().filter(|gate| gate.side == -side);
        let Some(nodes) = way(&router, from, to, (bend, straight)) else { continue };
        let count = router.nodes();
        let spots: Vec<(Point, Layer)> = nodes
            .iter()
            .map(|node| (router.position(*node), router.layers[*node as usize / count]))
            .collect();
        let link = Link {
            centre: corners(&spots),
            side,
            pads: ends.map(|ends| ends.pads.map(|pad| pad.1)),
        };
        let (segments, vias) = link.copper(pair, rules);
        if !fits(board, pair, rules, &segments, &vias) {
            continue;
        }
        let size = |t: &Segment| (t.start[0] - t.end[0]).hypot(t.start[1] - t.end[1]);
        let cost = segments.iter().map(size).sum::<f64>() + 3.0 * vias.len() as f64;
        if best.as_ref().is_none_or(|best| cost < best.0) {
            best = Some((cost, link));
        }
    }
    best.map(|best| best.1)
}

/// How a pair got to a node.
struct Step {
    node: u32,
    /// The step before; the first is its own.
    from: u32,
    cost: f32,
    /// Its direction, and how many steps it has gone straight on.
    way: u8,
    run: i32,
}

/// The cheapest way from one of the gates `from` to one of `to`. All bends
/// are of 45°, with `bend` steps between two and `via` next to a via.
///
/// Whether a pair may bend depends on how it came, so a node is not done
/// with the first way to it: it is again when a later one has gone straight
/// for longer.
fn way<'g>(
    router: &Router,
    from: impl Iterator<Item = &'g Gate>,
    to: impl Iterator<Item = &'g Gate>,
    (bend, via): (usize, usize),
) -> Option<Vec<u32>> {
    let nodes = router.nodes();
    // The runs are kept in a byte; none this long is needed on any grid.
    let (bend, via) = (bend.min(120) as i32, via.min(120) as i32);
    let mut task = Task::default();
    let mut ends: HashMap<(u32, u8), f32> = HashMap::new();
    for gate in to {
        ends.insert((gate.node, ((gate.out + 4) % 8) as u8), gate.cost);
        task.targets.insert(gate.node, vec![(0, 0.0)]);
    }
    if ends.is_empty() {
        return None;
    }
    // Leaning a little to the goal saves looking at every way that is as
    // long.
    let mut ahead = Ahead::new(router, 0, &task, Others::Block);
    ahead.scale *= LEAN;
    let mut steps: Vec<Step> = Vec::new();
    let mut open: BinaryHeap<Open> = BinaryHeap::new();
    // The longest straight run a node was left with, for each direction, and
    // the cheapest that waits with the longest there is.
    let mut left = vec![i8::MIN; router.layers.len() * nodes * STEPS.len()];
    let mut waits: Vec<(f32, i8)> = vec![(f32::INFINITY, i8::MIN); left.len()];
    let mut add = |steps: &mut Vec<Step>, open: &mut BinaryHeap<Open>, step: Step| {
        let best = &mut waits[step.node as usize * STEPS.len() + usize::from(step.way)];
        if best.0 <= step.cost && i32::from(best.1) >= step.run {
            return;
        }
        if step.cost <= best.0 || step.run > i32::from(best.1) {
            *best = (step.cost, step.run as i8);
        }
        let total = step.cost + ahead.from(router, step.node);
        open.push(Open { total, cost: step.cost, node: steps.len() as u32 });
        steps.push(step);
    };
    for gate in from {
        let from = steps.len() as u32;
        let step = Step { node: gate.node, from, cost: gate.cost, way: gate.out as u8, run: 0 };
        add(&mut steps, &mut open, step);
    }
    let net = &router.nets[0];
    let mut end: Option<(f32, u32)> = None;
    while let Some(Open { total, cost, node: this }) = open.pop() {
        if end.is_some_and(|end| end.0 <= total) {
            break;
        }
        let Step { node, way, run, .. } = steps[this as usize];
        let seen = &mut left[node as usize * STEPS.len() + usize::from(way)];
        if run as i8 <= *seen {
            continue;
        }
        *seen = run as i8;
        if let Some(extra) = ends.get(&(node, way)).filter(|_| run >= bend)
            && end.is_none_or(|end| cost + extra < end.0)
        {
            end = Some((cost + extra, this));
        }
        let (layer, flat) = (node as usize / nodes, node as usize % nodes);
        let (x, y) = ((flat % router.across) as i32, (flat / router.across) as i32);
        for turn in [0, 1, 7] {
            if turn != 0 && run < bend {
                break;
            }
            let next_way = (way + turn) % 8;
            let (dx, dy) = STEPS[usize::from(next_way)];
            let (nx, ny) = (x + dx, y + dy);
            if nx < 0 || ny < 0 || nx >= router.across as i32 || ny >= router.down as i32 {
                continue;
            }
            let next = (ny as usize * router.across + nx as usize + layer * nodes) as u32;
            if router.class(net, next) != Some(net.wide) {
                continue;
            }
            let mut length = router.pitch as f32 * router.price(next as usize, layer);
            if next_way % 2 == 1 {
                length *= std::f32::consts::SQRT_2;
            }
            let run = if turn == 0 { (run + 1).min(via) } else { 1 };
            let cost = cost + length + TURNS[usize::from(turn.min(8 - turn))];
            add(&mut steps, &mut open, Step { node: next, from: this, cost, way: next_way, run });
        }
        if run < via || !super::open(router.fixed_vias[net.via][flat], net.net) || router.on_pad[flat] {
            continue;
        }
        for other in (0..router.layers.len()).filter(|other| *other != layer) {
            let next = (flat + other * nodes) as u32;
            if router.class(net, next) == Some(net.wide) {
                // After `via` more steps it may bend.
                let run = bend - via;
                let cost = cost + 2.0 * VIA_COST;
                add(&mut steps, &mut open, Step { node: next, from: this, cost, way, run });
            }
        }
    }
    let mut this = end?.1;
    let mut nodes = vec![steps[this as usize].node];
    while steps[this as usize].from != this {
        this = steps[this as usize].from;
        nodes.push(steps[this as usize].node);
    }
    nodes.reverse();
    Some(nodes)
}

/// Only the corners of a way.
fn corners(spots: &[(Point, Layer)]) -> Vec<(Point, Layer)> {
    let mut corners: Vec<(Point, Layer)> = Vec::new();
    for (i, spot) in spots.iter().enumerate() {
        let straight = i > 0 && i + 1 < spots.len() && {
            let (a, b) = (&spots[i - 1], &spots[i + 1]);
            let (before, after) = (towards(a.0, spot.0), towards(spot.0, b.0));
            a.1 == spot.1
                && b.1 == spot.1
                && (before[0] - after[0]).abs() + (before[1] - after[1]).abs() < 1e-6
        };
        if !straight {
            corners.push(*spot);
        }
    }
    corners
}

/// The gates of two pads.
fn gates(
    router: &Router,
    board: &Board,
    pair: &Pair,
    rules: &Rules,
    ends: &Ends,
    track: f64,
) -> Vec<Gate> {
    let middle = ends.middle();
    let [first, second] = ends.pads.map(|pad| pad.1);
    let reach = (first[0] - second[0]).hypot(first[1] - second[1]) / 2.0 + GATE;
    // Only what is near can be in the way.
    let mut near = board.clone();
    let box_of = |at: Point| (0..2).all(|i| (at[i] - middle[i]).abs() < 3.0 * reach + 5.0);
    near.footprints.iter_mut().for_each(|footprint| {
        let place = footprint.clone();
        footprint.pads.retain(|pad| box_of(place.pad_centre(pad)));
    });
    near.vias.retain(|via| box_of(via.at));
    let room = Room { board: &near };
    let nodes = router.nodes();
    let mut gates = Vec::new();
    for layer in 0..router.layers.len() {
        if !ends.pads.iter().all(|(pad, _)| pad_on(pad, router.layers[layer])) {
            continue;
        }
        for flat in router.around(middle, middle, reach) {
            // Every other one is enough.
            if (flat as usize % router.across + flat as usize / router.across) % 2 == 1 {
                continue;
            }
            let node = flat + (layer * nodes) as u32;
            if router.class(&router.nets[0], node).is_none() {
                continue;
            }
            let at = router.position(node);
            for (out, (dx, dy)) in STEPS.iter().enumerate() {
                let way = towards([0.0; 2], [f64::from(*dx), f64::from(*dy)]);
                let ahead = (at[0] - middle[0]) * way[0] + (at[1] - middle[1]) * way[1];
                if ahead < 0.0 {
                    continue;
                }
                // The first net is on the side its pad is.
                let to_left = left(way);
                let lean = (first[0] - second[0]) * to_left[0] + (first[1] - second[1]) * to_left[1];
                let side = if lean >= 0.0 { 1.0 } else { -1.0 };
                let starts = [side, -side].map(|side| shifted(at, to_left, side * track));
                let lines = [(first, starts[0]), (second, starts[1])];
                // Neither may turn back, and they must not meet.
                let onward = |line: &(Point, Point)| {
                    let run = towards(line.0, line.1);
                    let length = (line.0[0] - line.1[0]).hypot(line.0[1] - line.1[1]);
                    length < 1e-6 || run[0] * way[0] + run[1] * way[1] > 0.3
                };
                let gap = between_lines(lines[0], lines[1]) - pair.width;
                if !lines.iter().all(onward) || gap < pair.gap.min(rules.clearance) - 1e-6 {
                    continue;
                }
                let clear = |which: usize| {
                    let net = pair.nets[which];
                    let least = |other| board.clearance([net, other], lines[which], router.layers[layer], rules.clearance);
                    room.clear(
                        lines[which],
                        pair.width,
                        router.layers[layer],
                        &least,
                        &|track| track.net == net,
                        &|other| other == net,
                    )
                };
                if !clear(0) || !clear(1) {
                    continue;
                }
                let lengths = lines.map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]));
                let cost = APART * (lengths[0] + lengths[1]) / 2.0
                    + UNEVEN * (lengths[0] - lengths[1]).abs();
                gates.push(Gate { node, out, side, cost: cost as f32 });
            }
        }
    }
    gates
}

/// Whether the copper of a pair keeps the rules, each net from all others
/// and from the other of the pair.
fn fits(board: &Board, pair: &Pair, rules: &Rules, segments: &[Segment], vias: &[Via]) -> bool {
    let mut with = board.clone();
    with.segments.extend(segments.iter().cloned());
    with.vias.extend(vias.iter().cloned());
    let room = Room { board: &with };
    let own = |net: usize, line: (Point, Point), width: f64, layer: Layer| {
        let least = |other: usize| match pair.nets.contains(&other) {
            true => pair.gap.min(rules.clearance),
            false => board.clearance([net, other], line, layer, rules.clearance),
        };
        room.clear(line, width, layer, &least, &|track| track.net == net, &|other| other == net)
    };
    segments.iter().all(|t| own(t.net, (t.start, t.end), t.width, t.layer))
        && vias.iter().all(|via| {
            board.copper().into_iter().all(|layer| own(via.net, (via.at, via.at), via.size, layer))
        })
}
