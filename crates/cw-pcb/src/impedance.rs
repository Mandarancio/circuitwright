//! The impedance of a track, or of two side by side, from the field around
//! them.
//!
//! What is seen where the board is cut across a track is laid out on a grid,
//! which is fine at the edges of the copper and coarse far away, and the
//! potential at each node is solved for. The field's energy gives the
//! capacitance; with that of the same copper in air it gives the impedance.
//! So one way does for tracks on the surface under solder mask, tracks
//! between planes, pairs, and copper beside them. This is what makers'
//! calculators do. It leaves out losses and what changes with frequency,
//! which is little up to some GHz.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use crate::board::Layer;
use crate::stackup::{Mask, Sheet, Stackup};

/// What is around a track: from the plane it is next to, to the other side.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// From the track to its plane.
    pub under: Vec<Sheet>,
    /// On its other side: to another plane if it is `covered`, or else to
    /// the outside.
    pub over: Vec<Sheet>,
    pub covered: bool,
    /// How thick the track is, and how much narrower on the far side of the
    /// plane.
    pub copper: f64,
    pub etch: f64,
    /// Over it, if nothing else is.
    pub mask: Option<Mask>,
    /// How far copper of a plane on the same layer is from it, if there is.
    pub beside: Option<f64>,
}

/// The widths that are looked at, in millimetres.
const NARROWEST: f64 = 0.03;
const WIDEST: f64 = 12.0;
/// The speed of light in millimetres per second, and the constant of air in
/// farads per millimetre.
const LIGHT: f64 = 299_792_458e3;
const AIR: f64 = 8.854_187_8e-15;

impl Line {
    /// A track on `layer` of a board with the copper `layers`, given the
    /// layers of the planes above and below it. `None` without a plane.
    pub fn new(
        stackup: &Stackup,
        layers: &[Layer],
        layer: Layer,
        planes: [Option<Layer>; 2],
        beside: Option<f64>,
    ) -> Option<Self> {
        let at = |layer: Layer| layers.iter().position(|other| *other == layer);
        let own = at(layer)?;
        if stackup.copper.len() != layers.len() || stackup.between.len() + 1 != layers.len() {
            return None;
        }
        // Copper on the way that is no plane is as if it were not there.
        let way = |from: usize, to: usize| -> Vec<Sheet> {
            let sheets = &stackup.between[from.min(to)..from.max(to)];
            let passed = &stackup.copper[from.min(to) + 1..from.max(to).max(from.min(to) + 1)];
            let mut way = sheets.to_vec();
            for (sheet, copper) in way.iter_mut().skip(1).zip(passed) {
                sheet.thickness += copper;
            }
            if to < from {
                way.reverse();
            }
            way
        };
        let [above, below] = planes.map(|plane| plane.and_then(at));
        let last = layers.len() - 1;
        let (under, over, covered) = match (above, below) {
            (Some(above), Some(below)) => (way(own, below), way(own, above), true),
            (None, Some(below)) => (way(own, below), way(own, 0), false),
            (Some(above), None) => (way(own, above), way(own, last), false),
            (None, None) => return None,
        };
        let outer = own == 0 || own == last;
        Some(Self {
            under,
            over,
            covered,
            copper: stackup.copper[own],
            etch: stackup.etch,
            mask: outer.then_some(stackup.mask),
            beside,
        })
    }

    /// The impedance of a track of `width`, in ohms.
    pub fn single(&self, width: f64) -> f64 {
        self.kept(width, None)
    }

    /// The impedance between two tracks of `width` with `gap` between them.
    pub fn pair(&self, width: f64, gap: f64) -> f64 {
        self.kept(width, Some(gap))
    }

    /// The width for an impedance, with the `gap` of a pair. `None` when no
    /// width does.
    pub fn width_for(&self, ohms: f64, gap: Option<f64>) -> Option<f64> {
        // Wider is less.
        solve(ohms, [NARROWEST, WIDEST], |width| self.kept(width, gap))
    }

    /// What there is to be between two tracks of `width`.
    pub fn gap_for(&self, ohms: f64, width: f64) -> Option<f64> {
        solve(ohms, [WIDEST, NARROWEST], |gap| self.kept(width, Some(gap)))
    }

    /// As the code is lowered at each change to it, what was worked out is
    /// kept.
    fn kept(&self, width: f64, gap: Option<f64>) -> f64 {
        static KEPT: OnceLock<Mutex<HashMap<String, f64>>> = OnceLock::new();
        let kept = KEPT.get_or_init(Mutex::default);
        let key = format!("{self:?} {width:.5} {gap:.5?}");
        if let Some(ohms) = kept.lock().ok().and_then(|kept| kept.get(&key).copied()) {
            return ohms;
        }
        let ohms = self.solved(width, gap);
        if let Ok(mut kept) = kept.lock() {
            kept.insert(key, ohms);
        }
        ohms
    }

