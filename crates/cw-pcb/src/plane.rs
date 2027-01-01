//! Planes: the copper that fills a zone around everything else on its
//! layer.
//!
//! What a node of a fine grid is clear by, in millimetres, is worked out
//! from the copper itself; the edge of the fill is where that is nothing.
//! Strips narrower than the zone's `min_thickness` are left out, and so are
//! islands that touch nothing of the zone's net. Pads of the net are joined
//! by four spokes, so that they can be soldered.

use crate::board::{Board, Zone, rotated};
use crate::drc::pad_on;
use crate::geometry::{inside, line_to_pad, sides, to_line};
use crate::route::EDGE;

/// The grid, and the most nodes it may have before it gets coarser.
const PITCH: f64 = 0.1;
const MOST_NODES: f64 = 2e6;
/// The gap around a pad of the net, and the width of the spokes over it.
pub(crate) const RELIEF: f64 = 0.25;
pub(crate) const SPOKE: f64 = 0.4;
/// What the fill keeps on top of its clearance, for the grid's error.
const SPARE: f64 = 0.02;
/// How far a corner may be off when the edge is simplified.
const SMOOTH: f64 = 0.004;

type Polygon = Vec<[f64; 2]>;

/// Fills every zone of `board` anew.
pub fn pour_all(board: &mut Board) {
    let fills: Vec<Vec<Polygon>> = board.zones.iter().map(|zone| pour(board, zone)).collect();
    for (zone, fill) in board.zones.iter_mut().zip(fills) {
        zone.fill = fill;
    }
}

/// The copper of `zone`: polygons without holes, for where there are any
/// the edge runs to them and back.
pub fn pour(board: &Board, zone: &Zone) -> Vec<Polygon> {
    let Some(mut field) = Field::new(zone) else { return Vec::new() };
    field.keep_clear(board, zone);
    field.drop_strips(zone.min_thickness / 2.0);
    let islands = field.islands();
    let mut kept = vec![false; islands.count];
    field.touched(board, zone, |node| {
        if let Some(island) = islands.of[node] {
            kept[island as usize] = true;
        }
    });
    let mut edges: Vec<(Polygon, Vec<Polygon>)> = vec![Default::default(); islands.count];
    for (edge, node) in field.edges() {
        let Some(island) = islands.of[node].map(|island| island as usize) else { continue };
        if !kept[island] {
            continue;
        }
        let edge = simplified(&edge);
        if edge.len() < 3 {
            continue;
        }
        // Edges run with the copper on one side, so holes run backwards.
        match area(&edge) > 0.0 {
            true => edges[island].0 = edge,
            false => edges[island].1.push(edge),
        }
    }
    edges.into_iter().filter(|edge| !edge.0.is_empty()).map(|(e, holes)| join(e, holes)).collect()
}

/// How far each node of a grid is from what it has to be clear of; more
/// than `cap` counts as `cap`, and less than nothing is no copper.
struct Field {
    origin: [f64; 2],
    pitch: f64,
    across: usize,
    down: usize,
    cap: f64,
    clear: Vec<f32>,
}

struct Islands {
    of: Vec<Option<u32>>,
    count: usize,
}

impl Field {
    fn new(zone: &Zone) -> Option<Self> {
        if zone.polygon.len() < 3 {
            return None;
        }
        let bound = |axis: usize, pick: fn(f64, f64) -> f64, from: f64| {
            zone.polygon.iter().map(|corner| corner[axis]).fold(from, pick)
        };
        let min = [0, 1].map(|axis| bound(axis, f64::min, f64::INFINITY));
        let max = [0, 1].map(|axis| bound(axis, f64::max, f64::NEG_INFINITY));
        let size = (max[0] - min[0]) * (max[1] - min[1]);
        if !size.is_finite() || size <= 0.0 {
            return None;
        }
        let pitch = PITCH.max((size / MOST_NODES).sqrt());
        // A node to spare all around, so that every edge closes.
        let count = |axis: usize| ((max[axis] - min[axis]) / pitch).ceil() as usize + 3;
        let (across, down) = (count(0), count(1));
        let mut field = Self {
            origin: min.map(|low| low - pitch),
            pitch,
            across,
            down,
            cap: zone.min_thickness / 2.0 + 2.0 * pitch,
            clear: Vec::new(),
        };
        field.clear = vec![field.cap as f32; across * down];
        field.keep_within(&zone.polygon, 0.0);
        Some(field)
    }

