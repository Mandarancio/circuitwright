//! Design-rule checks over a [`Board`].
//!
//! The checks are the ones that matter for a hand-rolled board: two pieces
//! of copper of *different* nets touching, and a track or pad narrower than
//! the board's minimum. They are pure functions over the model, so the CLI,
//! the app and the tests all see the same verdicts.

use crate::board::{Board, Footprint, Layer, Pad, Via};
use crate::geometry::{between_lines, inside, line_to_copper, sides};

/// One kind of violation the checker can report.
#[derive(Debug, Clone, PartialEq)]
pub enum Violation {
    /// Two pieces of copper on different nets touch.
    NetShort { first: String, second: String, net_a: usize, net_b: usize },
    /// A track is narrower than the board's minimum track width.
    TrackTooThin { index: usize, width: f64, minimum: f64 },
    /// A track or a via is where there is to be none.
    KeptOut { what: String },
    /// Copper is nearer to another net than one of the two, or an area, asks
    /// for.
    TooNear { what: String, other: String, gap: f64, least: f64 },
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
            Violation::KeptOut { what } => write!(f, "{what} is in an area to be kept free of it (`keepout`)"),
            Violation::TooNear { what, other, gap, least } => {
                write!(f, "{what} is {gap:.3} mm from {other}: it has to keep {least} mm")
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
        keepout_check(board),
        spacing_check(board),
    ]
}

/// Tracks and vias too near to others, where a net or an area asks for a
/// distance of its own.
fn spacing_check(board: &Board) -> DrcCheck {
    let mut violations = Vec::new();
    let own = |net: usize| board.spacing.iter().any(|own| own.0 == net);
    let areas = board.areas.iter().any(|area| area.clearance.is_some());
    let layers = board.copper();
    let tracks = board.segments.iter().map(|t| ((t.start, t.end), t.width, vec![t.layer], t.net));
    let through = |via: &Via| layers.iter().copied().filter(|layer| via.on(*layer)).collect::<Vec<Layer>>();
    let vias = board.vias.iter().map(|v| ((v.at, v.at), v.size, through(v), v.net));
    let copper: Vec<_> = tracks.chain(vias).filter(|_| areas || !board.spacing.is_empty()).collect();
    let mut tell = |net: usize, line: ([f64; 2], [f64; 2]), other: usize, at: String, gap: f64, on: &mut dyn Iterator<Item = Layer>| {
        // Copper that is on no layer together may cross.
        let Some(least) = on.map(|layer| board.clearance([net, other], line, layer, 0.0)).reduce(f64::max) else {
            return;
        };
        // As much as KiCad overlooks, too.
        if gap < least - 1e-3 {
            let what = format!("the copper of {} at ({:.2}, {:.2})", board.net_name(net), line.0[0], line.0[1]);
            violations.push(Violation::TooNear { what, other: at, gap: gap.max(0.0), least });
        }
    };
    for (i, (line, width, layers, net)) in copper.iter().enumerate() {
        for (other, other_width, other_layers, other_net) in &copper[i + 1..] {
            if net == other_net || !(areas || own(*net) || own(*other_net)) {
                continue;
            }
            let mut on = layers.iter().copied().filter(|layer| other_layers.contains(layer));
            let gap = between_lines(*line, *other) - (width + other_width) / 2.0;
            tell(*net, *line, *other_net, format!("that of {}", board.net_name(*other_net)), gap, &mut on);
        }
        for (footprint, pad) in board.pads() {
            if *net == pad.net || !(areas || own(*net) || own(pad.net)) {
                continue;
            }
            let mut on = layers.iter().copied().filter(|layer| pad_on(pad, *layer));
            let gap = line_to_copper(line.0, line.1, pad, footprint.pad_centre(pad)) - width / 2.0;
            tell(*net, *line, pad.net, format!("pad {} of {}", pad.number, footprint.reference), gap, &mut on);
        }
    }
    DrcCheck { name: "Clearance", violations }
}

