//! Design-rule checks over a [`Board`].
//!
//! The checks are the ones that matter for a hand-rolled board: two pieces
//! of copper of *different* nets touching, and a track or pad narrower than
//! the board's minimum. They are pure functions over the model, so the CLI,
//! the app and the tests all see the same verdicts.

use crate::board::{Board, Layer, Pad};

/// One kind of violation the checker can report.
#[derive(Debug, Clone, PartialEq)]
pub enum Violation {
    /// Two pieces of copper on different nets touch.
    NetShort { first: String, second: String, net_a: usize, net_b: usize },
    /// A track is narrower than the board's minimum track width.
    TrackTooThin { index: usize, width: f64, minimum: f64 },
    /// A pad is smaller than the board's minimum pad size.
    PadTooSmall { reference: String, number: String, width: f64, height: f64, minimum: f64 },
}

impl std::fmt::Display for Violation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Violation::NetShort { first, second, net_a, net_b } => write!(
                f,
                "short: {first} (net {net_a}) touches {second} (net {net_b})"
            ),
            Violation::TrackTooThin { index, width, minimum } => {
                write!(f, "track {index} is {width} mm wide, minimum is {minimum} mm")
            }
            Violation::PadTooSmall { reference, number, width, height, minimum } => write!(
                f,
                "pad {reference}.{number} is {width}x{height} mm, minimum is {minimum} mm"
            ),
        }
    }
}

/// A named check with its verdicts, for the DRC panel and the CLI.
#[derive(Debug, Clone, PartialEq)]
pub struct DrcCheck {
    pub name: &'static str,
    pub violations: Vec<Violation>,
}

impl DrcCheck {
    /// Whether the check passed: no violations.
    pub fn clean(&self) -> bool {
        self.violations.is_empty()
    }
}

/// Runs every check over `board`.
pub fn run_drc(board: &Board, min_track_width: f64, min_pad: f64) -> Vec<DrcCheck> {
    vec![
        nets_check(board),
        track_width_check(board, min_track_width),
        pad_size_check(board, min_pad),
    ]
}

/// Two pieces of copper of different nets that touch.
///
/// The board model holds pads (in footprint-local coordinates, rotated into
/// board space by the view), segments and vias. The short check works on
/// the *board-space* geometry: a segment or via endpoint that lies inside a
/// pad's rectangle (or another segment/via's endpoint) on a different net is
/// a short. Pads on different footprints that overlap are also a short.
fn nets_check(board: &Board) -> DrcCheck {
    let mut violations = Vec::new();
    // Board-space pad rectangles: (reference, number, net, centre, half-size).
    let pads: Vec<(String, String, usize, [f64; 2], [f64; 2])> = board
        .footprints
        .iter()
        .flat_map(|f| {
            f.pads.iter().map(move |pad| {
                (f.reference.clone(), pad.number.clone(), pad.net, f.pad_centre(pad), pad.extent())
            })
        })
        .collect();

    // Pad-vs-pad on different footprints.
    for (i, a) in pads.iter().enumerate() {
        for b in pads.iter().skip(i + 1) {
            if a.2 == b.2 {
                continue; // same net, fine
            }
            if a.0 == b.0 {
                continue; // same footprint, fine (adjacent pads are normal)
            }
            if rects_overlap(a.3, a.4, b.3, b.4) {
                violations.push(Violation::NetShort {
                    first: format!("{}-{}", a.0, a.1),
                    second: format!("{}-{}", b.0, b.1),
                    net_a: a.2,
                    net_b: b.2,
                });
            }
        }
    }

    // Tracks over pads and over tracks of a different net.
    let name = |track: &crate::board::Segment| {
        let ([x0, y0], [x1, y1]) = (track.start, track.end);
        format!("track from ({x0}, {y0}) to ({x1}, {y1})")
    };
    for (index, track) in board.segments.iter().enumerate() {
        for footprint in &board.footprints {
            for pad in &footprint.pads {
                let (centre, size) = (footprint.pad_centre(pad), pad.extent());
                if pad.net != track.net
                    && pad_on(pad, track.layer)
                    && track_over_rect(track.start, track.end, track.width, centre, size)
                {
                    violations.push(Violation::NetShort {
                        first: name(track),
                        second: format!("{}-{}", footprint.reference, pad.number),
                        net_a: track.net,
                        net_b: pad.net,
                    });
                }
            }
        }
        for other in &board.segments[index + 1..] {
            let ends = |t: &crate::board::Segment| (t.start, t.end, t.width);
            if other.net != track.net
                && other.layer == track.layer
                && tracks_touch(ends(track), ends(other))
            {
                violations.push(Violation::NetShort {
                    first: name(track),
                    second: name(other),
                    net_a: track.net,
                    net_b: other.net,
                });
            }
        }
    }
    for via in &board.vias {
        for pad in &pads {
            if pad.2 == via.net {
                continue;
            }
            if point_in_rect(via.at, pad.3, pad.4) {
                violations.push(Violation::NetShort {
                    first: format!("via at {}", via.at[0]),
                    second: format!("{}-{}", pad.0, pad.1),
                    net_a: via.net,
                    net_b: pad.2,
                });
            }
        }
    }

    DrcCheck { name: "nets", violations }
}

