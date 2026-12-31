//! Making tracks longer: meanders on their straight runs, where there is
//! room for them.

use super::pair::{Lane, Link};
use super::{EDGE, Match, Pair, Plan, Rules, extent};
use crate::geometry::{inside, sides};
use crate::board::{Board, Layer, Segment};
use crate::drc::pad_on;
use crate::geometry::{between_lines, line_to_pad};

/// How far a meander reaches out at most, in millimetres.
const REACH_OUT: f64 = 4.0;
/// How much the two tracks of a pair may differ.
pub(super) const SKEW: f64 = 0.1;

type Point = [f64; 2];

/// Whether copper is clear of what is on the board.
pub(super) struct Room<'a> {
    pub board: &'a Board,
}

impl Room<'_> {
    /// Whether a track is clear of all copper but the tracks and vias
    /// `ignored` says to leave out. `least` gives the distance to keep from
    /// a net.
    pub fn clear(
        &self,
        line: (Point, Point),
        width: f64,
        layer: Layer,
        least: &dyn Fn(usize) -> f64,
        ignored: &dyn Fn(&Segment) -> bool,
        pad_ignored: &dyn Fn(usize) -> bool,
    ) -> bool {
        let half = width / 2.0;
        // What rounding the corners to the nanometre can cost.
        let slack = 5e-6;
        let track = |t: &Segment| {
            t.layer != layer
                || ignored(t)
                || between_lines(line, (t.start, t.end)) - half - t.width / 2.0
                    >= least(t.net) - slack
        };
        self.board.keepouts.iter().all(|area| !area.bars_track(line, width, layer))
            && self.board.segments.iter().all(track)
            && self.board.vias.iter().all(|via| {
                !via.on(layer)
                    || pad_ignored(via.net)
                    || between_lines(line, (via.at, via.at)) - half - via.size / 2.0
                        >= least(via.net) - slack
            })
            && self.board.pads().all(|(footprint, pad)| {
                let centre = footprint.pad_centre(pad);
                !pad_on(pad, layer)
                    || pad_ignored(pad.net)
                    || line_to_pad(line.0, line.1, pad, centre) - half >= least(pad.net) - slack
            })
    }
}

/// The corners of a straight run from `a` to `b` with meanders that make it
/// longer by up to `need`, and by how much they do. `width` is that of the
/// copper and `space` what is kept between its turns.
fn meander(
    (a, b): (Point, Point),
    width: f64,
    space: f64,
    margin: f64,
    need: f64,
    clear: &dyn Fn(&[Point]) -> bool,
) -> (Vec<Point>, f64) {
    let run = [b[0] - a[0], b[1] - a[1]];
    let length = run[0].hypot(run[1]);
    let (mut points, mut gained) = (vec![a], 0.0);
    // The legs of a turn are three corners apart.
    let corner = (width + space) / 3.0;
    let along = [run[0] / length, run[1] / length];
    let place = |x: f64, y: f64| {
        [a[0] + along[0] * x - along[1] * y, a[1] + along[1] * x + along[0] * y]
    };
    // A low turn has only slanted legs; what it adds is less.
    let low = 2.0 * corner;
    let slant = 2.0 * (std::f64::consts::SQRT_2 - 1.0);
    let adds = |out: f64| match out <= low {
        true => slant * out,
        false => slant * low + 2.0 * (out - low),
    };
    let shape = |x: f64, out: f64, side: f64| -> Vec<Point> {
        let c = corner;
        let at: Vec<Point> = match out <= low {
            true => vec![[0.0, 0.0], [out, out], [out + c, out], [2.0 * out + c, 0.0]],
            false => vec![
                [0.0, 0.0],
                [c, c],
                [c, out - c],
                [2.0 * c, out],
                [3.0 * c, out],
                [4.0 * c, out - c],
                [4.0 * c, c],
                [5.0 * c, 0.0],
            ],
        };
        at.into_iter().map(|[dx, dy]| place(x + dx, side * dy)).collect()
    };
    let least = 0.4 * corner;
    let mut x = margin;
    while need - gained > slant * least && x + 5.0 * corner <= length - margin {
        let left = need - gained;
        let wanted = match left <= slant * low {
            true => left / slant,
            false => low + (left - slant * low) / 2.0,
        };
        let mut best: Option<(f64, f64)> = None;
        for side in [1.0, -1.0] {
            let mut out = wanted.min(REACH_OUT);
            while out >= least && !clear(&shape(x, out, side)) {
                out *= 0.8;
            }
            if out >= least && best.is_none_or(|best| out > best.0) {
                best = Some((out, side));
            }
        }
        match best {
            Some((out, side)) => {
                points.extend(shape(x, out, side));
                gained += adds(out);
                x += 6.0 * corner;
            }
            None => x += corner,
        }
    }
    points.push(b);
    points.dedup_by(|a, b| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-9);
    (points, gained)
}