/// Tracks and vias in areas that are to be free of them.
fn keepout_check(board: &Board) -> DrcCheck {
    let mut violations = Vec::new();
    for area in board.bare_areas() {
        let tracks = board.segments.iter().filter(|t| area.bars_track((t.start, t.end), t.width, t.layer));
        violations.extend(tracks.map(|track| {
            let ([x0, y0], [x1, y1]) = (track.start, track.end);
            Violation::KeptOut { what: format!("track from ({x0}, {y0}) to ({x1}, {y1})") }
        }));
        let vias = board.vias.iter().filter(|via| area.bars_via(via.at, via.size));
        violations.extend(vias.map(|via| Violation::KeptOut { what: format!("via at ({}, {})", via.at[0], via.at[1]) }));
    }
    DrcCheck { name: "Keep-out areas", violations }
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
    type Rectangle = (String, String, usize, [f64; 2], [f64; 2]);
    let pads: Vec<Rectangle> = board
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
                if pad.net != track.net
                    && pad_on(pad, track.layer)
                    && track_on_pad((track.start, track.end, track.width), footprint, pad)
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
    // Vias as tracks without length, over pads, tracks and other vias.
    for (index, via) in board.vias.iter().enumerate() {
        let spot = (via.at, via.at, via.size);
        let place = |via: &crate::board::Via| format!("via at ({}, {})", via.at[0], via.at[1]);
        let mut short = |second: String, net: usize| {
            violations.push(Violation::NetShort {
                first: place(via),
                second,
                net_a: via.net,
                net_b: net,
            });
        };
        for (footprint, pad) in board.pads() {
            let shared = [Layer::Fcu, Layer::Bcu].iter().any(|layer| via.on(*layer) && pad_on(pad, *layer));
            if pad.net != via.net && shared && track_on_pad(spot, footprint, pad) {
                short(format!("{}-{}", footprint.reference, pad.number), pad.net);
            }
        }
        for track in &board.segments {
            if track.net != via.net
                && via.on(track.layer)
                && tracks_touch(spot, (track.start, track.end, track.width))
            {
                short(name(track), track.net);
            }
        }
        for other in &board.vias[index + 1..] {
            if other.net != via.net && tracks_touch(spot, (other.at, other.at, other.size)) {
                short(place(other), other.net);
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
    between_lines((a.0, a.1), (b.0, b.1)) < (a.2 + b.2) / 2.0 - 1e-9
}

/// Whether a track touches a pad.
pub(crate) fn track_on_pad(
    track: ([f64; 2], [f64; 2], f64),
    footprint: &Footprint,
    pad: &Pad,
) -> bool {
    line_to_copper(track.0, track.1, pad, footprint.pad_centre(pad)) < track.2 / 2.0 - 1e-9
}

/// What a piece of copper is too near to.
#[derive(Debug, Clone, PartialEq)]
pub enum Obstacle {
    Pad { reference: String, number: String },
    /// A track or a via, by its net.
    Net(usize),
    Edge,
}

/// What is nearest to a track of `net` from `from` to `to` on `layers`, of
/// all that is not of that net, and how far away. A via is a track without
/// length. Nearest is what most falls short of the distance that is to be
/// kept, `usual` where nothing says otherwise, which comes last.
pub fn nearest(
    board: &Board,
    net: usize,
    (from, to): ([f64; 2], [f64; 2]),
    width: f64,
    layers: &[Layer],
    usual: f64,
) -> Option<(Obstacle, f64, f64)> {
    let on = |has: &dyn Fn(Layer) -> bool| layers.iter().any(|layer| has(*layer));
    let least = |other: usize, has: &dyn Fn(Layer) -> bool| {
        let shared = layers.iter().filter(|layer| has(**layer));
        shared.map(|layer| board.clearance([net, other], (from, to), *layer, usual)).fold(0.0, f64::max)
    };
    let gap = |line: ([f64; 2], [f64; 2]), other: f64| {
        between_lines((from, to), line) - (width + other) / 2.0
    };
    let pads = board.pads().filter(|(_, pad)| pad.net != net && on(&|layer| pad_on(pad, layer)));
    let pads = pads.map(|(footprint, pad)| {
        let (reference, number) = (footprint.reference.clone(), pad.number.clone());
        let off = line_to_copper(from, to, pad, footprint.pad_centre(pad)) - width / 2.0;
        (Obstacle::Pad { reference, number }, off, least(pad.net, &|layer| pad_on(pad, layer)))
    });
    let tracks = board.segments.iter().filter(|other| other.net != net && on(&|layer| other.layer == layer));
    let tracks = tracks.map(|other| {
        (Obstacle::Net(other.net), gap((other.start, other.end), other.width), least(other.net, &|layer| other.layer == layer))
    });
    let vias = board.vias.iter().filter(|via| via.net != net && on(&|layer| via.on(layer)));
    let vias = vias.map(|via| {
        (Obstacle::Net(via.net), gap((via.at, via.at), via.size), least(via.net, &|layer| via.on(layer)))
    });
    let edge = (board.outline.len() >= 3).then(|| {
        let outside = !inside(from, &board.outline) || !inside(to, &board.outline);
        let off = sides(&board.outline).map(|side| gap(side, 0.0)).fold(f64::INFINITY, f64::min);
        (Obstacle::Edge, if outside { -1.0 } else { off }, crate::EDGE)
    });
    pads.chain(tracks).chain(vias).chain(edge).min_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2)))
}

