//! Pan and zoom: where the document's millimetres land on the canvas.
//!
//! The document is a plane in millimetres whose `y` grows downwards, as in
//! KiCad's sheets. The canvas is a window of points over it, with its origin
//! at its top left corner. A [`Viewport`] says how many points one millimetre
//! is and which document point sits at the centre of the canvas: panning
//! moves that point, zooming changes that measure, so nothing else needs to
//! know where the canvas is on the screen.

use cw_core::geometry::{Millimetres, Point};

/// A canvas size, or a position on the canvas, in points from its top left
/// corner.
pub type Canvas = [f32; 2];

/// An axis-aligned rectangle of the document, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bounds {
    pub min: Point,
    pub max: Point,
}

impl Bounds {
    /// The rectangle holding no point: any point added becomes its extent.
    pub const EMPTY: Self = Self {
        min: Point {
            x: Millimetres(f64::INFINITY),
            y: Millimetres(f64::INFINITY),
        },
        max: Point {
            x: Millimetres(f64::NEG_INFINITY),
            y: Millimetres(f64::NEG_INFINITY),
        },
    };

    /// The rectangle spanning `a` to `b`, corners or edges alike.
    pub fn spanning(a: Point, b: Point) -> Self {
        let mut bounds = Self::EMPTY;
        bounds.extend(a);
        bounds.extend(b);
        bounds
    }

    /// The rectangle of `centre` ± (`half_width`, `half_height`).
    pub fn around(centre: Point, half_width: f64, half_height: f64) -> Self {
        Self {
            min: Point {
                x: Millimetres(centre.x.0 - half_width),
                y: Millimetres(centre.y.0 - half_height),
            },
            max: Point {
                x: Millimetres(centre.x.0 + half_width),
                y: Millimetres(centre.y.0 + half_height),
            },
        }
    }

    /// Grows to hold `point`.
    pub fn extend(&mut self, point: Point) {
        self.min.x = Millimetres(self.min.x.0.min(point.x.0));
        self.min.y = Millimetres(self.min.y.0.min(point.y.0));
        self.max.x = Millimetres(self.max.x.0.max(point.x.0));
        self.max.y = Millimetres(self.max.y.0.max(point.y.0));
    }

    /// The smallest rectangle holding both `self` and `other`.
    pub fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let mut bounds = self;
        bounds.extend(other.min);
        bounds.extend(other.max);
        bounds
    }

    /// Whether no point was ever added.
    pub fn is_empty(self) -> bool {
        self.min.x.0 > self.max.x.0 || self.min.y.0 > self.max.y.0
    }

    pub fn contains(self, point: Point) -> bool {
        point.x.0 >= self.min.x.0
            && point.x.0 <= self.max.x.0
            && point.y.0 >= self.min.y.0
            && point.y.0 <= self.max.y.0
    }

    /// Whether `self` and `other` share a point; an empty rectangle shares
    /// none.
    pub fn intersects(self, other: Self) -> bool {
        !(self.is_empty()
            || other.is_empty()
            || other.min.x.0 > self.max.x.0
            || other.max.x.0 < self.min.x.0
            || other.min.y.0 > self.max.y.0
            || other.max.y.0 < self.min.y.0)
    }

    pub fn size(self) -> (f64, f64) {
        (self.max.x.0 - self.min.x.0, self.max.y.0 - self.min.y.0)
    }

    pub fn centre(self) -> Point {
        Point {
            x: Millimetres(0.5 * (self.min.x.0 + self.max.x.0)),
            y: Millimetres(0.5 * (self.min.y.0 + self.max.y.0)),
        }
    }

    /// The same rectangle grown by `by` on every side; an empty one stays
    /// empty.
    pub fn inflated(self, by: f64) -> Self {
        if self.is_empty() {
            return self;
        }
        Self {
            min: Point {
                x: Millimetres(self.min.x.0 - by),
                y: Millimetres(self.min.y.0 - by),
            },
            max: Point {
                x: Millimetres(self.max.x.0 + by),
                y: Millimetres(self.max.y.0 + by),
            },
        }
    }
}

/// The scale a new canvas opens at: an A4 sheet across a 1200-point window.
pub const HOME_SCALE: f32 = 4.0;
/// The least and the most points a millimetre can be.
pub const SCALE_RANGE: (f32, f32) = (0.2, 2000.0);
/// How much of the canvas one pan key moves, as a share of its size.
pub const PAN_STEP: f32 = 0.2;
/// How much one zoom step scales the document by.
pub const ZOOM_STEP: f32 = 1.25;
/// The lines of a wheel's report that make one zoom step: one notch, as
/// X11 and any Wayland compositor that counts notches report it.
pub const WHEEL_LINES_PER_STEP: f32 = 1.0;
/// The points of a wheel's report that make one zoom step, for a wheel that
/// reports distance rather than lines: the ten of a notch on such a device.
pub const WHEEL_POINTS_PER_STEP: f32 = 10.0;
/// The share of the canvas a fitted drawing fills.
const FIT_FILL: f32 = 0.9;