/// Whether a pad has copper on `layer`.
pub(crate) fn pad_on(pad: &Pad, layer: Layer) -> bool {
    pad.drill.is_some() || pad.layers.contains(&layer)
}

/// Whether a track `width` wide touches a rectangle. The track's round ends
/// are taken as square.
pub(crate) fn track_over_rect(
    start: [f64; 2],
    end: [f64; 2],
    width: f64,
    centre: [f64; 2],
    size: [f64; 2],
) -> bool {
    // The part of the track within the rectangle's reach, axis by axis.
    let (mut from, mut to) = (0.0_f64, 1.0_f64);
    for axis in 0..2 {
        let reach = (size[axis] + width) / 2.0 - 1e-9;
        let (offset, run) = (start[axis] - centre[axis], end[axis] - start[axis]);
        if run.abs() < 1e-12 {
            if offset.abs() >= reach {
                return false;
            }
            continue;
        }
        let (a, b) = ((-reach - offset) / run, (reach - offset) / run);
        from = from.max(a.min(b));
        to = to.min(a.max(b));
    }
    from < to
}

/// Whether two tracks, as start, end and width, touch.
pub(crate) fn tracks_touch(
    a: ([f64; 2], [f64; 2], f64),
    b: ([f64; 2], [f64; 2], f64),
) -> bool {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    if side(a.0, a.1, b.0) * side(a.0, a.1, b.1) < 0.0
        && side(b.0, b.1, a.0) * side(b.0, b.1, a.1) < 0.0
    {
        return true;
    }
    // Apart, they are nearest at an end of one of them.
    let gap = |p: [f64; 2], from: [f64; 2], to: [f64; 2]| {
        let run = [to[0] - from[0], to[1] - from[1]];
        let length = run[0] * run[0] + run[1] * run[1];
        let along = (p[0] - from[0]) * run[0] + (p[1] - from[1]) * run[1];
        let t = if length > 0.0 { (along / length).clamp(0.0, 1.0) } else { 0.0 };
        (p[0] - from[0] - t * run[0]).hypot(p[1] - from[1] - t * run[1])
    };
    let nearest = [gap(a.0, b.0, b.1), gap(a.1, b.0, b.1), gap(b.0, a.0, a.1), gap(b.1, a.0, a.1)]
        .into_iter()
        .fold(f64::INFINITY, f64::min);
    nearest < (a.2 + b.2) / 2.0 - 1e-9
}

/// Tracks narrower than the minimum.
fn track_width_check(board: &Board, min_track_width: f64) -> DrcCheck {
    let violations = board
        .segments
        .iter()
        .enumerate()
        .filter(|(_, segment)| segment.width < min_track_width)
        .map(|(index, segment)| Violation::TrackTooThin {
            index,
            width: segment.width,
            minimum: min_track_width,
        })
        .collect();
    DrcCheck { name: "track_width", violations }
}

/// Pads smaller than the minimum size.
fn pad_size_check(board: &Board, min_pad: f64) -> DrcCheck {
    let violations = board
        .footprints
        .iter()
        .flat_map(|f| {
            f.pads.iter().filter(|pad| pad.size[0] < min_pad || pad.size[1] < min_pad).map(
                move |pad| Violation::PadTooSmall {
                    reference: f.reference.clone(),
                    number: pad.number.clone(),
                    width: pad.size[0],
                    height: pad.size[1],
                    minimum: min_pad,
                },
            )
        })
        .collect();
    DrcCheck { name: "pad_size", violations }
}

/// Whether two axis-aligned rectangles overlap.
fn rects_overlap(a_centre: [f64; 2], a_size: [f64; 2], b_centre: [f64; 2], b_size: [f64; 2]) -> bool {
    (a_centre[0] - b_centre[0]).abs() * 2.0 < a_size[0] + b_size[0]
        && (a_centre[1] - b_centre[1]).abs() * 2.0 < a_size[1] + b_size[1]
}