    /// Keeps the fill in a polygon, `room` from its sides.
    fn keep_within(&mut self, polygon: &[[f64; 2]], room: f64) {
        self.keep_to(polygon, room, true);
    }

    /// Keeps the fill to the inside of a polygon, or to its outside.
    fn keep_to(&mut self, polygon: &[[f64; 2]], room: f64, within: bool) {
        // Far from the sides it only matters on which side a node is.
        let mut off = vec![f64::INFINITY; self.clear.len()];
        for (from, to) in sides(polygon) {
            for node in self.around(from, to, room + self.cap) {
                off[node] = off[node].min(to_line(self.position(node), from, to));
            }
        }
        for (node, off) in off.into_iter().enumerate() {
            let off = if inside(self.position(node), polygon) == within { off } else { -off };
            self.clear[node] = self.clear[node].min((off - room).max(-1.0) as f32);
        }
    }

    fn position(&self, node: usize) -> [f64; 2] {
        let (x, y) = (node % self.across, node / self.across);
        [self.origin[0] + x as f64 * self.pitch, self.origin[1] + y as f64 * self.pitch]
    }

    /// The nodes in a box around `from` and `to`.
    fn around(&self, from: [f64; 2], to: [f64; 2], reach: f64) -> impl Iterator<Item = usize> + use<> {
        let range = |axis: usize, count: usize| {
            let low = (from[axis].min(to[axis]) - reach - self.origin[axis]) / self.pitch;
            let high = (from[axis].max(to[axis]) + reach - self.origin[axis]) / self.pitch;
            (low.ceil().max(0.0) as usize)..((high.floor() + 1.0).clamp(0.0, count as f64) as usize)
        };
        let (columns, across) = (range(0, self.across), self.across);
        range(1, self.down).flat_map(move |y| columns.clone().map(move |x| y * across + x))
    }

    fn keep(&mut self, from: [f64; 2], to: [f64; 2], reach: f64, off: impl Fn([f64; 2]) -> f64) {
        for node in self.around(from, to, reach + self.cap) {
            let off = off(self.position(node)) as f32;
            self.clear[node] = self.clear[node].min(off);
        }
    }

    /// Takes in the copper the fill has to keep off.
    fn keep_clear(&mut self, board: &Board, zone: &Zone) {
        let foreign = |net: usize| net != zone.net;
        if board.outline.len() >= 3 {
            self.keep_within(&board.outline, EDGE);
        }
        for area in board.bare_areas().filter(|area| area.planes && area.on(zone.layer)) {
            // An edge of the fill goes across one cell at most, and may cut a
            // sharp corner by half of that.
            self.keep_to(&area.polygon, SPARE + self.pitch * std::f64::consts::FRAC_1_SQRT_2, false);
        }
        // Another plane that lies over this one.
        let space = |net: usize, from: [f64; 2], to: [f64; 2]| {
            board.clearance([zone.net, net], (from, to), zone.layer, zone.clearance) + SPARE
        };
        for other in &board.zones {
            if other.layer == zone.layer && other.priority > zone.priority && foreign(other.net) {
                let room = zone.clearance.max(board.space(other.net, 0.0)).max(board.space(zone.net, 0.0)) + SPARE;
                self.keep_to(&other.polygon, room, false);
            }
        }
        for (footprint, pad) in board.pads().filter(|(_, pad)| pad_on(pad, zone.layer)) {
            let centre = footprint.pad_centre(pad);
            let half = pad.reach();
            if foreign(pad.net) {
                let room = space(pad.net, centre, centre);
                self.keep(centre, centre, half + room, |at| line_to_pad(at, at, pad, centre) - room);
                continue;
            }
            // The ring around it, but for the spokes.
            self.keep(centre, centre, half + RELIEF, |at| {
                let local = rotated([at[0] - centre[0], at[1] - centre[1]], -pad.rotation);
                let off_spoke = local[0].abs().min(local[1].abs());
                (line_to_pad(at, at, pad, centre) - RELIEF).max(SPOKE / 2.0 - off_spoke)
            });
        }
        for track in board.segments.iter().filter(|t| foreign(t.net) && t.layer == zone.layer) {
            let room = space(track.net, track.start, track.end) + track.width / 2.0;
            self.keep(track.start, track.end, room, |at| to_line(at, track.start, track.end) - room);
        }
        for via in board.vias.iter().filter(|via| foreign(via.net) && via.on(zone.layer)) {
            let room = space(via.net, via.at, via.at) + via.size / 2.0;
            self.keep(via.at, via.at, room, |at| to_line(at, via.at, via.at) - room);
        }
    }