    /// The field is steepest at the edges of the copper, where any grid is
    /// too coarse: what is missing halves with the distance of its nodes. So
    /// two grids tell what one without end would.
    fn solved(&self, width: f64, gap: Option<f64>) -> f64 {
        2.0 * self.on_grid(width, gap, 2.0) - self.on_grid(width, gap, 1.0)
    }

    /// The impedance on a grid that is `fine` times as fine as the coarsest.
    fn on_grid(&self, width: f64, gap: Option<f64>, fine: f64) -> f64 {
        let cut = Cut::new(self, width, gap, fine);
        let (filled, empty) = (cut.capacitance(true), cut.capacitance(false));
        // Of one track; a pair has twice that between its two.
        let one = 1.0 / (LIGHT * AIR * (filled * empty).sqrt());
        if gap.is_some() { 2.0 * one } else { one }
    }
}

/// Where `ohms(x)` is what is wanted, for one that falls from the first of
/// two places to the second.
fn solve(wanted: f64, [low, high]: [f64; 2], ohms: impl Fn(f64) -> f64) -> Option<f64> {
    let (mut a, mut b) = (low.ln(), high.ln());
    let (mut over, mut under) = (ohms(low) - wanted, ohms(high) - wanted);
    if over < 0.0 || under > 0.0 {
        return None;
    }
    let mut side = 0;
    for _ in 0..40 {
        let at = (a * under - b * over) / (under - over);
        let here = ohms(at.exp()) - wanted;
        if here.abs() < 0.02 {
            // To a micrometre, which no maker holds.
            return Some((at.exp() * 1e3).round() / 1e3);
        }
        // An end that stays pulls less, or the other only creeps.
        if here > 0.0 {
            (a, over) = (at, here);
            under /= if side == 1 { 2.0 } else { 1.0 };
            side = 1;
        } else {
            (b, under) = (at, here);
            over /= if side == -1 { 2.0 } else { 1.0 };
            side = -1;
        }
    }
    Some(((a + b) / 2.0).exp())
}

/// Half of what is seen across the track, or across the pair: the other half
/// is its mirror image, with the other sign for a pair.
struct Cut {
    x: Vec<f64>,
    y: Vec<f64>,
    /// The potential of each node that is on copper.
    copper: Vec<Option<f64>>,
    /// The constant of each cell.
    er: Vec<f64>,
}

/// Places from `lines[0]` to the last, all of `lines` among them, that are
/// `least` apart next to the `edges` and further with the distance to them.
fn graded(mut lines: Vec<f64>, edges: &[f64], least: f64, growth: f64) -> Vec<f64> {
    lines.sort_by(f64::total_cmp);
    lines.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut all = vec![lines[0]];
    for two in lines.windows(2) {
        let (from, to) = (two[0], two[1]);
        let step = |at: f64| {
            let off = edges.iter().map(|edge| (at - edge).abs()).fold(f64::INFINITY, f64::min);
            least + growth * off
        };
        // From both sides to the middle, for it to be as fine at the end.
        let (mut low, mut high) = (vec![from], vec![to]);
        while high[high.len() - 1] - low[low.len() - 1] > 1e-9 {
            let (a, b) = (low[low.len() - 1], high[high.len() - 1]);
            let (up, down) = (step(a), step(b));
            if up + down >= b - a {
                if up.min(down) * 1.4 < b - a {
                    low.push((a + b) / 2.0);
                }
                break;
            }
            if up <= down { low.push(a + up) } else { high.push(b - down) }
        }
        all.extend(low.into_iter().skip(1));
        all.extend(high.into_iter().rev());
    }
    all
}

