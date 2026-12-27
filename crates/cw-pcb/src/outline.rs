//! How far a board goes, and the body of one that has no outline.

use crate::Board;

/// The board material around the parts, in millimetres.
const PARTS_MARGIN: f64 = 2.0;
/// The board material around tracks and planes.
const COPPER_MARGIN: f64 = 0.5;

type Corner = [f64; 2];

/// The corners of the box around all pads, tracks, vias and zones.
pub fn bounds(board: &Board) -> Option<(Corner, Corner)> {
    let pads = board.footprints.iter().flat_map(|footprint| {
        footprint.pads.iter().flat_map(|pad| {
            let ([x, y], [w, h]) = (footprint.pad_centre(pad), pad.extent());
            [[x - w / 2.0, y - h / 2.0], [x + w / 2.0, y + h / 2.0]]
        })
    });
    let tracks = board.segments.iter().flat_map(|segment| [segment.start, segment.end]);
    let vias = board.vias.iter().map(|via| via.at);
    let zones = board.zones.iter().flat_map(|zone| zone.polygon.iter().copied());
    around(pads.chain(tracks).chain(vias).chain(zones))
}

/// The corners of the board material a board without an outline gets: around
/// its parts, and a little around copper that goes further. The router stays
/// within the first, so routing does not change it.
pub fn body(board: &Board) -> Option<(Corner, Corner)> {
    let parts = Board { footprints: board.footprints.clone(), ..Board::default() };
    let boxes = [(&parts, PARTS_MARGIN), (board, COPPER_MARGIN)];
    around(boxes.into_iter().filter_map(|(board, by)| Some((bounds(board)?, by))).flat_map(
        |((min, max), by)| [min.map(|low| low - by), max.map(|high| high + by)],
    ))
}

fn around(points: impl Iterator<Item = Corner>) -> Option<(Corner, Corner)> {
    points.fold(None, |found, [x, y]| {
        let (min, max) = found.unwrap_or(([x, y], [x, y]));
        Some(([min[0].min(x), min[1].min(y)], [max[0].max(x), max[1].max(y)]))
    })
}
