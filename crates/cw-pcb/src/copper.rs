//! Copper as someone sees it who edits a board: tracks from one place to the
//! next in place of single segments, and two that run side by side.

use std::collections::HashMap;

use crate::board::{Board, Layer, Segment};
use crate::route::{Pair, Rules, tune};

type Point = [f64; 2];

/// A track from a pad, a fork or its loose end to the next, through its vias.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub net: usize,
    pub width: f64,
    /// Its corners, each with the layer it goes on by.
    pub corners: Vec<(Point, Layer)>,
    /// The board's segments it is made of, by their numbers.
    pub segments: Vec<usize>,
}

/// A place to the nanometre, to compare.
fn key(at: Point) -> [i64; 2] {
    at.map(|v| (v * 1e6).round() as i64)
}

/// The tracks of `net` that are made of the segments from number `first` on.
pub fn runs(board: &Board, net: usize, first: usize) -> Vec<Run> {
    let own: Vec<usize> = (first..board.segments.len()).filter(|i| board.segments[*i].net == net).collect();
    let mut at: HashMap<[i64; 2], Vec<usize>> = HashMap::new();
    for index in &own {
        let Segment { start, end, .. } = &board.segments[*index];
        at.entry(key(*start)).or_default().push(*index);
        at.entry(key(*end)).or_default().push(*index);
    }
    // Where a track ends though it could go on.
    let mut stops: Vec<[i64; 2]> = board
        .pads()
        .filter(|(_, pad)| pad.net == net)
        .map(|(part, pad)| key(part.pad_centre(pad)))
        .collect();
    let laid = board.segments[..first].iter().filter(|track| track.net == net);
    stops.extend(laid.flat_map(|track| [key(track.start), key(track.end)]));
    let on = |from: usize, place: [i64; 2]| -> Option<usize> {
        let here = &at[&place];
        let next = *here.iter().find(|other| **other != from)?;
        let same = board.segments[next].width == board.segments[from].width;
        (here.len() == 2 && same && !stops.contains(&place)).then_some(next)
    };
    let far = |index: usize, place: [i64; 2]| {
        let Segment { start, end, .. } = &board.segments[index];
        if key(*start) == place { *end } else { *start }
    };
    let mut used: Vec<usize> = Vec::new();
    let mut runs = Vec::new();
    for index in own {
        if used.contains(&index) {
            continue;
        }
        // Back to where it begins, which for a ring is here.
        let (mut segment, mut begin) = (index, board.segments[index].start);
        while let Some(before) = on(segment, key(begin)).filter(|before| *before != index) {
            begin = far(before, key(begin));
            segment = before;
        }
        let first = &board.segments[segment];
        let mut run = Run { net, width: first.width, corners: Vec::new(), segments: Vec::new() };
        let mut next = Some(segment);
        let mut here = begin;
        while let Some(segment) = next.filter(|segment| !run.segments.contains(segment)) {
            run.corners.push((here, board.segments[segment].layer));
            run.segments.push(segment);
            here = far(segment, key(here));
            next = on(segment, key(here));
        }
        let layer = run.corners.last().map_or(first.layer, |corner| corner.1);
        run.corners.push((here, layer));
        used.extend(&run.segments);
        runs.push(run);
    }
    runs
}