impl Cut {
    fn new(line: &Line, width: f64, gap: Option<f64>, fine: f64) -> Self {
        let deep = |sheets: &[Sheet]| sheets.iter().map(|sheet| sheet.thickness).sum::<f64>();
        let (floor, thick) = (deep(&line.under), line.copper);
        let ceiling = floor + thick + deep(&line.over);
        let etch = line.etch.min(0.8 * width);
        // The near and the far edge of the track, at its base.
        let (near, far) = match gap {
            Some(gap) => (gap / 2.0, gap / 2.0 + width),
            None => (0.0, width / 2.0),
        };
        let reach = if line.covered { deep(&line.over).max(floor) } else { floor };
        let pour = line.beside.map(|beside| far + beside);
        let out = far.max(pour.unwrap_or(0.0)) + 8.0 * reach + 0.5 * width;

        // Its sides lean in steps.
        const STEPS: usize = 3;
        let lean = |step: usize| etch / 2.0 * step as f64 / STEPS as f64;
        let mut x = vec![0.0, near, far, out];
        let mut y = vec![0.0, floor + thick];
        for step in 0..=STEPS {
            x.push(far - lean(step));
            if gap.is_some() {
                x.push(near + lean(step));
            }
            y.push(floor + thick * step as f64 / STEPS as f64);
        }
        x.extend(pour);
        let mut at = floor;
        for sheet in &line.under {
            at -= sheet.thickness;
            y.push(at.max(0.0));
        }
        let mut at = floor + thick;
        for sheet in &line.over {
            at += sheet.thickness;
            y.push(at);
        }
        if let Some(mask) = line.mask {
            y.extend([floor + mask.over_board, floor + thick + mask.over_copper]);
            x.push(far + mask.over_copper);
            x.extend((near > mask.over_copper).then_some(near - mask.over_copper));
        }
        if !line.covered {
            y.push(ceiling + 8.0 * floor + width);
        }
        let mut edges = vec![far];
        edges.extend(gap.map(|_| near));
        edges.extend(pour);
        let least = (thick / 3.0).min(width / 8.0).min(floor / 8.0) / fine;
        let growth = 0.35 / fine;
        let x = graded(x, &edges, least, growth);
        let y = graded(y, &[floor, floor + thick], least, growth);

        let (across, up) = (x.len(), y.len());
        let mut copper = vec![None; across * up];
        let last = up - 1;
        for (j, y) in y.iter().enumerate() {
            let height = (y - floor) / thick;
            let level = (-1e-9..=1.0 + 1e-9).contains(&height);
            let lean = etch / 2.0 * height;
            for (i, x) in x.iter().enumerate() {
                let on = level && *x <= far - lean + 1e-9 && (gap.is_none() || *x >= near + lean - 1e-9);
                let ground = j == 0
                    || line.covered && j == last
                    || gap.is_some() && i == 0
                    || level && pour.is_some_and(|pour| *x >= pour - 1e-9);
                copper[j * across + i] = if on { Some(1.0) } else { ground.then_some(0.0) };
            }
        }
        // What the copper is pressed into is the softer of the two.
        let sides = [line.under.first(), line.over.first()];
        let pressed = sides.into_iter().flatten().find(|sheet| !sheet.core).or(sides[0]);
        let constant = |x: f64, y: f64| {
            let mut at = floor;
            for sheet in &line.under {
                at -= sheet.thickness;
                if y < floor && y > at {
                    return sheet.er;
                }
            }
            if let Some(mask) = line.mask {
                let beside = x < far + mask.over_copper && x > near - mask.over_copper;
                let covers = y < floor + mask.over_board || beside && y < floor + thick + mask.over_copper;
                return if covers { mask.er } else { 1.0 };
            }
            if y < floor + thick {
                return pressed.map_or(1.0, |sheet| sheet.er);
            }
            let mut at = floor + thick;
            for sheet in &line.over {
                at += sheet.thickness;
                if y < at {
                    return sheet.er;
                }
            }
            1.0
        };
        let mut er = Vec::with_capacity((across - 1) * (up - 1));
        for j in 1..up {
            for i in 1..across {
                er.push(constant((x[i - 1] + x[i]) / 2.0, (y[j - 1] + y[j]) / 2.0));
            }
        }
        Self { x, y, copper, er }
    }