/// The share of the canvas that a part looked at gets.
pub const PART_FILL: f32 = 0.25;
/// The shares at which it is seen well enough for the scale to stay.
pub const PART_SEEN: std::ops::RangeInclusive<f32> = 0.08..=0.7;

/// Which document point is where on the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    /// Points per millimetre.
    scale: f32,
    /// The document point at the centre of the canvas.
    centre: Point,
}

impl Default for Viewport {
    /// The origin at the centre of the canvas, at [`HOME_SCALE`].
    fn default() -> Self {
        Self {
            scale: HOME_SCALE,
            centre: Point {
                x: Millimetres(0.0),
                y: Millimetres(0.0),
            },
        }
    }
}

impl Viewport {
    /// Points per millimetre.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// The document point at the centre of the canvas.
    pub fn centre(&self) -> Point {
        self.centre
    }

    /// The zoom relative to [`HOME_SCALE`], in percent.
    pub fn percent(&self) -> u32 {
        (100.0 * self.scale / HOME_SCALE).round() as u32
    }

    /// The canvas point `point` of the document is drawn at, on a canvas of
    /// `canvas` points.
    pub fn to_canvas(&self, point: Point, canvas: Canvas) -> Canvas {
        let half = [0.5 * f64::from(canvas[0]), 0.5 * f64::from(canvas[1])];
        let scale = f64::from(self.scale);
        [
            (half[0] + (point.x.0 - self.centre.x.0) * scale) as f32,
            (half[1] + (point.y.0 - self.centre.y.0) * scale) as f32,
        ]
    }

    /// The document point drawn at the canvas point `position`, on a canvas
    /// of `canvas` points.
    pub fn to_document(&self, position: Canvas, canvas: Canvas) -> Point {
        let half = [0.5 * f64::from(canvas[0]), 0.5 * f64::from(canvas[1])];
        let scale = f64::from(self.scale);
        Point {
            x: Millimetres(self.centre.x.0 + (f64::from(position[0]) - half[0]) / scale),
            y: Millimetres(self.centre.y.0 + (f64::from(position[1]) - half[1]) / scale),
        }
    }

    /// The part of the document a canvas of `canvas` points shows.
    pub fn visible(&self, canvas: Canvas) -> Bounds {
        Bounds::spanning(
            self.to_document([0.0, 0.0], canvas),
            self.to_document(canvas, canvas),
        )
    }

    /// Moves the drawing by `delta` canvas points: what was at `p` is now
    /// at `p + delta`.
    pub fn pan(&mut self, delta: Canvas) {
        let scale = f64::from(self.scale);
        self.centre = Point {
            x: Millimetres(self.centre.x.0 - f64::from(delta[0]) / scale),
            y: Millimetres(self.centre.y.0 - f64::from(delta[1]) / scale),
        };
    }

    /// Moves the centre by `step` of each canvas side: the drawing by the
    /// same distance the other way, as a drag of the mouse would.
    pub fn pan_by(&mut self, step: Canvas, canvas: Canvas) {
        self.pan([step[0] * canvas[0], step[1] * canvas[1]]);
    }

    /// Scales the drawing by `factor`, keeping the document point under the
    /// canvas point `anchor` where it is. The scale stays in
    /// [`SCALE_RANGE`]; a `factor` that would leave it returns `false` and
    /// changes nothing.
    pub fn zoom(&mut self, factor: f32, anchor: Canvas, canvas: Canvas) -> bool {
        if !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        let scale = (self.scale * factor).clamp(SCALE_RANGE.0, SCALE_RANGE.1);
        if scale == self.scale {
            return false;
        }
        let kept = self.to_document(anchor, canvas);
        self.scale = scale;
        let half = [0.5 * f64::from(canvas[0]), 0.5 * f64::from(canvas[1])];
        self.centre = Point {
            x: Millimetres(kept.x.0 - (f64::from(anchor[0]) - half[0]) / f64::from(scale)),
            y: Millimetres(kept.y.0 - (f64::from(anchor[1]) - half[1]) / f64::from(scale)),
        };
        true
    }

    /// One zoom step in or out, about the centre of the canvas; returns
    /// whether the scale changed.
    pub fn zoom_step(&mut self, zoom_in: bool, canvas: Canvas) -> bool {
        let factor = if zoom_in { ZOOM_STEP } else { 1.0 / ZOOM_STEP };
        self.zoom(factor, [0.5 * canvas[0], 0.5 * canvas[1]], canvas)
    }