    /// Leaves only what a disc of radius `half` fits into. A node that is
    /// clear by some distance has a disc of that radius around it; the
    /// copper is all such discs that are large enough.
    fn drop_strips(&mut self, half: f64) {
        let reach = (self.cap / self.pitch).ceil() as i64;
        let old = std::mem::take(&mut self.clear);
        let half = half as f32;
        self.clear = old.clone();
        for (node, clear) in self.clear.iter_mut().enumerate() {
            if *clear >= half || *clear <= -(self.pitch as f32) * 1.5 {
                continue;
            }
            let (x, y) = ((node % self.across) as i64, (node / self.across) as i64);
            let mut most = f32::NEG_INFINITY;
            for dy in -reach..=reach {
                for dx in -reach..=reach {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= self.across as i64 || ny >= self.down as i64 {
                        continue;
                    }
                    let other = old[ny as usize * self.across + nx as usize];
                    if other >= half {
                        let off = ((dx * dx + dy * dy) as f64).sqrt() * self.pitch;
                        most = most.max(other - off as f32);
                    }
                }
            }
            *clear = most.max(-1.0).min(*clear);
        }
    }

    fn filled(&self, node: usize) -> bool {
        self.clear[node] > 0.0
    }

    /// The parts of the fill that hang together.
    fn islands(&self) -> Islands {
        let mut islands = Islands { of: vec![None; self.clear.len()], count: 0 };
        let mut left = Vec::new();
        for start in 0..self.clear.len() {
            if !self.filled(start) || islands.of[start].is_some() {
                continue;
            }
            let island = Some(islands.count as u32);
            islands.count += 1;
            islands.of[start] = island;
            left.push(start);
            while let Some(node) = left.pop() {
                // The outermost nodes are never filled.
                for next in [node - 1, node + 1, node - self.across, node + self.across] {
                    if self.filled(next) && islands.of[next].is_none() {
                        islands.of[next] = island;
                        left.push(next);
                    }
                }
            }
        }
        islands
    }

    /// Calls `on` for the nodes under copper of the zone's net.
    fn touched(&self, board: &Board, zone: &Zone, mut on: impl FnMut(usize)) {
        let own = |net: usize| net == zone.net;
        for (footprint, pad) in board.pads().filter(|(_, pad)| own(pad.net)) {
            if pad_on(pad, zone.layer) {
                let centre = footprint.pad_centre(pad);
                let half = pad.reach();
                self.around(centre, centre, half)
                    .filter(|node| {
                        let at = self.position(*node);
                        line_to_pad(at, at, pad, centre) <= 0.0
                    })
                    .for_each(&mut on);
            }
        }
        let vias = board.vias.iter().filter(|via| own(via.net) && via.on(zone.layer));
        let vias = vias.map(|via| (via.at, via.at, via.size));
        let tracks = board.segments.iter().filter(|t| own(t.net) && t.layer == zone.layer);
        for (from, to, width) in vias.chain(tracks.map(|t| (t.start, t.end, t.width))) {
            self.around(from, to, width / 2.0)
                .filter(|node| to_line(self.position(*node), from, to) <= width / 2.0)
                .for_each(&mut on);
        }
    }

