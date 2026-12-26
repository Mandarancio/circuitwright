//! Simple tracks for a net: straight where that is clear of the other
//! nets, around them in square turns where it is not.

use crate::board::{Footprint, Layer, Pad, Segment};
use crate::drc::{pad_on, track_over_rect, tracks_touch};

/// The least copper keeps from another net's, in millimetres.
const CLEARANCE: f64 = 0.2;
/// How far apart, and how far out, the ways around are tried.
const DETOUR_STEP: f64 = 0.5;
const DETOURS: usize = 40;

/// Tracks `width` wide joining the pads of `net`, clear of the pads and of
/// the tracks in `segments` of every other net. A pad no clear way leads
/// to is left out, for the ratsnest to show.
pub fn route(
    footprints: &[Footprint],
    segments: &[Segment],
    net: usize,
    width: f64,
) -> Vec<Segment> {
    let pads: Vec<(&Footprint, &Pad)> = footprints
        .iter()
        .flat_map(|footprint| footprint.pads.iter().map(move |pad| (footprint, pad)))
        .collect();
    let clear = |path: &[[f64; 2]], layer: Layer| {
        path.windows(2).all(|leg| {
            let room = width + 2.0 * CLEARANCE;
            let pads = pads.iter().filter(|(_, pad)| pad.net != net && pad_on(pad, layer));
            let tracks = segments.iter().filter(|track| track.net != net && track.layer == layer);
            !pads.into_iter().any(|(footprint, pad)| {
                track_over_rect(leg[0], leg[1], room, footprint.pad_centre(pad), pad.extent())
            }) && !tracks
                .into_iter()
                .any(|track| tracks_touch((leg[0], leg[1], room), (track.start, track.end, track.width)))
        })
    };

    let mut left: Vec<(&Footprint, &Pad)> =
        pads.iter().copied().filter(|(_, pad)| pad.net == net).collect();
    if left.is_empty() {
        return Vec::new();
    }
    let mut joined = vec![left.remove(0)];
    let mut tracks = Vec::new();
    // The nearest pad to those joined, each time, that can be reached.
    loop {
        let mut pairs: Vec<(f64, usize, usize)> = Vec::new();
        for (i, (f, a)) in joined.iter().enumerate() {
            for (j, (g, b)) in left.iter().enumerate() {
                let ([ax, ay], [bx, by]) = (f.pad_centre(a), g.pad_centre(b));
                pairs.push(((ax - bx).hypot(ay - by), i, j));
            }
        }
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let found = pairs.into_iter().find_map(|(_, i, j)| {
            let ((f, a), (g, b)) = (joined[i], left[j]);
            [Layer::Fcu, Layer::Bcu]
                .into_iter()
                .filter(|layer| pad_on(a, *layer) && pad_on(b, *layer))
                .find_map(|layer| {
                    let path = ways(f.pad_centre(a), g.pad_centre(b))
                        .find(|path| clear(path, layer))?;
                    Some((j, layer, path))
                })
        });
        let Some((j, layer, path)) = found else {
            return tracks;
        };
        joined.push(left.remove(j));
        tracks.extend(
            path.windows(2)
                .filter(|leg| leg[0] != leg[1])
                .map(|leg| Segment { start: leg[0], end: leg[1], width, layer, net }),
        );
    }
}

/// The ways from `a` to `b`, the plainest first.
fn ways(a: [f64; 2], b: [f64; 2]) -> impl Iterator<Item = Vec<[f64; 2]>> {
    let direct = [vec![a, b], vec![a, [b[0], a[1]], b], vec![a, [a[0], b[1]], b]];
    let around = (1..=DETOURS).flat_map(move |i| {
        let out = i as f64 * DETOUR_STEP;
        let (low_y, high_y) = (a[1].min(b[1]) - out, a[1].max(b[1]) + out);
        let (low_x, high_x) = (a[0].min(b[0]) - out, a[0].max(b[0]) + out);
        [
            vec![a, [a[0], low_y], [b[0], low_y], b],
            vec![a, [a[0], high_y], [b[0], high_y], b],
            vec![a, [low_x, a[1]], [low_x, b[1]], b],
            vec![a, [high_x, a[1]], [high_x, b[1]], b],
        ]
    });
    direct.into_iter().chain(around)
}