pub(super) fn length(board: &Board, net: usize) -> f64 {
    let own = board.segments.iter().filter(|track| track.net == net);
    own.map(|t| (t.start[0] - t.end[0]).hypot(t.start[1] - t.end[1])).sum()
}

/// Whether a line of corners is where copper can be on `board`.
fn in_extent(board: &Board, bounds: Option<[Point; 2]>, points: &[Point], half: f64) -> bool {
    let Some([min, max]) = bounds else { return false };
    points.iter().all(|p| {
        (0..2).all(|i| p[i] - half >= min[i] && p[i] + half <= max[i])
            && (board.outline.is_empty() || inside(*p, &board.outline))
    }) && points.windows(2).all(|two| {
        sides(&board.outline).all(|side| between_lines((two[0], two[1]), side) >= EDGE + half - 1e-9)
    })
}

/// Makes the tracks of `net` longer by `need`; those the board had `before`
/// stay. `partner` is the other net of a pair, and what is kept from it.
fn lengthen(
    board: &mut Board,
    before: &Board,
    net: usize,
    mut need: f64,
    rules: &Rules,
    partner: Option<(usize, f64)>,
) {
    let size = |t: &Segment| (t.start[0] - t.end[0]).hypot(t.start[1] - t.end[1]);
    let mut runs: Vec<Segment> =
        board.segments[before.segments.len()..].iter().filter(|t| t.net == net).cloned().collect();
    runs.sort_by(|a, b| size(b).total_cmp(&size(a)));
    let bounds = extent(before);
    for run in runs {
        if need <= 1e-3 {
            return;
        }
        let space = rules.clearance.max(2.0 * run.width);
        let room = Room { board };
        let clear = |points: &[Point]| {
            in_extent(before, bounds, points, run.width / 2.0)
                && points.windows(2).all(|two| {
                    let line = (two[0], two[1]);
                    let least = |other: usize| match partner {
                        Some((partner, gap)) if other == partner => gap,
                        _ => board.clearance([net, other], line, run.layer, rules.clearance),
                    };
                    room.clear(line, run.width, run.layer, &least, &|t| *t == run, &|_| false)
                })
        };
        let margin = (run.width + space) / 2.0;
        let (points, gained) =
            meander((run.start, run.end), run.width, space, margin, need, &clear);
        if gained == 0.0 {
            continue;
        }
        need -= gained;
        let Some(at) = board.segments.iter().rposition(|t| *t == run) else { continue };
        let pieces =
            points.windows(2).map(|two| Segment { start: two[0], end: two[1], ..run.clone() });
        board.segments.splice(at..=at, pieces.collect::<Vec<_>>());
    }
}

/// Makes the shorter track of a pair as long as the other.
pub(super) fn even_out(board: &mut Board, before: &Board, pair: &Pair, rules: &Rules) {
    let [a, b] = pair.nets.map(|net| length(board, net));
    if (a - b).abs() > SKEW {
        let (short, long) = if a < b { (0, 1) } else { (1, 0) };
        let partner = Some((pair.nets[long], pair.gap.min(rules.clearance)));
        lengthen(board, before, pair.nets[short], (a - b).abs(), rules, partner);
    }
}

/// [`even_out`] for a pair laid by hand, on a board that may have no parts.
pub(crate) fn even_pair(board: &mut Board, before: &Board, pair: &Pair, rules: &Rules) {
    even_out(board, before, pair, rules);
}

