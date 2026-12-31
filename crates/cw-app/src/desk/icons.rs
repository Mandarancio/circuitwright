//! The window's icons, drawn from lines so that they are sharp at any size
//! and need no font.

use eframe::egui::{self, Color32, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, vec2};

use crate::layout::View;

/// What an icon shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    View(View),
    SplitRight,
    SplitDown,
    Maximize,
    Restore,
    Close,
    Run,
    Add,
}

/// Paints `icon` in a square around `centre`, `size` points large.
pub fn paint(painter: &egui::Painter, centre: Pos2, size: f32, icon: Icon, colour: Color32) {
    // The icons are drawn on a square from -1 to 1.
    let at = |x: f32, y: f32| centre + vec2(x, y) * (size / 2.0);
    let stroke = Stroke::new((size / 11.0).max(1.1), colour);
    let line = |points: &[(f32, f32)]| {
        let points = points.iter().map(|(x, y)| at(*x, *y)).collect();
        painter.add(egui::Shape::line(points, stroke));
    };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32| {
        let rect = Rect::from_two_pos(at(x0, y0), at(x1, y1));
        painter.rect_stroke(rect, 1.5, stroke, StrokeKind::Middle);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * size / 2.0, colour);
    };
    match icon {
        Icon::SplitRight => {
            frame(-0.8, -0.7, 0.8, 0.7);
            line(&[(0.0, -0.7), (0.0, 0.7)]);
        }
        Icon::SplitDown => {
            frame(-0.8, -0.7, 0.8, 0.7);
            line(&[(-0.8, 0.0), (0.8, 0.0)]);
        }
        Icon::Maximize => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                line(&[(0.75 * x, 0.2 * y), (0.75 * x, 0.75 * y), (0.2 * x, 0.75 * y)]);
            }
        }
        Icon::Restore => {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                line(&[(0.25 * x, 0.8 * y), (0.25 * x, 0.25 * y), (0.8 * x, 0.25 * y)]);
            }
        }
        Icon::Close => {
            line(&[(-0.6, -0.6), (0.6, 0.6)]);
            line(&[(0.6, -0.6), (-0.6, 0.6)]);
        }
        Icon::Run => {
            let points = vec![at(-0.5, -0.75), at(0.75, 0.0), at(-0.5, 0.75)];
            painter.add(egui::Shape::convex_polygon(points, colour, Stroke::NONE));
        }
        Icon::Add => {
            line(&[(-0.7, 0.0), (0.7, 0.0)]);
            line(&[(0.0, -0.7), (0.0, 0.7)]);
        }
        Icon::View(View::Files) => {
            line(&[(-0.85, 0.65), (-0.85, -0.65), (-0.2, -0.65), (0.05, -0.35), (0.85, -0.35)]);
            line(&[(0.85, -0.35), (0.85, 0.65), (-0.85, 0.65)]);
        }
        Icon::View(View::Editor) => {
            line(&[(-0.35, -0.6), (-0.9, 0.0), (-0.35, 0.6)]);
            line(&[(0.35, -0.6), (0.9, 0.0), (0.35, 0.6)]);
        }
        Icon::View(View::Schematic) => {
            line(&[(-1.0, 0.0), (-0.6, 0.0)]);
            line(&[(0.6, 0.0), (1.0, 0.0)]);
            frame(-0.6, -0.3, 0.6, 0.3);
        }
        Icon::View(View::Pcb) => {
            line(&[(-0.6, -0.6), (0.0, -0.6), (0.6, 0.0), (0.6, 0.6)]);
            dot(-0.65, -0.6, 0.28);
            dot(0.6, 0.65, 0.28);
            dot(-0.5, 0.5, 0.22);
        }
        Icon::View(View::View3d) => {
            line(&[(0.0, -0.9), (0.8, -0.45), (0.8, 0.45), (0.0, 0.9)]);
            line(&[(0.0, 0.9), (-0.8, 0.45), (-0.8, -0.45), (0.0, -0.9)]);
            line(&[(-0.8, -0.45), (0.0, 0.0), (0.8, -0.45)]);
            line(&[(0.0, 0.0), (0.0, 0.9)]);
        }
        Icon::View(View::Plots) => {
            line(&[(-0.85, -0.8), (-0.85, 0.8), (0.9, 0.8)]);
            line(&[(-0.6, 0.4), (-0.2, -0.3), (0.2, 0.15), (0.8, -0.65)]);
        }
        Icon::View(View::Thermal) => {
            line(&[(0.0, -0.8), (0.0, 0.3)]);
            dot(0.0, 0.5, 0.38);
            line(&[(0.35, -0.6), (0.65, -0.6)]);
            line(&[(0.35, -0.15), (0.65, -0.15)]);
        }
        Icon::View(View::Tests) => line(&[(-0.75, 0.05), (-0.2, 0.6), (0.8, -0.6)]),
        Icon::View(View::Live) => {
            line(&[(-0.95, 0.5), (-0.55, 0.5), (-0.55, -0.5), (-0.1, -0.5), (-0.1, 0.5), (0.35, 0.5), (0.35, -0.5), (0.95, -0.5)]);
        }
        Icon::View(View::Problems) => {
            line(&[(0.0, -0.85), (0.9, 0.75), (-0.9, 0.75), (0.0, -0.85)]);
            line(&[(0.0, -0.25), (0.0, 0.25)]);
            dot(0.0, 0.5, 0.1);
        }
        Icon::View(View::Parts) => {
            frame(-0.45, -0.75, 0.45, 0.75);
            for y in [-0.45, 0.0, 0.45] {
                line(&[(-0.85, y), (-0.45, y)]);
                line(&[(0.45, y), (0.85, y)]);
            }
        }
        Icon::View(View::Assistant) => {
            line(&[(-0.3, 0.5), (-0.85, 0.5), (-0.85, -0.65), (0.85, -0.65), (0.85, 0.5)]);
            line(&[(0.85, 0.5), (0.15, 0.5), (-0.3, 0.9), (-0.3, 0.5)]);
            line(&[(-0.45, -0.25), (0.45, -0.25)]);
            line(&[(-0.45, 0.1), (0.15, 0.1)]);
        }
        Icon::View(View::Sheet) => {
            frame(-0.7, -0.85, 0.7, 0.85);
            line(&[(-0.35, -0.35), (0.35, -0.35)]);
            line(&[(-0.35, 0.05), (0.35, 0.05)]);
            line(&[(-0.35, 0.45), (0.05, 0.45)]);
        }
    }
}

/// A button that is only an icon; `hint` says what it does.
pub fn button(ui: &mut Ui, icon: Icon, hint: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() {
        ui.painter().rect_filled(rect, 4.0, visuals.bg_fill);
    }
    let colour = if response.hovered() { visuals.text_color() } else { crate::theme::FAINT };
    paint(ui.painter(), rect.center(), 11.0, icon, colour);
    let label = hint.to_owned();
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, true, label.clone())
    });
    response.on_hover_text(hint)
}

/// A coloured dot in a line of text: the fonts have none.
pub fn dot(ui: &mut Ui, colour: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, colour);
    response
}