/// The vias of `net` from number `first` on that no change of layer in
/// `runs` stands for.
pub fn loose_vias(board: &Board, net: usize, first: usize, runs: &[Run]) -> Vec<Point> {
    let implied = |at: Point| {
        runs.iter().any(|run| {
            run.corners.windows(2).any(|two| two[0].1 != two[1].1 && key(two[1].0) == key(at))
        })
    };
    let vias = board.vias[first.min(board.vias.len())..].iter().filter(|via| via.net == net);
    vias.map(|via| via.at).filter(|at| !implied(*at)).collect()
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn towards(from: Point, to: Point) -> Point {
    let way = sub(to, from);
    let length = way[0].hypot(way[1]).max(1e-12);
    way.map(|v| v / length)
}

/// On which side of the way `along` something is.
fn side(along: Point, to: Point) -> f64 {
    along[0] * to[1] - along[1] * to[0]
}

/// Two tracks to lay side by side.
#[derive(Debug, Clone, PartialEq)]
pub struct HandPair {
    pub pair: Pair,
    pub layer: Layer,
    /// The pads of the two nets that it begins at, and those it ends at.
    pub from: [Point; 2],
    pub to: Option<[Point; 2]>,
    /// The corners between, for the middle of the two.
    pub centre: Vec<Point>,
}

/// The corners of the two tracks. `even` makes the shorter one as long as
/// the other, with meanders where `board` has room for them: it is to have
/// none of the two nets' tracks but those that stay.
pub fn lay_pair(board: &Board, hand: &HandPair, even: Option<&Rules>) -> Result<[Vec<Point>; 2], String> {
    let HandPair { pair, from, to, centre, .. } = hand;
    let half = (pair.width + pair.gap) / 2.0;
    let middle = |[a, b]: [Point; 2]| [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    let start = middle(*from);
    let mut points = vec![start];
    points.extend(centre);
    points.extend(to.map(middle));
    points.dedup_by(|a, b| key(*a) == key(*b));
    if points.len() < 2 {
        return Err("A pair needs a place to go to".into());
    }
    // The first net is to be on the side that its pad is on.
    let sides = |at: [Point; 2], along: Point| side(along, sub(at[0], at[1]));
    let begins = sides(*from, towards(points[0], points[1]));
    let sign = if begins < 0.0 { -1.0 } else { 1.0 };
    let last = points.len() - 1;
    if let Some(to) = to {
        let ends = sides(*to, towards(points[last - 1], points[last]));
        if ends * sign < -1e-6 {
            return Err("The pads are the other way round here: come from the other side".into());
        }
    }
    // The two run together between where they have left the pads and where
    // they part again.
    let spread = |at: [Point; 2]| {
        let apart = sub(at[0], at[1]);
        (apart[0].hypot(apart[1]) / 2.0 - half).max(half)
    };
    let shift = |at: Point, along: Point, by: f64| [at[0] + along[0] * by, at[1] + along[1] * by];
    let length = |a: Point, b: Point| sub(a, b)[0].hypot(sub(a, b)[1]);
    let (first, second) = (points[0], points[1]);
    let (before, end) = (points[last - 1], points[last]);
    let room = |a: Point, b: Point| length(a, b) * if last == 1 { 0.4 } else { 0.8 };
    points[0] = shift(first, towards(first, second), spread(*from).min(room(first, second)));
    if let Some(to) = to {
        points[last] = shift(end, towards(end, before), spread(*to).min(room(end, before)));
    }
    let beside = |index: usize, by: f64| {
        let ways = [
            (index > 0).then(|| towards(points[index - 1], points[index])),
            (index < last).then(|| towards(points[index], points[index + 1])),
        ];
        let a = ways[0].or(ways[1]).unwrap_or([1.0, 0.0]);
        let b = ways[1].unwrap_or(a);
        // Where the two lines beside the runs meet.
        let bend = (1.0 + a[0] * b[0] + a[1] * b[1]).max(0.3);
        let across = [-(a[1] + b[1]) / bend, (a[0] + b[0]) / bend];
        [points[index][0] + across[0] * by, points[index][1] + across[1] * by]
    };
    let one = |net: usize| {
        let by = half * if net == 0 { sign } else { -sign };
        let mut line = vec![from[net]];
        line.extend((0..=last).map(|index| beside(index, by)));
        line.extend(to.map(|to| to[net]));
        line.dedup_by(|a, b| key(*a) == key(*b));
        line
    };
    let lines = [one(0), one(1)];
    let Some(rules) = even else { return Ok(lines) };
    let mut longer = board.clone();
    for (line, net) in lines.iter().zip(pair.nets) {
        longer.segments.extend(line.windows(2).map(|two| Segment {
            start: two[0],
            end: two[1],
            width: pair.width,
            layer: hand.layer,
            net,
        }));
    }
    tune::even_pair(&mut longer, board, pair, rules);
    let new = &longer.segments[board.segments.len()..];
    Ok(pair.nets.map(|net| {
        let own: Vec<&Segment> = new.iter().filter(|track| track.net == net).collect();
        own.first().map(|track| track.start).into_iter().chain(own.iter().map(|track| track.end)).collect()
    }))
}

/// How long a track is.
pub fn length(line: &[Point]) -> f64 {
    line.windows(2).map(|two| sub(two[0], two[1])[0].hypot(sub(two[0], two[1])[1])).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Net, Pad, PadShape, Via};

    fn board() -> Board {
        let nets = ["", "A", "B"].iter().enumerate();
        let nets = nets.map(|(index, name)| Net { index, name: name.to_string() }).collect();
        Board { nets, thickness: 1.6, ..Board::default() }
    }

    fn segment(start: Point, end: Point, layer: Layer) -> Segment {
        Segment { start, end, width: 0.2, layer, net: 1 }
    }

    #[test]
    fn a_track_goes_on_through_corners_and_vias_up_to_a_fork() {
        let mut board = board();
        // Out of order, and the second the other way round.
        board.segments = vec![
            segment([5.0, 0.0], [5.0, 5.0], Layer::Bcu),
            segment([5.0, 0.0], [0.0, 0.0], Layer::Fcu),
            segment([5.0, 5.0], [9.0, 5.0], Layer::Bcu),
            segment([5.0, 5.0], [5.0, 9.0], Layer::Bcu),
        ];
        let via = |at| Via { at, size: 0.6, drill: 0.3, layers: vec![Layer::Fcu, Layer::Bcu], net: 1 };
        board.vias = vec![via([5.0, 0.0]), via([9.0, 5.0])];
        let runs = runs(&board, 1, 0);
        assert_eq!(runs.len(), 3);
        let through = runs.iter().find(|run| run.segments.len() == 2).unwrap();
        let mut corners = through.corners.clone();
        if corners[0].0 != [0.0, 0.0] {
            corners.reverse();
        }
        assert_eq!(corners.iter().map(|c| c.0).collect::<Vec<_>>(), [[0.0, 0.0], [5.0, 0.0], [5.0, 5.0]]);
        assert_eq!(loose_vias(&board, 1, 0, &runs), [[9.0, 5.0]]);
        // A ring ends where it begins.
        board.segments = vec![
            segment([0.0, 0.0], [5.0, 0.0], Layer::Fcu),
            segment([5.0, 0.0], [5.0, 5.0], Layer::Fcu),
            segment([5.0, 5.0], [0.0, 0.0], Layer::Fcu),
        ];
        let ring = super::runs(&board, 1, 0);
        assert_eq!((ring.len(), ring[0].corners.len()), (1, 4));
    }

    fn hand(centre: Vec<Point>, to: Option<[Point; 2]>) -> HandPair {
        let pair = Pair { nets: [1, 2], width: 0.2, gap: 0.2, on: Vec::new() };
        HandPair { pair, layer: Layer::Fcu, from: [[0.0, -0.5], [0.0, 0.5]], to, centre }
    }

    #[test]
    fn two_tracks_stay_side_by_side() {
        let to = Some([[20.5, 20.0], [19.5, 20.0]]);
        let hand = hand(vec![[20.0, 0.0]], to);
        let [a, b] = lay_pair(&board(), &hand, None).unwrap();
        assert_eq!((a[0], b[0]), ([0.0, -0.5], [0.0, 0.5]));
        assert_eq!((*a.last().unwrap(), *b.last().unwrap()), ([20.5, 20.0], [19.5, 20.0]));
        // Around the outside of the corner, and the inside.
        assert!((a[2][0] - 20.2).abs() < 1e-9 && (a[2][1] + 0.2).abs() < 1e-9, "{a:?}");
        assert!((b[2][0] - 19.8).abs() < 1e-9 && (b[2][1] - 0.2).abs() < 1e-9, "{b:?}");
        assert!(length(&a) - length(&b) > 0.7);
        let rules = Rules::default();
        let [a, b] = lay_pair(&board_with_edge(), &hand, Some(&rules)).unwrap();
        assert!((length(&a) - length(&b)).abs() < 0.11, "{} {}", length(&a), length(&b));
        assert!(b.len() > 6);
    }

    fn board_with_edge() -> Board {
        let pad = Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
            number: "1".into(),
            smd: true,
            shape: PadShape::Rect,
            at: [0.0, -0.5],
            rotation: 0.0,
            size: [0.3, 0.3],
            layers: vec![Layer::Fcu],
            drill: None,
            net: 1,
            footprint: String::new(),
        };
        let part = Footprint { pads: vec![pad], ..Footprint::default() };
        let outline = vec![[-10.0, -10.0], [40.0, -10.0], [40.0, 40.0], [-10.0, 40.0]];
        Board { outline, footprints: vec![part], ..board() }
    }

    #[test]
    fn pads_that_are_swapped_are_told() {
        let to = Some([[19.5, 20.0], [20.5, 20.0]]);
        assert!(lay_pair(&board(), &hand(vec![[20.0, 0.0]], to), None).is_err());
    }
}
