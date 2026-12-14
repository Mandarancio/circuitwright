//! Ratsnest: the un-routed connections the view draws as thin lines.
//!
//! A net's pads that are not yet joined by a track are connected by a
//! minimum-spanning tree over their centres, so every pad of the net has a
//! path to every other. The view draws those edges; the DRC does not care
//! about them.

use std::collections::BTreeMap;

use crate::board::{Board, Layer};

/// One ratsnest edge: the two pads it connects, in board coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Rat {
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub net: usize,
}

/// The ratsnest of `board`: one minimum-spanning-tree edge set per net that
/// has more than one pad and no track joining them.
///
/// Pads are placed in board space (footprint origin + rotation applied);
/// tracks and vias count as already-connected nodes, so a net whose pads are
/// all joined by copper produces no edges.
pub fn ratsnest(board: &Board) -> Vec<Rat> {
    // Net index -> pad centres in board space.
    let mut centres: BTreeMap<usize, Vec<[f64; 2]>> = BTreeMap::new();
    for footprint in &board.footprints {
        let cos = footprint.rotation.to_radians().cos();
        let sin = footprint.rotation.to_radians().sin();
        for pad in &footprint.pads {
            let x = pad.at[0] * cos - pad.at[1] * sin + footprint.at[0];
            let y = pad.at[0] * sin + pad.at[1] * cos + footprint.at[1];
            centres.entry(pad.net).or_default().push([x, y]);
        }
    }
    // Nets with copper: tracks and vias.
    let mut routed: std::collections::HashSet<usize> = std::collections::HashSet::new();
    for segment in &board.segments {
        if segment.layer == Layer::Fcu {
            routed.insert(segment.net);
        }
    }
    for via in &board.vias {
        routed.insert(via.net);
    }

    let mut rats = Vec::new();
    for (net, points) in centres {
        // Net 0 is the unconnected net; KiCad does not ratsnest it.
        if net == 0 || points.len() < 2 {
            continue;
        }
        // Every pad of the net is a node; a spanning tree over them is the
        // ratsnest. A net that already has copper (a track on F.Cu or a via)
        // is treated as routed and produces no edges.
        if routed.contains(&net) {
            continue;
        }
        let edges = spanning_tree(&points);
        for (a, b) in edges {
            rats.push(Rat { a: points[a], b: points[b], net });
        }
    }
    rats
}

/// A minimum-spanning tree over `points` (complete graph, Euclidean weights),
/// as index pairs. Prim's algorithm; O(n²) is fine for board-sized nets.
fn spanning_tree(points: &[[f64; 2]]) -> Vec<(usize, usize)> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let mut in_tree = vec![false; n];
    let mut best = vec![(f64::INFINITY, 0usize); n];
    best[0] = (0.0, 0);
    let mut edges = Vec::new();
    for _ in 0..n {
        // Pick the closest node outside the tree.
        let mut next: Option<(usize, f64)> = None;
        for (i, &(d, _)) in best.iter().enumerate() {
            if in_tree[i] {
                continue;
            }
            if next.is_none_or(|(_, best_d)| d < best_d) {
                next = Some((i, d));
            }
        }
        let Some((i, _)) = next else { break };
        in_tree[i] = true;
        let from = best[i].1;
        if i != from {
            edges.push((from, i));
        }
        for (j, point) in points.iter().enumerate() {
            if in_tree[j] {
                continue;
            }
            let d = dist(points[i], *point);
            if d < best[j].0 {
                best[j] = (d, i);
            }
        }
    }
    edges
}

fn dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    (dx * dx + dy * dy).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Layer, Net, Pad, PadShape, Segment};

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
        // Pad 1 lands at board (0, 1); pad 2 at (-1, 0).
        assert!((rats[0].a[0] - 0.0).abs() < 1e-9 && (rats[0].a[1] - 1.0).abs() < 1e-9);
        assert!((rats[0].b[0] + 1.0).abs() < 1e-9 && (rats[0].b[1]).abs() < 1e-9);
    }
}