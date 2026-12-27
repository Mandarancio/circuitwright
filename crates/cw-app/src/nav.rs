//! Panning and zooming, the same in every 2D view.

use eframe::egui::{self, Pos2, Rect, Response, Sense, vec2};
use cw_core::geometry::{Millimetres, Point};

use crate::theme;
use crate::viewport::{Bounds, Canvas, Viewport};

/// How much a point of scrolling zooms.
const ZOOM_SPEED: f32 = 0.004;
/// The least room between two dots of the grid, in points.
const GRID_ROOM: f32 = 22.0;

/// A click in a view.
#[derive(Debug, Clone, PartialEq)]
pub struct Click<T> {
    /// What it is on, if anything.
    pub on: Option<T>,
    /// Whether it is the second of a double click.
    pub twice: bool,
}

/// Where a 2D view looks.
#[derive(Debug, Clone)]
pub struct Nav {
    viewport: Viewport,
    /// Whether the view keeps everything on screen; until the user moves
    /// it.
    fitted: bool,
}

impl Default for Nav {
    fn default() -> Self {
        Self { viewport: Viewport::default(), fitted: true }
    }
}

impl Nav {
    /// Keeps everything on screen, until the user moves the view.
    pub fn fit(&mut self) {
        self.fitted = true;
    }

    /// Handles the pointer over `rect`: a drag with any button pans, the
    /// wheel or a pinch zooms at the pointer. A double click is for the
    /// view: beside everything it should [`Nav::fit`].
    pub fn interact(&mut self, ui: &egui::Ui, rect: Rect, bounds: Bounds) -> Response {
        let response = ui.interact(rect, ui.id().with("canvas"), Sense::click_and_drag());
        let canvas = canvas(rect);
        let drag = response.drag_delta();
        if response.dragged() && drag != egui::Vec2::ZERO {
            self.viewport.pan([drag.x, drag.y]);
            self.fitted = false;
        }
        if let Some(pointer) = response.hover_pos() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta.y, i.zoom_delta()));
            let factor = (scroll * ZOOM_SPEED).exp() * pinch;
            if factor != 1.0 {
                let anchor = pointer - rect.min;
                self.viewport.zoom(factor, [anchor.x, anchor.y], canvas);
                self.fitted = false;
            }
        }
        if self.fitted && canvas[0] > 0.0 && canvas[1] > 0.0 {
            self.viewport.fit(bounds, canvas);
        }
        response
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    /// Points per millimetre.
    pub fn scale(&self) -> f32 {
        self.viewport.scale()
    }

    /// Where a document point is on the screen.
    pub fn to_screen(&self, rect: Rect, [x, y]: [f64; 2]) -> Pos2 {
        let point = Point { x: Millimetres(x), y: Millimetres(y) };
        let [x, y] = self.viewport.to_canvas(point, canvas(rect));
        rect.min + vec2(x, y)
    }

    /// The document point under a point of the screen.
    pub fn to_document(&self, rect: Rect, at: Pos2) -> Point {
        let at = at - rect.min;
        self.viewport.to_document([at.x, at.y], canvas(rect))
    }

    /// Paints the ground of the view: a grid of dots `step` millimetres
    /// apart, or as many times that as leaves room between them.
    pub fn paint_grid(&self, painter: &egui::Painter, rect: Rect, step: f64) {
        painter.rect_filled(rect, 0.0, theme::CANVAS);
        let mut step = step;
        while step * f64::from(self.scale()) < f64::from(GRID_ROOM) {
            step *= 2.0;
        }
        let from = self.to_document(rect, rect.min);
        let to = self.to_document(rect, rect.max);
        let range = |from: f64, to: f64| (from / step).ceil() as i64..=(to / step).floor() as i64;
        for column in range(from.x.0, to.x.0) {
            for row in range(from.y.0, to.y.0) {
                let at = self.to_screen(rect, [column as f64 * step, row as f64 * step]);
                painter.rect_filled(Rect::from_center_size(at, vec2(1.5, 1.5)), 0.0, theme::GRID);
            }
        }
    }
}

fn canvas(rect: Rect) -> Canvas {
    [rect.width(), rect.height()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, pos2};

    fn bounds(size: f64) -> Bounds {
        Bounds::spanning(
            Point { x: Millimetres(0.0), y: Millimetres(0.0) },
            Point { x: Millimetres(size), y: Millimetres(size) },
        )
    }

    fn frame(ctx: &egui::Context, nav: &mut Nav, size: f64, events: Vec<Event>) -> Rect {
        let mut rect = Rect::NOTHING;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                rect = ui.max_rect();
                nav.interact(ui, rect, bounds(size));
            });
        });
        rect
    }

    fn drag(ctx: &egui::Context, nav: &mut Nav, from: Pos2, to: Pos2) {
        let press = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        for event in
            [Event::PointerMoved(from), press(from, true), Event::PointerMoved(to), press(to, false)]
        {
            frame(ctx, nav, 100.0, vec![event]);
        }
    }

    #[test]
    fn the_drawing_follows_the_pointer() {
        let (ctx, mut nav) = (egui::Context::default(), Nav::default());
        let rect = frame(&ctx, &mut nav, 100.0, vec![]);
        let (from, to) = (pos2(200.0, 150.0), pos2(260.0, 120.0));
        let grabbed = nav.to_document(rect, from);
        drag(&ctx, &mut nav, from, to);
        let now = nav.to_screen(rect, [grabbed.x.0, grabbed.y.0]);
        assert!((now - to).length() < 0.5, "{now:?}");
    }

    #[test]
    fn a_view_the_user_moved_stays_put_when_the_drawing_grows() {
        let (ctx, mut nav) = (egui::Context::default(), Nav::default());
        frame(&ctx, &mut nav, 100.0, vec![]);
        drag(&ctx, &mut nav, pos2(200.0, 150.0), pos2(260.0, 120.0));
        let before = *nav.viewport();
        frame(&ctx, &mut nav, 300.0, vec![]);
        assert_eq!(nav.viewport(), &before);
        nav.fit();
        frame(&ctx, &mut nav, 300.0, vec![]);
        assert_ne!(nav.viewport(), &before);
    }

    #[test]
    fn an_untouched_view_keeps_a_growing_drawing_on_screen() {
        let (ctx, mut nav) = (egui::Context::default(), Nav::default());
        frame(&ctx, &mut nav, 100.0, vec![]);
        let rect = frame(&ctx, &mut nav, 300.0, vec![]);
        assert!(rect.contains(nav.to_screen(rect, [300.0, 300.0])));
    }
}