/// Makes a link of a pair longer, both tracks by the same.
fn lengthen_link(
    board: &mut Board,
    before: &Board,
    pair: &Pair,
    link: &mut Link,
    need: f64,
    rules: &Rules,
) -> f64 {
    let width = 2.0 * pair.width + pair.gap;
    let space = rules.clearance.max(2.0 * pair.width);
    let bounds = extent(before);
    let mut gained = 0.0;
    let own = |net: usize| pair.nets.contains(&net);
    let mut order: Vec<usize> = (0..link.centre.len() - 1).collect();
    let size = |link: &Link, i: usize| {
        let (a, b) = (link.centre[i].0, link.centre[i + 1].0);
        (a[0] - b[0]).hypot(a[1] - b[1])
    };
    order.sort_by(|a, b| size(link, *b).total_cmp(&size(link, *a)));
    // Where the runs begin moves as those before them get corners.
    let mut runs: Vec<(Point, Point, Layer)> = order
        .into_iter()
        .filter(|i| link.centre[*i].1 == link.centre[i + 1].1 && size(link, *i) > 0.0)
        .map(|i| (link.centre[i].0, link.centre[i + 1].0, link.centre[i].1))
        .collect();
    for (from, to, layer) in runs.drain(..) {
        if need - gained <= 1e-3 {
            break;
        }
        let Some(i) = link.centre.windows(2).position(|w| w[0] == (from, layer) && w[1] == (to, layer))
        else {
            continue;
        };
        let room = Room { board };
        let clear = |points: &[Point]| {
            in_extent(before, bounds, points, width / 2.0)
                && points.windows(2).all(|two| {
                    let line = (two[0], two[1]);
                    let others = link.centre.windows(2).enumerate().all(|(j, w)| {
                        j == i
                            || w[0].1 != layer
                            || w[1].1 != layer
                            || between_lines(line, (w[0].0, w[1].0)) >= width + space - 1e-6
                                // The next runs begin where this one ends.
                            || (j + 1 == i || j == i + 1)
                                && between_lines(line, (w[0].0, w[1].0)) >= width
                    });
                    let of = |net: usize, other: usize| board.clearance([net, other], line, layer, rules.clearance);
                    let least = |other| of(pair.nets[0], other).max(of(pair.nets[1], other));
                    others && room.clear(line, width, layer, &least, &|t| own(t.net), &|_| false)
                })
        };
        let margin = (width + space) / 2.0;
        let (points, more) = meander((from, to), width, space, margin, need - gained, &clear);
        if more > 0.0 {
            gained += more;
            let corners = points[1..points.len() - 1].iter().map(|at| (*at, layer));
            link.centre.splice(i + 1..i + 1, corners.collect::<Vec<_>>());
        }
    }
    gained
}

/// Makes the nets of a group as long as the longest of them. Returns those
/// that are still too short, and by how much.
pub(super) fn equalise(
    board: &mut Board,
    before: &Board,
    group: &Match,
    plan: &Plan,
    lanes: &mut [Lane],
) -> Vec<(usize, f64)> {
    let rules = &plan.rules;
    let nets: Vec<usize> = group.nets.iter().copied().filter(|net| length(board, *net) > 0.0).collect();
    // Evening out a pair lengthens one of its tracks, so that is done
    // before the others are measured against it.
    let longest = |board: &Board| nets.iter().map(|n| length(board, *n)).fold(0.0, f64::max);
    let target = longest(board);
    let mut done: Vec<usize> = Vec::new();
    for (pair, lane) in plan.pairs.iter().zip(lanes) {
        if !pair.nets.iter().any(|net| nets.contains(net)) {
            continue;
        }
        done.extend(pair.nets);
        let long = pair.nets.map(|net| length(board, net)).into_iter().fold(0.0, f64::max);
        let need = target - long;
        for link in &mut lane.links {
            if need <= group.within / 2.0 {
                break;
            }
            let (old, _) = link.copper(pair, rules);
            let mut longer = link.clone();
            if lengthen_link(board, before, pair, &mut longer, need, rules) > 0.0 {
                board.segments.retain(|track| !old.contains(track));
                board.segments.extend(longer.copper(pair, rules).0);
                *link = longer;
                break;
            }
        }
        even_out(board, before, pair, rules);
    }
    let target = longest(board);
    for net in nets.iter().filter(|net| !done.contains(net)) {
        let need = target - length(board, *net);
        if need > group.within / 2.0 {
            lengthen(board, before, *net, need, rules, None);
        }
    }
    let target = longest(board);
    let short = |net: &usize| (*net, target - length(board, *net));
    nets.iter().map(short).filter(|(_, short)| *short > group.within + 1e-6).collect()
}