    /// The edges of the fill, each closed and with the copper to the same
    /// side, and a filled node next to it.
    fn edges(&self) -> Vec<(Polygon, usize)> {
        // Between which two nodes an edge passes: the filled one, and the
        // way to the other. Each such place has one edge coming and going.
        let steps = [1_i64, self.across as i64, -1, -(self.across as i64)];
        let open = |node: usize, way: usize| !self.filled((node as i64 + steps[way]) as usize);
        let mut seen = vec![0u8; self.clear.len()];
        let mut edges = Vec::new();
        for start in 0..self.clear.len() {
            if !self.filled(start) {
                continue;
            }
            for first in 0..4 {
                if !open(start, first) || seen[start] & (1 << first) != 0 {
                    continue;
                }
                let mut edge = Vec::new();
                let (mut node, mut way) = (start, first);
                loop {
                    seen[node] |= 1 << way;
                    edge.push(self.crossing(node, (node as i64 + steps[way]) as usize));
                    // Around the filled side: past the corner, on along the
                    // side, or into the bend.
                    let turn = (way + 1) % 4;
                    let ahead = (node as i64 + steps[turn]) as usize;
                    let across = (ahead as i64 + steps[way]) as usize;
                    if !self.filled(ahead) {
                        way = turn;
                    } else if !self.filled(across) {
                        node = ahead;
                    } else {
                        node = across;
                        way = (way + 3) % 4;
                    }
                    if (node, way) == (start, first) {
                        break;
                    }
                }
                edges.push((edge, start));
            }
        }
        edges
    }

    /// Where between a filled node and an open one the copper ends.
    fn crossing(&self, filled: usize, open: usize) -> [f64; 2] {
        let (a, b) = (f64::from(self.clear[filled]), f64::from(self.clear[open]));
        let part = if a - b > 1e-12 { (a / (a - b)).clamp(0.0, 1.0) } else { 0.5 };
        let (from, to) = (self.position(filled), self.position(open));
        [0, 1].map(|axis| from[axis] + (to[axis] - from[axis]) * part)
    }
}