    /// Shows all of `bounds` on a canvas of `canvas` points, as large as
    /// [`FIT_FILL`] of it allows; empty bounds open at [`Viewport::default`].
    pub fn fit(&mut self, bounds: Bounds, canvas: Canvas) {
        let (width, height) = bounds.size();
        if bounds.is_empty() || width <= 0.0 || height <= 0.0 {
            *self = Self::default();
            return;
        }
        let per_mm =
            f64::from(FIT_FILL) * (f64::from(canvas[0]) / width).min(f64::from(canvas[1]) / height);
        let scale = (per_mm as f32).clamp(SCALE_RANGE.0, SCALE_RANGE.1);
        *self = Self {
            scale,
            centre: bounds.centre(),
        };
    }

    /// The same with `place` in the middle, a part of `all`: at the scale it
    /// has when the place is well seen at that, or else with room around it:
    /// at least `room` millimetres are to be seen each way. Without a `room`
    /// the scale always stays.
    pub fn looking_at(&self, place: Bounds, all: Bounds, canvas: Canvas, room: Option<f64>) -> Self {
        let Some(room) = room else {
            return Self { scale: self.scale, centre: place.centre() };
        };
        let nearest = canvas[0].min(canvas[1]) / room as f32;
        let fitting = |bounds| {
            let mut viewport = *self;
            viewport.fit(bounds, canvas);
            viewport
        };
        let mut target = fitting(place);
        let full = target.scale / FIT_FILL;
        if PART_SEEN.contains(&(self.scale / full)) {
            target.scale = self.scale;
        } else {
            // No further away than where all is seen.
            let wanted = (full * PART_FILL).min(nearest).max(fitting(all).scale).min(target.scale);
            // What is small is never made smaller.
            let small = self.scale / full < *PART_SEEN.start();
            target.scale = if small { wanted.max(self.scale) } else { wanted };
        }
        target
    }

