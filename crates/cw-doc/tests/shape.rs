//! How large a board is, its holes, and planes that fill a part of it.

use cw_doc::{Lowered, lower};
use cw_pcb::Layer;

fn lowered(board: &str) -> Lowered {
    let code = format!(
        "VCC = 5V\nR1, R2, R3, R4 = 1k\nVCC -- R1 -- a -- R2 -- GND\nVCC -- R3 -- b -- R4 -- GND\n\
         board {{\nplace R1 at 10, 10\nplace R2 at 10, 20\nplace R3 at 40, 10\nplace R4 at 40, 20\n\
         route all 0.25mm\n{board}\n}}\n"
    );
    let (document, problems, _) = cw_lang::parse(&code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    lower(&document).unwrap()
}

fn sound(board: &str) -> cw_pcb::Board {
    let lowered = lowered(board);
    assert!(lowered.warnings.is_empty(), "{board}: {:?}", lowered.warnings);
    lowered.board.unwrap()
}

fn told(board: &str, what: &str) {
    let warnings = lowered(board).warnings;
    assert!(warnings.iter().any(|w| w.message.contains(what)), "{board}: {warnings:?}");
}

fn body(board: &cw_pcb::Board) -> [f64; 4] {
    let (min, max) = cw_pcb::body(board).unwrap();
    [min[0], min[1], max[0], max[1]]
}

fn holes(board: &cw_pcb::Board) -> Vec<(String, [f64; 2], f64)> {
    let holes = board.footprints.iter().filter(|part| part.library_id.starts_with("MountingHole:"));
    holes.map(|part| (part.reference.clone(), part.at, part.pads[0].drill.unwrap())).collect()
}

#[test]
fn a_board_is_as_large_as_the_code_says() {
    assert_eq!(body(&sound("size 50, 30")), [0.0, 0.0, 50.0, 30.0]);
    assert_eq!(body(&sound("size 60mm, 50 at -5, -10 corner 3")), [-5.0, -10.0, 55.0, 40.0]);
    let l = sound("outline 0, 0 to 50, 0 to\n 50, 30 to 0, 30");
    assert_eq!(l.outline.len(), 4);
    assert_eq!(body(&sound("format din_4")), [0.0, 0.0, 68.0, 86.5]);
    assert_eq!(body(&sound("format din_4 rotated 90")), [0.0, 0.0, 86.5, 68.0]);
    assert_eq!(body(&sound("format din_um72 length 55")), [0.0, 0.0, 55.0, 72.0]);
}

#[test]
fn a_standard_board_brings_its_holes() {
    let hat = sound("format raspberry_pi_hat");
    assert_eq!(holes(&hat).len(), 4);
    assert_eq!(holes(&hat)[0], ("H1".into(), [3.5, 3.5], 2.7));
    assert!(holes(&sound("format din_4")).is_empty());
}

#[test]
fn holes_are_in_the_corners_or_where_they_are_said_to_be() {
    let at = |board: &str| holes(&sound(board)).into_iter().map(|h| (h.1, h.2)).collect::<Vec<_>>();
    let four = at("size 50, 30\nholes m3 inset 4");
    assert_eq!(four, [([4.0, 4.0], 3.2), ([46.0, 4.0], 3.2), ([4.0, 26.0], 3.2), ([46.0, 26.0], 3.2)]);
    assert_eq!(at("hole 25, 15 m2.5"), [([25.0, 15.0], 2.7)]);
    assert_eq!(at("hole 25, 15 5mm"), [([25.0, 15.0], 5.0)]);
}

#[test]
fn what_does_not_fit_is_told() {
    told("size 30, 30", "`R3` is not on the board");
    told("size 50, 30\nformat eurocard", "size already");
    told("format eurocrad", "`eurocard`");
    told("format eurocard length 50", "one length");
    told("holes m3", "`size`");
    told("size 50, 30\nholes m17", "`m3`");
    told("size 0, 30", "no room");
}

/// How near the copper comes to the edge.
fn to_edge(board: &cw_pcb::Board) -> f64 {
    let sides = || (0..board.outline.len()).map(|i| (board.outline[i], board.outline[(i + 1) % board.outline.len()]));
    let off = |at: [f64; 2]| {
        let to = |(a, b): ([f64; 2], [f64; 2])| {
            let run = [b[0] - a[0], b[1] - a[1]];
            let t = ((at[0] - a[0]) * run[0] + (at[1] - a[1]) * run[1]) / (run[0] * run[0] + run[1] * run[1]);
            let t = t.clamp(0.0, 1.0);
            (at[0] - a[0] - t * run[0]).hypot(at[1] - a[1] - t * run[1])
        };
        sides().map(to).fold(f64::INFINITY, f64::min)
    };
    let tracks = board.segments.iter().flat_map(|t| [(t.start, t.width), (t.end, t.width)]);
    let vias = board.vias.iter().map(|via| (via.at, via.size));
    let fills = board.zones.iter().flat_map(|zone| zone.fill.iter().flatten().map(|at| (*at, 0.0)));
    tracks.chain(vias).chain(fills).map(|(at, width)| off(at) - width / 2.0).fold(f64::INFINITY, f64::min)
}

#[test]
fn copper_goes_around_a_notch_in_the_board() {
    // Between the two halves there is only a bridge at the bottom.
    let board = sound(
        "plane GND\noutline 0, 0 to 20, 0 to 20, 24 to 30, 24 to 30, 0 to 50, 0 to 50, 30 to 0, 30",
    );
    assert!(cw_pcb::ratsnest(&board).is_empty());
    let off = to_edge(&board);
    assert!(off > cw_pcb::EDGE - 0.01, "{off}");
}

#[test]
fn each_half_can_have_a_plane_of_its_own() {
    let board = sound(
        "size 50, 30\nlayers 4\nplane GND within 0, 0 to 23, 30\nplane VCC within 27, 0 to 50, 30",
    );
    assert!(board.zones.iter().all(|zone| zone.layer == Layer::Inner(1)), "both on the first");
    for (zone, range) in board.zones.iter().zip([0.0..=23.0, 27.0..=50.0]) {
        assert!(!zone.fill.is_empty());
        assert!(zone.fill.iter().flatten().all(|at| range.contains(&at[0])));
    }
    // The parts of the other half are joined all the same.
    assert!(cw_pcb::ratsnest(&board).is_empty());
    assert!(cw_pcb::least_gap(&board).unwrap() >= 0.2 - 1e-6);
    let inner = board.segments.iter().filter(|track| track.layer == Layer::Inner(1));
    assert!(inner.count() == 0 || cw_pcb::least_gap(&board).unwrap() >= 0.2 - 1e-6);
}

#[test]
fn a_small_plane_lies_in_a_large_one() {
    let board = sound("size 50, 30\nlayers 4\nplane GND on inner1\nplane VCC on inner1 within 30, 5 to 48, 15");
    let [gnd, vcc] = &board.zones[..] else { panic!() };
    assert!(gnd.priority < vcc.priority);
    assert!(cw_pcb::ratsnest(&board).is_empty());
    // Apart by the clearance: no corner of the large one is within the
    // small one's region.
    let inside = |at: &[f64; 2]| at[0] > 29.81 && at[0] < 48.19 && at[1] > 4.81 && at[1] < 15.19;
    assert!(!gnd.fill.iter().flatten().any(inside));
    assert!(!vcc.fill.is_empty());
    assert_eq!(cw_pcb::load(&cw_pcb::write_board(&board)).unwrap().zones, board.zones);
}