/// Whether `point` lies inside the rectangle centred on `centre` with
/// `size`.
fn point_in_rect(point: [f64; 2], centre: [f64; 2], size: [f64; 2]) -> bool {
    (point[0] - centre[0]).abs() <= size[0] / 2.0 && (point[1] - centre[1]).abs() <= size[1] / 2.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Layer, Net, Pad, PadShape, Segment, Via};

    fn pad(reference: &str, number: &str, net: usize, at: [f64; 2]) -> Pad {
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
            footprint: reference.into(),
        }
    }

    fn board_with(footprints: Vec<Footprint>) -> Board {
        Board {
            nets: vec![
                Net { index: 0, name: String::new() },
                Net { index: 1, name: "A".into() },
                Net { index: 2, name: "B".into() },
            ],
            footprints,
            ..Default::default()
        }
    }

    #[test]
    fn clean_board_passes_every_check() {
        let board = board_with(vec![Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0]), pad("R1", "2", 2, [2.0, 0.0])],
        }]);
        let checks = run_drc(&board, 0.2, 0.5);
        assert!(checks.iter().all(DrcCheck::clean), "{checks:?}");
    }

    #[test]
    fn overlapping_pads_on_different_nets_short() {
        let board = board_with(vec![
            Footprint {
                library_id: "R".into(),
                reference: "R1".into(),
                uuid: "f1".into(),
                at: [0.0, 0.0],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
            },
            Footprint {
                library_id: "C".into(),
                reference: "C1".into(),
                uuid: "f2".into(),
                at: [0.5, 0.0],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads: vec![pad("C1", "1", 2, [0.0, 0.0])],
            },
        ]);
        let checks = run_drc(&board, 0.2, 0.5);
        let nets = &checks[0];
        assert_eq!(nets.violations.len(), 1);
        assert!(matches!(&nets.violations[0], Violation::NetShort { .. }));
    }

    #[test]
    fn thin_track_and_small_pad_flag() {
        let mut board = board_with(vec![Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
        }]);
        board.segments.push(Segment {
            start: [0.0, 0.0],
            end: [1.0, 0.0],
            width: 0.1,
            layer: Layer::Fcu,
            net: 1,
        });
        board.footprints[0].pads[0].size = [0.2, 0.2];
        let checks = run_drc(&board, 0.2, 0.5);
        assert!(!checks[1].clean());
        assert!(!checks[2].clean());
    }

    #[test]
    fn via_in_wrong_net_pad_shorts() {
        let mut board = board_with(vec![Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [5.0, 5.0])],
        }]);
        board.vias.push(Via {
            at: [5.0, 5.0],
            size: 0.6,
            drill: 0.3,
            layers: vec![Layer::Fcu],
            net: 2,
        });
        let checks = run_drc(&board, 0.2, 0.5);
        assert!(!checks[0].clean());
    }

    /// A track over the middle of a pad, with both of its ends elsewhere.
    fn crossing(layer: crate::Layer) -> Board {
        let mut board = board_with(vec![Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [10.0, 10.0],
            rotation: 0.0,
            layer: crate::Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
        }]);
        board.segments.push(crate::Segment {
            start: [0.0, 10.0],
            end: [20.0, 10.0],
            width: 0.25,
            layer,
            net: 2,
        });
        board
    }

    #[test]
    fn a_track_across_a_pad_of_another_net_shorts() {
        assert_eq!(nets_check(&crossing(crate::Layer::Fcu)).violations.len(), 1);
    }

    #[test]
    fn a_track_on_the_other_side_of_the_board_does_not() {
        assert!(nets_check(&crossing(crate::Layer::Bcu)).clean());
    }

    #[test]
    fn crossing_tracks_of_two_nets_short() {
        let mut board = crossing(crate::Layer::Bcu);
        let mut other = board.segments[0].clone();
        (other.start, other.end, other.net) = ([5.0, 0.0], [5.0, 20.0], 1);
        board.segments.push(other);
        assert_eq!(nets_check(&board).violations.len(), 1);
    }

    #[test]
    fn rotation_places_pads_in_board_space() {
        // A footprint rotated 90°: pad at local (1, 0) lands at board
        // (0, 1) relative to the footprint origin.
        let board = board_with(vec![Footprint {
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [10.0, 10.0],
            rotation: 90.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [1.0, 0.0])],
        }]);
        let footprint = &board.footprints[0];
        let centre = footprint.pad_centre(&footprint.pads[0]);
        // Counter-clockwise with y down: right turns to up.
        assert!((centre[0] - 10.0).abs() < 1e-9);
        assert!((centre[1] - 9.0).abs() < 1e-9);
    }
}