    /// What is `share` of the way from here to `other`.
    pub fn towards(&self, other: &Self, share: f32) -> Self {
        let mid = |a: Millimetres, b: Millimetres| Millimetres(a.0 + (b.0 - a.0) * f64::from(share));
        Self {
            scale: self.scale * (other.scale / self.scale).powf(share),
            centre: Point {
                x: mid(self.centre.x, other.centre.x),
                y: mid(self.centre.y, other.centre.y),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: Canvas = [1200.0, 800.0];

    fn point(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    fn close(a: Point, b: Point) -> bool {
        (a.x.0 - b.x.0).abs() < 1e-6 && (a.y.0 - b.y.0).abs() < 1e-6
    }

    fn close_canvas(a: Canvas, b: Canvas) -> bool {
        (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
    }

    #[test]
    fn the_centre_is_the_middle_of_the_canvas_and_y_grows_downwards() {
        let view = Viewport::default();
        assert_eq!(view.scale(), 4.0);
        assert_eq!(view.percent(), 100);
        assert!(close_canvas(
            view.to_canvas(point(0.0, 0.0), CANVAS),
            [600.0, 400.0]
        ));
        // a millimetre is four points, and further down the sheet is further down
        assert!(close_canvas(
            view.to_canvas(point(10.0, -5.0), CANVAS),
            [640.0, 380.0]
        ));
        let back = view.to_document([640.0, 380.0], CANVAS);
        assert!(close(back, point(10.0, -5.0)), "{back:?}");
    }

    #[test]
    fn the_visible_part_spans_the_canvas() {
        let visible = Viewport::default().visible(CANVAS);
        assert!(close(visible.min, point(-150.0, -100.0)), "{visible:?}");
        assert!(close(visible.max, point(150.0, 100.0)), "{visible:?}");
    }

    #[test]
    fn panning_moves_the_centre_against_the_drawing() {
        let mut view = Viewport::default();
        view.pan([40.0, -20.0]);
        // what was at the centre is now 10 points right and 5 up
        assert!(close(view.centre(), point(-10.0, 5.0)));
        assert!(close_canvas(
            view.to_canvas(point(0.0, 0.0), CANVAS),
            [640.0, 380.0]
        ));

        // a step is a share of each canvas side, there towards the top left
        view = Viewport::default();
        view.pan_by([-PAN_STEP, -PAN_STEP], CANVAS);
        assert!(
            close(view.centre(), point(60.0, 40.0)),
            "{:?}",
            view.centre()
        );
    }

    #[test]
    fn zooming_keeps_the_point_under_the_anchor_in_place() {
        let mut view = Viewport::default();
        assert!(view.zoom(2.0, [600.0, 300.0], CANVAS));
        assert_eq!(view.scale(), 8.0);
        assert_eq!(view.percent(), 200);
        // the point a quarter up the canvas stays a quarter up
        assert!(close_canvas(
            view.to_canvas(point(0.0, -25.0), CANVAS),
            [600.0, 300.0]
        ));
        assert!(close(view.centre(), point(0.0, -12.5)));

        // zooming out again about the same anchor restores the view
        assert!(view.zoom(0.5, [600.0, 300.0], CANVAS));
        assert_eq!(view.scale(), 4.0);
        assert!(close(view.centre(), point(0.0, 0.0)));
    }

    #[test]
    fn zoom_steps_scale_by_a_fixed_factor_about_the_centre() {
        let mut view = Viewport::default();
        assert!(view.zoom_step(true, CANVAS));
        assert!((view.scale() - 5.0).abs() < 1e-4, "{}", view.scale());
        assert!(close(view.centre(), point(0.0, 0.0)));
        assert!(view.zoom_step(false, CANVAS));
        assert!((view.scale() - 4.0).abs() < 1e-4);
    }

    #[test]
    fn the_scale_stays_in_range_and_bad_factors_change_nothing() {
        let mut view = Viewport::default();
        for factor in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(!view.zoom(factor, [0.0, 0.0], CANVAS), "{factor}");
        }
        assert_eq!(view, Viewport::default());
        while view.zoom(ZOOM_STEP, [600.0, 400.0], CANVAS) {}
        assert!((view.scale() - SCALE_RANGE.1).abs() < 1.0);
        while view.zoom(1.0 / ZOOM_STEP, [600.0, 400.0], CANVAS) {}
        assert_eq!(view.scale(), SCALE_RANGE.0);
    }

    #[test]
    fn fitting_shows_all_of_the_bounds() {
        let bounds = Bounds::spanning(point(48.26, 54.61), point(109.0, 85.0));
        let mut view = Viewport::default();
        view.fit(bounds, CANVAS);
        let (width, height) = bounds.size();
        // the sheet is taller than the canvas's share, relatively: width binds
        assert!((f64::from(view.scale()) * width - 0.9 * 1200.0).abs() < 1e-3);
        assert!(f64::from(view.scale()) * height < 0.9 * 800.0);
        assert!(close(view.centre(), bounds.centre()));
        let visible = view.visible(CANVAS);
        assert!(visible.contains(bounds.min) && visible.contains(bounds.max));

        // a tall drawing is bound by the canvas's height
        view.fit(
            Bounds::spanning(point(0.0, 0.0), point(10.0, 200.0)),
            CANVAS,
        );
        assert!((f64::from(view.scale()) * 200.0 - 0.9 * 800.0).abs() < 1e-3);
    }

    #[test]
    fn fitting_nothing_opens_at_home() {
        let mut view = Viewport::default();
        view.zoom_step(true, CANVAS);
        view.fit(Bounds::EMPTY, CANVAS);
        assert_eq!(view, Viewport::default());
        view.fit(Bounds::spanning(point(1.0, 1.0), point(1.0, 5.0)), CANVAS);
        assert_eq!(view, Viewport::default(), "no width");
    }

    #[test]
    fn bounds_grow_intersect_and_inflate() {
        let mut bounds = Bounds::EMPTY;
        assert!(bounds.is_empty());
        assert!(!bounds.contains(point(0.0, 0.0)));
        assert!(!bounds.intersects(Bounds::around(point(0.0, 0.0), 1.0, 1.0)));
        bounds.extend(point(10.0, 20.0));
        bounds.extend(point(-4.0, 3.0));
        assert_eq!(
            bounds,
            Bounds::spanning(point(10.0, 20.0), point(-4.0, 3.0))
        );
        assert_eq!(bounds.size(), (14.0, 17.0));
        assert!(close(bounds.centre(), point(3.0, 11.5)));
        assert!(bounds.contains(point(3.0, 11.5)));
        assert!(!bounds.contains(point(3.0, 21.0)));

        let inside = Bounds::around(point(3.0, 11.5), 1.0, 1.0);
        let outside = Bounds::around(point(30.0, 11.5), 1.0, 1.0);
        let touching = Bounds::spanning(point(10.0, 0.0), point(12.0, 25.0));
        assert!(bounds.intersects(inside));
        assert!(inside.intersects(bounds));
        assert!(!bounds.intersects(outside));
        assert!(bounds.intersects(touching), "sharing an edge counts");
        assert_eq!(bounds.union(inside), bounds);
        assert_eq!(
            bounds.union(outside),
            Bounds::spanning(point(31.0, 20.0), point(-4.0, 3.0))
        );

        let grown = bounds.inflated(2.0);
        assert_eq!(grown.size(), (18.0, 21.0));
        // just outside the bounds, but inside the grown ones
        let near = Bounds::around(point(11.5, 11.5), 0.5, 0.5);
        assert!(!bounds.contains(near.min));
        assert!(grown.contains(near.min) && grown.contains(near.max));
        assert_eq!(Bounds::EMPTY.inflated(2.0), Bounds::EMPTY);
    }
}