    /// The capacitance of one track to all around it, over that of air for a
    /// square: in what there is, or in air alone.
    fn capacitance(&self, filled: bool) -> f64 {
        let (across, up) = (self.x.len(), self.y.len());
        let cell = |i: usize, j: usize| match (filled, i < across - 1 && j < up - 1) {
            (_, false) => 0.0,
            (true, _) => self.er[j * (across - 1) + i],
            (false, _) => 1.0,
        };
        let wide = |i: usize| if i < across - 1 { self.x[i + 1] - self.x[i] } else { 0.0 };
        let high = |j: usize| if j < up - 1 { self.y[j + 1] - self.y[j] } else { 0.0 };
        // How well a node leads to the next one, to the right and up.
        let right = |i: usize, j: usize| {
            let below = if j > 0 { cell(i, j - 1) * high(j - 1) } else { 0.0 };
            (below + cell(i, j) * high(j)) / 2.0 / wide(i)
        };
        let above = |i: usize, j: usize| {
            let left = if i > 0 { cell(i - 1, j) * wide(i - 1) } else { 0.0 };
            (left + cell(i, j) * wide(i)) / 2.0 / high(j)
        };

        // The nodes run along the shorter side first, for a narrow band.
        let turned = up < across;
        let band = across.min(up);
        let node = |i: usize, j: usize| if turned { i * band + j } else { j * band + i };
        let count = across * up;
        // Row by row, the band to the left of the diagonal and that itself.
        let row = band + 1;
        let mut matrix = vec![0.0f64; count * row];
        let mut wanted = vec![0.0f64; count];
        let mut links = Vec::with_capacity(2 * count);
        for j in 0..up {
            for i in 0..across {
                if i + 1 < across {
                    links.push(((i, j), (i + 1, j), right(i, j)));
                }
                if j + 1 < up {
                    links.push(((i, j), (i, j + 1), above(i, j)));
                }
            }
        }
        let held = |(i, j): (usize, usize)| self.copper[j * across + i];
        for &(a, b, leads) in &links {
            let (from, to) = (node(a.0, a.1), node(b.0, b.1));
            for (one, other, end) in [(from, to, held(b)), (to, from, held(a))] {
                matrix[one * row + band] += leads;
                match end {
                    Some(volts) => wanted[one] += leads * volts,
                    None if other < one => matrix[one * row + band + other - one] -= leads,
                    None => {}
                }
            }
        }
        // What is on copper is known.
        for j in 0..up {
            for i in 0..across {
                if let Some(volts) = held((i, j)) {
                    let one = node(i, j);
                    matrix[one * row..one * row + band].fill(0.0);
                    (matrix[one * row + band], wanted[one]) = (1.0, volts);
                }
            }
        }
        let volts = eliminate(matrix, wanted, band);
        let energy = links.iter().map(|&(a, b, leads)| {
            let off = volts[node(a.0, a.1)] - volts[node(b.0, b.1)];
            leads * off * off
        });
        // A single track is seen by half.
        let half = energy.sum::<f64>();
        if self.is_pair() { half } else { 2.0 * half }
    }

    fn is_pair(&self) -> bool {
        // Between the two of a pair the potential is that of the planes.
        (0..self.y.len()).all(|j| self.copper[j * self.x.len()] == Some(0.0))
    }
}

