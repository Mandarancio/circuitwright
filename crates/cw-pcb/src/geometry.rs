//! Distances between pieces of copper, in millimetres.

use crate::board::{Pad, PadShape, rotated};

/// How far `point` is from the line from `from` to `to`.
pub(crate) fn to_line(point: [f64; 2], from: [f64; 2], to: [f64; 2]) -> f64 {
    let run = [to[0] - from[0], to[1] - from[1]];
    let length = run[0] * run[0] + run[1] * run[1];
    let along = (point[0] - from[0]) * run[0] + (point[1] - from[1]) * run[1];
    let t = if length > 0.0 { (along / length).clamp(0.0, 1.0) } else { 0.0 };
    (point[0] - from[0] - t * run[0]).hypot(point[1] - from[1] - t * run[1])
}

/// How far two lines are apart; 0 when they cross.
pub(crate) fn between_lines(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> f64 {
    let side = |p: [f64; 2], q: [f64; 2], r: [f64; 2]| {
        (q[0] - p[0]) * (r[1] - p[1]) - (q[1] - p[1]) * (r[0] - p[0])
    };
    if side(a.0, a.1, b.0) * side(a.0, a.1, b.1) < 0.0
        && side(b.0, b.1, a.0) * side(b.0, b.1, a.1) < 0.0
    {
        return 0.0;
    }
    // Apart, they are nearest at an end of one of them.
    [to_line(a.0, b.0, b.1), to_line(a.1, b.0, b.1), to_line(b.0, a.0, a.1), to_line(b.1, a.0, a.1)]
        .into_iter()
        .fold(f64::INFINITY, f64::min)
}

/// How far the line from `from` to `to` is from the copper of a pad, whose
/// centre is at `centre`; 0 when it runs over it. One with round corners is
/// taken as a rectangle, which keeps the router a little further away than it has to be.
pub(crate) fn line_to_pad(from: [f64; 2], to: [f64; 2], pad: &Pad, centre: [f64; 2]) -> f64 {
    let local = |p: [f64; 2]| rotated([p[0] - centre[0], p[1] - centre[1]], -pad.rotation);
    let (from, to) = (local(from), local(to));
    let own = pad.own.iter().map(|shape| match inside(from, shape) || inside(to, shape) {
        true => 0.0,
        false => sides(shape).map(|side| between_lines((from, to), side)).fold(f64::INFINITY, f64::min),
    });
    own.fold(to_box(from, to, pad), f64::min)
}

/// The distance to a pad at 0, 0 that is not turned, without what it has
/// besides its rectangle.
fn to_box(from: [f64; 2], to: [f64; 2], pad: &Pad) -> f64 {
    let [w, h] = [pad.size[0] / 2.0, pad.size[1] / 2.0];
    if matches!(pad.shape, PadShape::Round | PadShape::Oval) {
        // A line as wide as the pad is narrow.
        let round = w.min(h);
        let (x, y) = (w - round, h - round);
        return (between_lines((from, to), ([-x, -y], [x, y])) - round).max(0.0);
    }
    let within = |p: [f64; 2]| p[0].abs() <= w && p[1].abs() <= h;
    if within(from) || within(to) {
        return 0.0;
    }
    let corners = [[-w, -h], [w, -h], [w, h], [-w, h]];
    (0..4)
        .map(|i| between_lines((from, to), (corners[i], corners[(i + 1) % 4])))
        .fold(f64::INFINITY, f64::min)
}

/// The same, with round corners as they are.
pub(crate) fn line_to_copper(from: [f64; 2], to: [f64; 2], pad: &Pad, centre: [f64; 2]) -> f64 {
    if pad.shape != PadShape::Roundrect {
        return line_to_pad(from, to, pad, centre);
    }
    // A smaller rectangle with a line around it.
    let round = pad.size[0].min(pad.size[1]) * pad.round.unwrap_or(Pad::ROUND).clamp(0.0, 0.5);
    let core = Pad { size: pad.size.map(|side| side - 2.0 * round), ..pad.clone() };
    (line_to_pad(from, to, &core, centre) - round).max(0.0)
}

/// The sides of a polygon.
pub(crate) fn sides(polygon: &[[f64; 2]]) -> impl Iterator<Item = ([f64; 2], [f64; 2])> {
    (0..polygon.len()).map(|i| (polygon[i], polygon[(i + 1) % polygon.len()]))
}

/// Whether a polygon has `at` in it.
pub(crate) fn inside(at: [f64; 2], polygon: &[[f64; 2]]) -> bool {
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

    #[test]
    fn the_distance_to_a_pad_follows_its_shape_and_turn() {
        let mut pad = Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
            number: "1".into(),
            smd: true,
            shape: PadShape::Rect,
            at: [0.0; 2],
            rotation: 0.0,
            size: [4.0, 2.0],
            layers: Vec::new(),
            drill: None,
            net: 0,
            footprint: String::new(),
        };
        let gap = |pad: &Pad, x: f64, y: f64| line_to_pad([x, y], [x, y], pad, [10.0, 10.0]);
        assert_eq!(gap(&pad, 15.0, 10.0), 3.0);
        assert_eq!(gap(&pad, 11.0, 10.5), 0.0);
        assert_eq!(line_to_pad([10.0, 0.0], [10.0, 20.0], &pad, [10.0, 10.0]), 0.0);
        assert!((gap(&pad, 13.0, 12.0) - 2f64.sqrt()).abs() < 1e-9);
        pad.rotation = 90.0;
        assert!((gap(&pad, 15.0, 10.0) - 4.0).abs() < 1e-9);
        pad.shape = PadShape::Roundrect;
        pad.rotation = 0.0;
        let round = |pad: &Pad, x: f64, y: f64| line_to_copper([x, y], [x, y], pad, [10.0, 10.0]);
        // The corner has a radius of 0.5 around 11.5, 10.5.
        assert!((round(&pad, 13.0, 12.0) - (4.5f64.sqrt() - 0.5)).abs() < 1e-9);
        assert_eq!((round(&pad, 15.0, 10.0), round(&pad, 11.9, 10.0)), (3.0, 0.0));
        // A tab of its own, to the right.
        (pad.shape, pad.rotation) = (PadShape::Custom, 0.0);
        pad.own = vec![vec![[2.0, -0.5], [4.0, -0.5], [4.0, 0.5], [2.0, 0.5]]];
        assert!((round(&pad, 15.0, 10.0) - 1.0).abs() < 1e-9 && round(&pad, 13.0, 10.2) == 0.0);
        assert_eq!(pad.reach(), 4f64.hypot(0.5));
        assert!((pad.flipped().own[0][1][0] + 4.0).abs() < 1e-9);
        pad.own.clear();
        pad.rotation = 90.0;
        pad.shape = PadShape::Oval;
        assert!((gap(&pad, 10.0, 13.0) - 1.0).abs() < 1e-9);
        assert!(gap(&pad, 11.0, 12.0) > 0.4, "its ends are round");
    }
}