fn area(polygon: &[[f64; 2]]) -> f64 {
    (0..polygon.len())
        .map(|i| {
            let (a, b) = (polygon[i], polygon[(i + 1) % polygon.len()]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

/// A closed edge without the corners that hardly are any.
fn simplified(edge: &[[f64; 2]]) -> Polygon {
    let farthest = (0..edge.len()).max_by(|a, b| {
        let off = |i: &usize| (edge[*i][0] - edge[0][0]).hypot(edge[*i][1] - edge[0][1]);
        off(a).total_cmp(&off(b))
    });
    let Some(half) = farthest.filter(|half| *half > 0) else { return Vec::new() };
    let closed: Vec<[f64; 2]> = edge.iter().chain(&edge[..1]).copied().collect();
    let mut keep = vec![false; closed.len()];
    (keep[0], keep[half]) = (true, true);
    let mut left = vec![(0, half), (half, closed.len() - 1)];
    while let Some((from, to)) = left.pop() {
        let off = |i: usize| to_line(closed[i], closed[from], closed[to]);
        let worst = (from + 1..to).max_by(|a, b| off(*a).total_cmp(&off(*b)));
        if let Some(worst) = worst.filter(|worst| off(*worst) > SMOOTH) {
            keep[worst] = true;
            left.extend([(from, worst), (worst, to)]);
        }
    }
    let round = |at: [f64; 2]| at.map(|value| (value * 1e5).round() / 1e5);
    (0..edge.len()).filter(|i| keep[*i]).map(|i| round(closed[i])).collect()
}

/// One polygon of an edge and the holes in it: each is reached by a cut
/// from its leftmost corner to the edge left of it.
fn join(mut edge: Polygon, mut holes: Vec<Polygon>) -> Polygon {
    let leftmost = |hole: &Polygon| {
        let least = (0..hole.len()).min_by(|a, b| hole[*a][0].total_cmp(&hole[*b][0]));
        least.unwrap_or(0)
    };
    // From the left, so that a cut never crosses a hole still to come.
    holes.sort_by(|a, b| a[leftmost(a)][0].total_cmp(&b[leftmost(b)][0]));
    for hole in holes {
        let first = leftmost(&hole);
        let [x, y] = hole[first];
        let mut nearest: Option<(f64, usize)> = None;
        for i in 0..edge.len() {
            let (a, b) = (edge[i], edge[(i + 1) % edge.len()]);
            if (a[1] <= y) == (b[1] <= y) {
                continue;
            }
            let meets = a[0] + (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]);
            if meets <= x && nearest.is_none_or(|nearest| meets > nearest.0) {
                nearest = Some((meets, i));
            }
        }
        let Some((meets, i)) = nearest else { continue };
        let around = (0..=hole.len()).map(|k| hole[(first + k) % hole.len()]);
        let cut: Vec<[f64; 2]> =
            std::iter::once([meets, y]).chain(around).chain([[meets, y]]).collect();
        edge.splice(i + 1..i + 1, cut);
    }
    edge
}

/// A polygon as four-cornered strips from side to side, for drawing.
pub fn strips(polygon: &[[f64; 2]]) -> Vec<[[f64; 2]; 4]> {
    let mut levels: Vec<f64> = polygon.iter().map(|corner| corner[1]).collect();
    levels.sort_by(f64::total_cmp);
    levels.dedup_by(|a, b| (*a - *b).abs() < 1e-7);
    let mut sides: Vec<([f64; 2], [f64; 2])> = (0..polygon.len())
        .map(|i| (polygon[i], polygon[(i + 1) % polygon.len()]))
        .filter(|(a, b)| (a[1] - b[1]).abs() > 1e-9)
        .map(|(a, b)| if a[1] < b[1] { (a, b) } else { (b, a) })
        .collect();
    sides.sort_by(|a, b| a.0[1].total_cmp(&b.0[1]));
    type Side = ([f64; 2], [f64; 2]);
    let (mut next, mut here): (usize, Vec<Side>) = (0, Vec::new());
    let mut strips = Vec::new();
    for two in levels.windows(2) {
        let (top, bottom) = (two[0], two[1]);
        let middle = (top + bottom) / 2.0;
        here.retain(|side| side.1[1] > middle);
        while next < sides.len() && sides[next].0[1] < middle {
            if sides[next].1[1] > middle {
                here.push(sides[next]);
            }
            next += 1;
        }
        let at = |side: &([f64; 2], [f64; 2]), y: f64| {
            side.0[0] + (side.1[0] - side.0[0]) * (y - side.0[1]) / (side.1[1] - side.0[1])
        };
        here.sort_by(|a, b| at(a, middle).total_cmp(&at(b, middle)));
        for [left, right] in here.as_chunks::<2>().0 {
            if at(right, middle) - at(left, middle) > 1e-6 {
                strips.push([
                    [at(left, top), top],
                    [at(right, top), top],
                    [at(right, bottom), bottom],
                    [at(left, bottom), bottom],
                ]);
            }
        }
    }
    strips
}

/// The sides of a fill where its copper ends: all but the cuts to its
/// holes, which go there and back.
pub fn rim(polygon: &[[f64; 2]]) -> Vec<[[f64; 2]; 2]> {
    let key = |a: &[f64; 2], b: &[f64; 2]| [a[0], a[1], b[0], b[1]].map(f64::to_bits);
    let sides = || polygon.iter().zip(polygon.iter().cycle().skip(1));
    let there: std::collections::HashSet<[u64; 4]> = sides().map(|(a, b)| key(a, b)).collect();
    sides().filter(|(a, b)| !there.contains(&key(b, a))).map(|(a, b)| [*a, *b]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Layer, Net, Pad, PadShape, Segment, Via};
    use crate::{least_gap, ratsnest};

    /// A board 20 by 10 with a ground plane on the bottom.
    fn board() -> Board {
        let zone = Zone {
            net: 1,
            layer: Layer::Bcu,
            polygon: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 10.0], [0.0, 10.0]],
            min_thickness: 0.2,
            clearance: 0.2,
            priority: 0,
            fill: Vec::new(),
        };
        let nets = (0..3).map(|index| Net { index, name: format!("n{index}") }).collect();
        Board { nets, zones: vec![zone], thickness: 1.6, ..Board::default() }
    }

    fn hole(board: &mut Board, at: [f64; 2], net: usize) {
        board.footprints.push(Footprint {
            windows: Vec::new(),
            library_id: String::new(),
            reference: format!("P{}", board.footprints.len()),
            uuid: String::new(),
            at,
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![Pad {
                slot: None,
                round: None,
                own: Vec::new(),
                finish: None,
                number: "1".into(),
                smd: false,
                shape: PadShape::Round,
                at: [0.0; 2],
                rotation: 0.0,
                size: [1.6, 1.6],
                layers: vec![Layer::Fcu, Layer::Bcu],
                drill: Some(0.8),
                net,
                footprint: String::new(),
            }],
            models: Vec::new(),
            keepouts: Vec::new(),
        });
    }

    fn copper(board: &Board) -> f64 {
        board.zones[0].fill.iter().map(|polygon| area(polygon).abs()).sum()
    }

    #[test]
    fn a_plane_joins_its_pads_and_keeps_off_the_others() {
        let mut board = board();
        hole(&mut board, [4.0, 5.0], 1);
        hole(&mut board, [16.0, 5.0], 1);
        hole(&mut board, [10.0, 5.0], 2);
        board.vias.push(Via {
            at: [10.0, 2.0],
            size: 0.6,
            drill: 0.3,
            layers: vec![Layer::Fcu, Layer::Bcu],
            net: 2,
        });
        pour_all(&mut board);
        assert_eq!(board.zones[0].fill.len(), 1);
        assert!(ratsnest(&board).is_empty());
        let gap = least_gap(&board).unwrap();
        assert!((0.2..0.22).contains(&gap), "{gap}");
        // All but the gaps around net 2, and around and under the pads of
        // net 1, where only the spokes are.
        let round = |radius: f64| std::f64::consts::PI * radius * radius;
        let hole = 0.8 + RELIEF;
        let relief = round(hole) - (4.0 * hole * SPOKE - SPOKE * SPOKE);
        let expected = 200.0 - round(1.0) - round(0.5) - 2.0 * relief;
        assert!((copper(&board) - expected).abs() < 0.3, "{} {expected}", copper(&board));
    }

    #[test]
    fn a_track_that_cuts_a_plane_in_two_shows_in_the_ratsnest() {
        let mut board = board();
        hole(&mut board, [4.0, 5.0], 1);
        hole(&mut board, [16.0, 5.0], 1);
        let (start, end) = ([10.0, -1.0], [10.0, 11.0]);
        board.segments.push(Segment { start, end, width: 0.3, layer: Layer::Bcu, net: 2 });
        pour_all(&mut board);
        assert_eq!(board.zones[0].fill.len(), 2);
        assert_eq!(ratsnest(&board).len(), 1);
        // On the other side it does not matter.
        board.segments[0].layer = Layer::Fcu;
        pour_all(&mut board);
        assert!(ratsnest(&board).is_empty());
    }

    #[test]
    fn strips_and_islands_nothing_is_on_are_left_out() {
        let mut board = board();
        hole(&mut board, [4.0, 5.0], 1);
        let mut wall = |x: f64| {
            let (start, end) = ([x, -1.0], [x, 11.0]);
            board.segments.push(Segment { start, end, width: 0.2, layer: Layer::Bcu, net: 2 });
        };
        // Between the walls is a strip of 0.18, and right of them nothing.
        wall(10.0);
        wall(10.78);
        pour_all(&mut board);
        assert_eq!(board.zones[0].fill.len(), 1);
        assert!(board.zones[0].fill[0].iter().all(|corner| corner[0] < 9.8));
    }

    #[test]
    fn the_rim_is_without_the_cuts_to_the_holes() {
        let mut board = board();
        hole(&mut board, [4.0, 5.0], 2);
        hole(&mut board, [10.0, 5.0], 1);
        hole(&mut board, [16.0, 5.0], 2);
        pour_all(&mut board);
        let rim = rim(&board.zones[0].fill[0]);
        let length: f64 = rim.iter().map(|[a, b]| (a[0] - b[0]).hypot(a[1] - b[1])).sum();
        // The edge, two round holes, and a ring in four pieces.
        let pieces = 2.0 * std::f64::consts::PI * (0.8 + RELIEF) - 4.0 * SPOKE;
        let relief = pieces + 8.0 * (0.8 + RELIEF - SPOKE / 2.0);
        let expected = 60.0 + 4.0 * std::f64::consts::PI + relief;
        assert!((length - expected).abs() < 1.0, "{length} {expected}");
    }

    #[test]
    fn strips_cover_what_the_polygon_does() {
        let mut board = board();
        hole(&mut board, [4.0, 5.0], 1);
        hole(&mut board, [10.0, 5.0], 2);
        pour_all(&mut board);
        let covered: f64 =
            strips(&board.zones[0].fill[0]).iter().map(|strip| area(strip).abs()).sum();
        assert!((covered - copper(&board)).abs() < 0.01, "{covered} {}", copper(&board));
    }
}