/// The least distance between copper of different nets where a track, a via
/// or a plane is one of the two; `None` when there is no such pair.
pub fn least_gap(board: &Board) -> Option<f64> {
    type Line = ([f64; 2], [f64; 2]);
    let layers = board.copper();
    let tracks = board.segments.iter().map(|t| ((t.start, t.end), t.width, vec![t.layer], t.net));
    let through =
        |via: &Via| layers.iter().copied().filter(|layer| via.on(*layer)).collect::<Vec<Layer>>();
    let vias = board.vias.iter().map(|v| ((v.at, v.at), v.size, through(v), v.net));
    let copper: Vec<(Line, f64, Vec<Layer>, usize)> = tracks.chain(vias).collect();
    let mut least: Option<f64> = None;
    let mut near = |gap: f64| least = Some(least.map_or(gap, |least| least.min(gap)));
    for (i, (line, width, layers, net)) in copper.iter().enumerate() {
        for (other, other_width, other_layers, other_net) in &copper[i + 1..] {
            if net != other_net && layers.iter().any(|layer| other_layers.contains(layer)) {
                near((between_lines(*line, *other) - (width + other_width) / 2.0).max(0.0));
            }
        }
        for (footprint, pad) in board.pads() {
            if *net != pad.net && layers.iter().any(|layer| pad_on(pad, *layer)) {
                let centre = footprint.pad_centre(pad);
                near((line_to_copper(line.0, line.1, pad, centre) - width / 2.0).max(0.0));
            }
        }
    }
    for zone in &board.zones {
        for polygon in &zone.fill {
            let sides = || (0..polygon.len()).map(|i| (polygon[i], polygon[(i + 1) % polygon.len()]));
            for (line, width, layers, net) in &copper {
                if *net == zone.net || !layers.contains(&zone.layer) {
                    continue;
                }
                let within = inside(line.0, polygon) || inside(line.1, polygon);
                let off = sides().map(|side| between_lines(side, *line)).fold(f64::INFINITY, f64::min);
                near(if within { 0.0 } else { (off - width / 2.0).max(0.0) });
            }
            for (footprint, pad) in board.pads() {
                if pad.net == zone.net || !pad_on(pad, zone.layer) {
                    continue;
                }
                let centre = footprint.pad_centre(pad);
                let off = sides().map(|side| line_to_copper(side.0, side.1, pad, centre));
                let off = off.fold(f64::INFINITY, f64::min);
                near(if inside(centre, polygon) { 0.0 } else { off });
            }
        }
    }
    least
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::{Footprint, Layer, Net, Pad, PadShape, Segment, Via};

    fn pad(reference: &str, number: &str, net: usize, at: [f64; 2]) -> Pad {
        Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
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
            windows: Vec::new(),
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0]), pad("R1", "2", 2, [2.0, 0.0])],
            models: Vec::new(),
            keepouts: Vec::new(),
        }]);
        let checks = run_drc(&board, 0.2, 0.5);
        assert!(checks.iter().all(DrcCheck::clean), "{checks:?}");
    }

    #[test]
    fn overlapping_pads_on_different_nets_short() {
        let board = board_with(vec![
            Footprint {
                windows: Vec::new(),
                library_id: "R".into(),
                reference: "R1".into(),
                uuid: "f1".into(),
                at: [0.0, 0.0],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
                models: Vec::new(),
                keepouts: Vec::new(),
            },
            Footprint {
                windows: Vec::new(),
                library_id: "C".into(),
                reference: "C1".into(),
                uuid: "f2".into(),
                at: [0.5, 0.0],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads: vec![pad("C1", "1", 2, [0.0, 0.0])],
                models: Vec::new(),
                keepouts: Vec::new(),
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
            windows: Vec::new(),
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
            models: Vec::new(),
            keepouts: Vec::new(),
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
            windows: Vec::new(),
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [0.0, 0.0],
            rotation: 0.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [5.0, 5.0])],
            models: Vec::new(),
            keepouts: Vec::new(),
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
            windows: Vec::new(),
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [10.0, 10.0],
            rotation: 0.0,
            layer: crate::Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [0.0, 0.0])],
            models: Vec::new(),
            keepouts: Vec::new(),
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
            windows: Vec::new(),
            library_id: "R".into(),
            reference: "R1".into(),
            uuid: "f1".into(),
            at: [10.0, 10.0],
            rotation: 90.0,
            layer: Layer::Fcu,
            pads: vec![pad("R1", "1", 1, [1.0, 0.0])],
            models: Vec::new(),
            keepouts: Vec::new(),
        }]);
        let footprint = &board.footprints[0];
        let centre = footprint.pad_centre(&footprint.pads[0]);
        // Counter-clockwise with y down: right turns to up.
        assert!((centre[0] - 10.0).abs() < 1e-9);
        assert!((centre[1] - 9.0).abs() < 1e-9);
    }
}