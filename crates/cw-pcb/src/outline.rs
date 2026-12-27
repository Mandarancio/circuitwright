//! How far a board goes, its edge, and the body of one that states none.

use crate::geometry::{between_lines, inside, sides};
use crate::{Board, Footprint};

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

/// The corners of the board material: of its outline where it has one, else around
/// its parts, and a little around copper that goes further. The router stays
/// within the first, so routing does not change it.
pub fn body(board: &Board) -> Option<(Corner, Corner)> {
    if board.outline.len() >= 3 {
        return around(board.outline.iter().copied());
    }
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

/// The edge of the board: its outline, or the box around its parts.
pub fn edge(board: &Board) -> Option<Vec<Corner>> {
    if board.outline.len() >= 3 {
        return Some(board.outline.clone());
    }
    let (min, max) = body(board)?;
    Some(vec![min, [max[0], min[1]], max, [min[0], max[1]]])
}

/// The first pad of a part that is not all on the board, if that has an
/// outline: the pad's number.
pub fn outside<'a>(board: &Board, part: &'a Footprint) -> Option<&'a str> {
    if board.outline.len() < 3 {
        return None;
    }
    let off = part.pads.iter().find(|pad| {
        let centre = part.pad_centre(pad);
        let corners = pad.corners().map(|corner| [centre[0] + corner[0], centre[1] + corner[1]]);
        corners.iter().any(|corner| !inside(*corner, &board.outline))
    });
    off.map(|pad| pad.number.as_str())
}

/// What a polygon covers.
pub fn area(polygon: &[Corner]) -> f64 {
    (sides(polygon).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>() / 2.0).abs()
}

/// Whether two polygons have more than their edges in common.
pub fn overlap(a: &[Corner], b: &[Corner]) -> bool {
    let middle = |polygon: &[Corner]| {
        [0, 1].map(|axis| polygon.iter().map(|p| p[axis]).sum::<f64>() / polygon.len() as f64)
    };
    // A little smaller, so that sharing an edge is not enough.
    let centre = middle(a);
    let small: Vec<Corner> =
        a.iter().map(|p| [0, 1].map(|axis| centre[axis] + (p[axis] - centre[axis]) * 0.9999)).collect();
    small.iter().any(|corner| inside(*corner, b))
        || b.iter().any(|corner| inside(*corner, &small))
        || inside(middle(b), &small)
        || sides(&small).any(|side| sides(b).any(|other| between_lines(side, other) == 0.0))
}
