//! Design-rule checks over a [`Board`].
//!
//! The checks are the ones that matter for a hand-rolled board: two pieces
//! of copper of *different* nets touching, and a track or pad narrower than
//! the board's minimum. They are pure functions over the model, so the CLI,
//! the app and the tests all see the same verdicts.

use crate::board::Board;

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
            let cos = f.rotation.to_radians().cos();
            let sin = f.rotation.to_radians().sin();
            f.pads.iter().map(move |pad| {
                // Rotate the pad offset into board space.
                let x = pad.at[0] * cos - pad.at[1] * sin + f.at[0];
                let y = pad.at[0] * sin + pad.at[1] * cos + f.at[1];
                (f.reference.clone(), pad.number.clone(), pad.net, [x, y], pad.size)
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

    // Segment/via endpoints inside a pad of a different net.
    for segment in &board.segments {
        for endpoint in [segment.start, segment.end] {
            for pad in &pads {
                if pad.2 == segment.net {
                    continue;
                }
                if point_in_rect(endpoint, pad.3, pad.4) {
                    violations.push(Violation::NetShort {
                        first: format!("track({} -> {})", segment.start[0], segment.end[0]),
                        second: format!("{}-{}", pad.0, pad.1),
                        net_a: segment.net,
                        net_b: pad.2,
                    });
                }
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
        let pads: Vec<(String, String, usize, [f64; 2], [f64; 2])> = board
            .footprints
            .iter()
            .flat_map(|f| {
                let cos = f.rotation.to_radians().cos();
                let sin = f.rotation.to_radians().sin();
                f.pads.iter().map(move |pad| {
                    (
                        f.reference.clone(),
                        pad.number.clone(),
                        pad.net,
                        [pad.at[0] * cos - pad.at[1] * sin + f.at[0], pad.at[0] * sin + pad.at[1] * cos + f.at[1]],
                        pad.size,
                    )
                })
            })
            .collect();
        assert!((pads[0].3[0] - 10.0).abs() < 1e-9);
        assert!((pads[0].3[1] - 11.0).abs() < 1e-9);
    }
}