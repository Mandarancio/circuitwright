//! Ratsnest: the un-routed connections the view draws as thin lines.
//!
//! What tracks, vias and zones join is found from where their copper is, not
//! from the net alone: a net that is routed in part still shows the rest.
//! The groups of a net's pads are joined by the shortest lines there are.

use std::collections::BTreeMap;

use crate::board::{Board, Layer, Pad, Segment, Via, Zone, ZoneLayer};
use crate::drc::{pad_on, track_over_rect, tracks_touch};

/// One ratsnest edge: the two pads it connects, in board coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Rat {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub net: usize,
}

/// A piece of copper of a net.
#[derive(Clone, Copy)]
enum Copper<'a> {
    Pad(&'a Pad, [f64; 2]),
    Track(&'a Segment),
    Via(&'a Via),
    Zone(&'a Zone),
}

/// The ratsnest of `board`: for every net, the lines that would join those
/// of its pads that no copper joins.
pub fn ratsnest(board: &Board) -> Vec<Rat> {
    // Net 0 is no net; KiCad does not ratsnest it.
    let mut nets: BTreeMap<usize, Vec<Copper>> = BTreeMap::new();
    let mut add = |net: usize, copper| {
        if net != 0 {
            nets.entry(net).or_default().push(copper);
        }
    };
    for footprint in &board.footprints {
        for pad in &footprint.pads {
            add(pad.net, Copper::Pad(pad, footprint.pad_centre(pad)));
        }
    }
    board.segments.iter().for_each(|track| add(track.net, Copper::Track(track)));
    board.vias.iter().for_each(|via| add(via.net, Copper::Via(via)));
    board.zones.iter().for_each(|zone| add(zone.net, Copper::Zone(zone)));

    let mut rats = Vec::new();
    for (net, copper) in nets {
        let mut groups: Vec<usize> = (0..copper.len()).collect();
        for i in 0..copper.len() {
            for j in 0..i {
                if touch(copper[i], copper[j]) {
                    join(&mut groups, i, j);
                }
            }
        }
        let pads: Vec<(usize, [f64; 2])> = copper
            .iter()
            .enumerate()
            .filter_map(|(index, copper)| match copper {
                Copper::Pad(_, at) => Some((index, *at)),
                _ => None,
            })
            .collect();
        // The shortest line between two groups, until there is one group.
        let mut lines = Vec::new();
        for (i, (a, from)) in pads.iter().enumerate() {
            for (b, to) in &pads[i + 1..] {
                if group(&groups, *a) != group(&groups, *b) {
                    lines.push(((from[0] - to[0]).hypot(from[1] - to[1]), *a, *b, *from, *to));
                }
            }
        }
        lines.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, a, b, from, to) in lines {
            if group(&groups, a) != group(&groups, b) {
                join(&mut groups, a, b);
                rats.push(Rat { a: from, b: to, net });
            }
        }
    }
    rats
}

fn group(groups: &[usize], mut of: usize) -> usize {
    while groups[of] != of {
        of = groups[of];
    }
    of
}

fn join(groups: &mut [usize], a: usize, b: usize) {
    let (a, b) = (group(groups, a), group(groups, b));
    groups[a.max(b)] = a.min(b);
}

/// Whether two pieces of copper of one net are joined where they are.
fn touch(a: Copper, b: Copper) -> bool {
    use Copper::{Pad, Track, Via, Zone};
    [Layer::Fcu, Layer::Bcu].into_iter().any(|layer| {
        if !on(a, layer) || !on(b, layer) {
            return false;
        }
        match (a, b) {
            (Zone(zone), other) | (other, Zone(zone)) => match other {
                Pad(_, at) => inside(at, &zone.polygon),
                Via(via) => inside(via.at, &zone.polygon),
                Track(t) => inside(t.start, &zone.polygon) || inside(t.end, &zone.polygon),
                Zone(_) => false,
            },
            (Pad(pad, at), Pad(other, there)) => {
                track_over_rect(there, there, 0.0, at, sum(pad.extent(), other.extent()))
            }
            (Pad(pad, at), other) | (other, Pad(pad, at)) => {
                let (start, end, width) = line(other);
                track_over_rect(start, end, width, at, pad.extent())
            }
            _ => tracks_touch(line(a), line(b)),
        }
    })
}

fn sum(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

fn on(copper: Copper, layer: Layer) -> bool {
    match copper {
        Copper::Pad(pad, _) => pad_on(pad, layer),
        Copper::Track(track) => track.layer == layer,
        Copper::Via(via) => via.layers.contains(&layer),
        Copper::Zone(zone) => (zone.layer == ZoneLayer::Fcu) == layer.is_top(),
    }
}

/// A track, or a via as a track without length: start, end and width.
fn line(copper: Copper) -> ([f64; 2], [f64; 2], f64) {
    match copper {
        Copper::Track(track) => (track.start, track.end, track.width),
        Copper::Via(via) => (via.at, via.at, via.size),
        Copper::Pad(_, at) => (at, at, 0.0),
        Copper::Zone(_) => unreachable!("a zone is no line"),
    }
}

/// Whether a polygon has `at` in it.
fn inside(at: [f64; 2], polygon: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut before = polygon.last().copied().unwrap_or_default();
    for &corner in polygon {
        if (corner[1] > at[1]) != (before[1] > at[1])
            && at[0]
                < (before[0] - corner[0]) * (at[1] - corner[1]) / (before[1] - corner[1]) + corner[0]
        {
            inside = !inside;
        }
        before = corner;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Net, PadShape};

    fn pad(number: &str, net: usize, at: [f64; 2]) -> Pad {
        Pad {
            number: number.into(),
            smd: true,
            shape: PadShape::Roundrect,
            at,
            rotation: 0.0,
            size: [1.0, 1.0],
            layers: vec![Layer::Fcu],
            drill: None,
            net,
            footprint: String::new(),
        }
    }

    fn board(pads: Vec<(usize, [f64; 2])>) -> Board {
        let mut board = Board {
            nets: vec![
                Net { index: 0, name: String::new() },
                Net { index: 1, name: "A".into() },
                Net { index: 2, name: "B".into() },
            ],
            ..Default::default()
        };
        let mut pads_by_net: BTreeMap<usize, Vec<Pad>> = BTreeMap::new();
        for (net, at) in pads {
            pads_by_net.entry(net).or_default().push(pad("1", net, at));
        }
        for (net, pads) in pads_by_net {
            board.footprints.push(Footprint {
                library_id: "R".into(),
                reference: format!("R{net}"),
                uuid: format!("f{net}"),
                at: [0.0, 0.0],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads,
            });
        }
        board
    }

    #[test]
    fn unconnected_net_gets_a_spanning_tree() {
        // Three pads of net 1, no copper: two ratsnest edges.
        let board = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0]), (1, [0.0, 10.0])]);
        let rats = ratsnest(&board);
        assert_eq!(rats.len(), 2);
        assert!(rats.iter().all(|rat| rat.net == 1));
    }

    #[test]
    fn routed_net_has_no_rats() {
        let mut board = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0])]);
        board.segments.push(Segment {
            start: [0.0, 0.0],
            end: [10.0, 0.0],
            width: 0.25,
            layer: Layer::Fcu,
            net: 1,
        });
        assert!(ratsnest(&board).is_empty());
    }

    fn track(start: [f64; 2], end: [f64; 2], layer: Layer) -> Segment {
        Segment { start, end, width: 0.25, layer, net: 1 }
    }

    #[test]
    fn a_net_routed_in_part_shows_what_is_left() {
        let mut board = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0]), (1, [10.0, 20.0])]);
        board.segments.push(track([0.0, 0.0], [10.0, 0.0], Layer::Fcu));
        let rats = ratsnest(&board);
        assert_eq!(rats.len(), 1);
        assert_eq!((rats[0].a, rats[0].b), ([10.0, 0.0], [10.0, 20.0]), "the shortest way");
    }

    #[test]
    fn copper_joins_only_what_it_reaches() {
        // A track that ends short of the pad, and one under it.
        let mut short = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0])]);
        short.segments.push(track([0.0, 0.0], [8.0, 0.0], Layer::Fcu));
        assert_eq!(ratsnest(&short).len(), 1);
        let mut under = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0])]);
        under.segments.push(track([0.0, 0.0], [10.0, 0.0], Layer::Bcu));
        assert_eq!(ratsnest(&under).len(), 1);
    }

    #[test]
    fn a_way_over_vias_and_the_other_side_counts() {
        let mut board = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0])]);
        board.segments.push(track([0.0, 0.0], [2.0, 0.0], Layer::Fcu));
        board.segments.push(track([2.0, 0.0], [8.0, 0.0], Layer::Bcu));
        board.segments.push(track([8.0, 0.0], [10.0, 0.0], Layer::Fcu));
        assert_eq!(ratsnest(&board).len(), 1, "without vias");
        for x in [2.0, 8.0] {
            let layers = vec![Layer::Fcu, Layer::Bcu];
            board.vias.push(crate::Via { at: [x, 0.0], size: 0.8, drill: 0.4, layers, net: 1 });
        }
        assert!(ratsnest(&board).is_empty());
    }

    #[test]
    fn a_zone_joins_the_pads_in_it() {
        let mut board = board(vec![(1, [0.0, 0.0]), (1, [10.0, 0.0]), (1, [30.0, 0.0])]);
        board.zones.push(crate::Zone {
            net: 1,
            layer: ZoneLayer::Fcu,
            polygon: vec![[-5.0, -5.0], [15.0, -5.0], [15.0, 5.0], [-5.0, 5.0]],
            min_thickness: 0.25,
        });
        assert_eq!(ratsnest(&board).len(), 1);
    }

    #[test]
    fn net_zero_is_never_ratsnested() {
        let board = board(vec![(0, [0.0, 0.0]), (0, [10.0, 0.0])]);
        assert!(ratsnest(&board).is_empty());
    }

    #[test]
    fn footprint_rotation_is_applied() {
        let mut board = board(vec![]);
        board.footprints.push(Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 90.0,
            layer: Layer::Fcu,
            pads: vec![pad("1", 1, [1.0, 0.0]), pad("2", 1, [0.0, 1.0])],
        });
        let rats = ratsnest(&board);
        assert_eq!(rats.len(), 1);
        // Pad 1 lands at board (0, -1); pad 2 at (1, 0).
        assert!((rats[0].a[0] - 0.0).abs() < 1e-9 && (rats[0].a[1] + 1.0).abs() < 1e-9);
        assert!((rats[0].b[0] - 1.0).abs() < 1e-9 && (rats[0].b[1]).abs() < 1e-9);
    }
}