/// Solves a symmetric system whose rows reach `band` to the left (Cholesky).
fn eliminate(mut matrix: Vec<f64>, mut wanted: Vec<f64>, band: usize) -> Vec<f64> {
    let row = band + 1;
    let count = wanted.len();
    for i in 0..count {
        let first = i.saturating_sub(band);
        let (done, rest) = matrix.split_at_mut(i * row);
        let own = &mut rest[..row];
        for j in first..i {
            let from = first.max(j.saturating_sub(band));
            let other = &done[j * row..(j + 1) * row];
            let a = &own[band + from - i..band + j - i];
            let b = &other[band + from - j..band];
            let sum: f64 = a.iter().zip(b).map(|(a, b)| a * b).sum();
            own[band + j - i] = (own[band + j - i] - sum) / other[band];
        }
        let sum: f64 = own[..band].iter().map(|value| value * value).sum();
        own[band] = (own[band] - sum).max(1e-30).sqrt();
        let before: f64 = (first..i).map(|j| own[band + j - i] * wanted[j]).sum();
        wanted[i] = (wanted[i] - before) / own[band];
    }
    for i in (0..count).rev() {
        wanted[i] /= matrix[i * row + band];
        let value = wanted[i];
        for j in i.saturating_sub(band)..i {
            wanted[j] -= matrix[i * row + band + j - i] * value;
        }
    }
    wanted
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    fn sheet(thickness: f64, er: f64) -> Sheet {
        Sheet { core: false, thickness, er }
    }

    /// Nearly no copper, for what is known of tracks without thickness.
    fn between(b: f64, er: f64) -> Line {
        Line {
            under: vec![sheet(b / 2.0, er)],
            over: vec![sheet(b / 2.0, er)],
            covered: true,
            copper: b * 1e-4,
            etch: 0.0,
            mask: None,
            beside: None,
        }
    }

    fn surface(h: f64, er: f64) -> Line {
        Line { over: Vec::new(), covered: false, ..between(2.0 * h, er) }
    }

    /// The complete elliptic integral of the first kind.
    fn elliptic(k: f64) -> f64 {
        let (mut a, mut b) = (1.0, (1.0 - k * k).sqrt());
        for _ in 0..30 {
            (a, b) = ((a + b) / 2.0, (a * b).sqrt());
        }
        PI / (2.0 * a)
    }

    fn near(found: f64, known: f64, share: f64, what: &str) {
        assert!((found / known - 1.0).abs() < share, "{what}: {found:.2} for {known:.2}");
    }

    /// Cohn's exact solutions for thin tracks midway between two planes.
    #[test]
    fn between_planes_it_is_the_exact_solution() {
        let b = 1.0;
        for er in [1.0, 4.4] {
            let line = between(b, er);
            for w in [0.1, 0.4, 1.0, 2.5] {
                let k = 1.0 / (PI * w / (2.0 * b)).cosh();
                let other = (1.0 - k * k).sqrt();
                let known = 30.0 * PI / f64::sqrt(er) * elliptic(k) / elliptic(other);
                near(line.single(w), known, 0.005, &format!("{w} mm, {er}"));
                for s in [0.1, 0.3, 1.0] {
                    let k = (PI * w / (2.0 * b)).tanh() / (PI * (w + s) / (2.0 * b)).tanh();
                    let other = (1.0 - k * k).sqrt();
                    let odd = 30.0 * PI / f64::sqrt(er) * elliptic(other) / elliptic(k);
                    near(line.pair(w, s), 2.0 * odd, 0.005, &format!("{w} mm, {s} mm apart, {er}"));
                }
            }
        }
    }

    /// Hammerstad and Jensen's formulas, which are good to a percent.
    #[test]
    fn on_the_surface_it_is_what_is_known() {
        for (er, h) in [(4.4, 0.2), (2.2, 0.5), (10.0, 0.635)] {
            for u in [0.3, 1.0, 2.0, 5.0] {
                let u: f64 = u;
                let f = 6.0 + (2.0 * PI - 6.0) * (-(30.666 / u).powf(0.7528)).exp();
                let air = 59.952 * (f / u + (1.0 + 4.0 / (u * u)).sqrt()).ln();
                let a = 1.0
                    + ((u.powi(4) + (u / 52.0).powi(2)) / (u.powi(4) + 0.432)).ln() / 49.0
                    + (1.0 + (u / 18.1).powi(3)).ln() / 18.7;
                let b = 0.564 * ((er - 0.9) / (er + 3.0_f64)).powf(0.053);
                let slowed = (er + 1.0) / 2.0 + (er - 1.0) / 2.0 * (1.0 + 10.0 / u).powf(-a * b);
                near(surface(h, er).single(u * h), air / slowed.sqrt(), 0.02, &format!("{u} of {h} mm, {er}"));
            }
        }
    }

    #[test]
    fn a_finer_grid_tells_the_same() {
        let stackup = crate::stackup::known("JLC04161H-7628").unwrap().stackup();
        let layers = Layer::stack(4);
        let line = Line::new(&stackup, &layers, Layer::Fcu, [None, Some(Layer::Inner(1))], None).unwrap();
        for (width, gap) in [(0.35, None), (0.2, Some(0.15)), (0.1, None)] {
            let finer = 2.0 * line.on_grid(width, gap, 4.0) - line.on_grid(width, gap, 2.0);
            near(line.solved(width, gap), finer, 0.004, &format!("{width} {gap:?}"));
        }
    }

    #[test]
    fn a_width_is_found_for_an_impedance() {
        let stackup = crate::stackup::known("jlc04161h_7628").unwrap().stackup();
        let layers = Layer::stack(4);
        let line = |beside| {
            Line::new(&stackup, &layers, Layer::Fcu, [None, Some(Layer::Inner(1))], beside).unwrap()
        };
        let open = line(None);
        let single = open.width_for(50.0, None).unwrap();
        near(open.single(single), 50.0, 0.004, "50 ohm");
        assert!((0.3..0.42).contains(&single), "{single}");
        let pair = open.width_for(90.0, Some(0.2)).unwrap();
        near(open.pair(pair, 0.2), 90.0, 0.004, "90 ohm");
        assert!(pair < single);
        let gap = open.gap_for(90.0, pair).unwrap();
        near(gap, 0.2, 0.05, "the gap");
        // Copper beside it has the same effect as more of the plane.
        assert!(line(Some(0.15)).single(single) < 49.0);
        assert!(open.width_for(500.0, None).is_none());
        // The bottom is the same upside down.
        let below = Line::new(&stackup, &layers, Layer::Bcu, [Some(Layer::Inner(2)), None], None).unwrap();
        near(below.single(single), 50.0, 0.004, "the bottom");
        assert_eq!(Line::new(&stackup, &layers, Layer::Fcu, [None, None], None), None);
    }
}
