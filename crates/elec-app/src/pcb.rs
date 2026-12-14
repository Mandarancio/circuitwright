//! The PCB view: a `.kicad_pcb` board drawn in the workbench's view pane.
//!
//! This is the read half of the split view for boards — the canvas that
//! shows what the board means. It is stateless: every frame the drawing is
//! rebuilt from the [`elec_pcb::Board`], and the viewport is re-fitted to
//! the board's bounds, so the canvas always shows the whole board. The
//! caller keeps the pan/zoom [`Viewport`] between frames and the layer
//! toggle in its own state.

use eframe::egui;
use egui::epaint::{CircleShape, PathShape};
use elec_core::geometry::{Millimetres, Point};
use elec_pcb::{Board, Layer, PadShape};

use crate::viewport::{Bounds, Canvas, Viewport};

/// The colour of the board's substrate, as KiCad's dark view has it.
pub const SUBSTRATE: egui::Color32 = egui::Color32::from_rgb(20, 24, 30);

/// The top copper layer's ink.
const TOP_COPPER: egui::Color32 = egui::Color32::from_rgb(255, 96, 96);

/// The bottom copper layer's ink.
const BOTTOM_COPPER: egui::Color32 = egui::Color32::from_rgb(96, 160, 255);

/// The zone fill: the layer's copper at low alpha.
fn zone_fill(layer: Layer) -> egui::Color32 {
    match layer {
        Layer::Fcu => egui::Color32::from_rgba_unmultiplied(255, 96, 96, 40),
        Layer::Bcu => egui::Color32::from_rgba_unmultiplied(96, 160, 255, 40),
    }
}

/// The ratsnest line.
const RATS: egui::Color32 = egui::Color32::from_rgb(255, 224, 96);

/// The drill hole of a through-hole pad or via.
const DRILL: egui::Color32 = egui::Color32::from_rgb(12, 12, 12);

/// The footprint outline and pad numbers.
const SILK: egui::Color32 = egui::Color32::from_rgb(220, 220, 220);

/// The floor a stroke is drawn at, in points, so a thin line stays visible.
const LINE_FLOOR: f32 = 1.0;

/// The floor a pad label is drawn at, in points; below it the label is
/// dropped rather than drawn illegibly small.
const LABEL_FLOOR: f32 = 6.0;

/// Draws `board` in the pane `ui` owns, fitted to the board's bounds.
///
/// `layer` picks which copper layer is on top; the other layer is dimmed
/// underneath. `ratsnest_lines`, when given, is the netlist the view draws
/// as thin lines (the output of [`elec_pcb::ratsnest`]). `thermal`, when
/// given, tints each footprint's body with its heat colour (the same ramp
/// the Thermal table's swatches use), so a hot part reads hot on the board
/// at a glance.
pub fn pcb(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    board: &Board,
    viewport: &mut Viewport,
    layer: Layer,
    ratsnest_lines: Option<&[elec_pcb::ratsnest::Rat]>,
    thermal: Option<&elec_thermal::ThermalReport>,
    refit: &mut bool,
) {
    let canvas: Canvas = [rect.width(), rect.height()];
    let bounds = board_bounds(board);

    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, SUBSTRATE);

    if bounds.is_empty() || canvas[0] <= 0.0 || canvas[1] <= 0.0 {
        return;
    }
    // Pan and zoom: the middle mouse (or right) drag pans, the wheel zooms
    // about the pointer. `viewport` is the caller's, kept between frames.
    let response =
        ui.interact(rect, egui::Id::new("pcb_canvas"), egui::Sense::drag() | egui::Sense::click());
    if response.dragged() {
        let delta = response.drag_delta();
        viewport.pan([-delta.x, -delta.y]);
    }
    if response.double_clicked() {
        viewport.fit(bounds, canvas);
    }
    let zoom = ui.input(|input| input.smooth_scroll_delta.y);
    if zoom != 0.0 {
        let anchor = ui
            .input(|input| input.pointer.latest_pos())
            .map(|pos| [pos.x - rect.left(), pos.y - rect.top()])
            .unwrap_or([rect.width() / 2.0, rect.height() / 2.0]);
        let factor = if zoom > 0.0 { 1.1 } else { 1.0 / 1.1 };
        viewport.zoom(factor, anchor, canvas);
    }
    // Fit the board when the pane was just resized (the caller tracks the
    // pane size and sets this on change).
    if *refit {
        viewport.fit(bounds, canvas);
        *refit = false;
    }


    let at = |point: [f64; 2]| {
        let [x, y] = viewport.to_canvas(
            Point {
                x: Millimetres(point[0]),
                y: Millimetres(point[1]),
            },
            canvas,
        );
        egui::pos2(rect.left() + x, rect.top() + y)
    };
    let mm = |value: f64| (value * f64::from(viewport.scale())) as f32;

    // Zones first: the copper fill sits under the tracks and pads.
    for zone in &board.zones {
        if zone.polygon.len() < 3 {
            continue;
        }
        let zone_layer = match zone.layer {
            elec_pcb::ZoneLayer::Fcu => Layer::Fcu,
            elec_pcb::ZoneLayer::Bcu => Layer::Bcu,
        };
        let dimmed = zone_layer != layer;
        let fill = zone_fill(zone_layer);
        let points: Vec<egui::Pos2> = zone.polygon.iter().map(|p| at(*p)).collect();
        let paint = if dimmed {
            egui::Color32::from_rgba_unmultiplied(fill.r(), fill.g(), fill.b(), 12)
        } else {
            fill
        };
        painter.add(PathShape::convex_polygon(points, paint, egui::Stroke::NONE));
    }

    // Tracks, then vias, then pads: copper on top of copper.
    for segment in &board.segments {
        let dimmed = segment.layer != layer;
        let colour = if dimmed {
            dim(segment.layer)
        } else {
            solid(segment.layer)
        };
        let width = (mm(segment.width)).max(LINE_FLOOR);
        painter.line_segment([at(segment.start), at(segment.end)], egui::Stroke::new(width, colour));
    }
    for via in &board.vias {
        let dimmed = !via.layers.contains(&layer);
        let colour = if dimmed { dim(Layer::Fcu) } else { solid(Layer::Fcu) };
        let radius = (mm(via.size) / 2.0).max(LINE_FLOOR / 2.0);
        painter.add(CircleShape::filled(at(via.at), radius, colour));
        if via.drill > 0.0 {
            let drill_radius = (mm(via.drill) / 2.0).max(LINE_FLOOR / 2.0);
            painter.add(CircleShape::filled(at(via.at), drill_radius, DRILL));
        }
    }

    // Footprints: the body (thermal tint under the pads), the pads, and the
    // pad numbers.
    let heat: std::collections::HashMap<String, elec_thermal::Color> = thermal
        .map(|report| {
            report
                .parts
                .iter()
                .map(|part| (part.reference.clone(), report.colour_for(part)))
                .collect()
        })
        .unwrap_or_default();
    for footprint in &board.footprints {
        let dimmed = footprint.layer != layer;
        // The body: a translucent heat-tinted rect over the footprint's
        // extent, drawn before the pads so the pads stay crisp on top.
        if let Some(colour) = heat.get(&footprint.reference) {
            let body = footprint_body(footprint);
            let points = footprint_rect(
                [body.min.x.0, body.min.y.0],
                [body.max.x.0, body.max.y.0],
            );
            let fill = if dimmed {
                egui::Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, 40)
            } else {
                egui::Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, 110)
            };
            painter.add(PathShape::convex_polygon(
                points.iter().map(|p| at(*p)).collect::<Vec<_>>(),
                fill,
                egui::Stroke::NONE,
            ));
        }
        for pad in &footprint.pads {
            let centre = pad_centre(footprint, pad);
            draw_pad(&painter, &at, mm, centre, pad, dimmed);
        }
        // Pad numbers, when the scale is large enough to read them.
        if viewport.scale() >= LABEL_FLOOR {
            for pad in &footprint.pads {
                let centre = pad_centre(footprint, pad);
                let pos = at(centre);
                painter.text(
                    pos,
                    egui::Align2::CENTER_CENTER,
                    &pad.number,
                    egui::FontId::proportional(9.0),
                    SILK,
                );
            }
        }
    }

    // The ratsnest on top: the connections the copper has not made yet.
    if let Some(lines) = ratsnest_lines {
        for rat in lines {
            painter.line_segment(
                [at(rat.a), at(rat.b)],
                egui::Stroke::new(1.0, RATS),
            );
        }
    }
}

/// Draws one pad at `centre`, as its shape, with its drill hole and the
/// layer's ink.
fn draw_pad(
    painter: &egui::Painter,
    at: impl Fn([f64; 2]) -> egui::Pos2,
    mm: impl Fn(f64) -> f32,
    centre: [f64; 2],
    pad: &elec_pcb::Pad,
    dimmed: bool,
) {
    let colour = if dimmed { dim(Layer::Fcu) } else { solid(Layer::Fcu) };
    let w = mm(pad.size[0]);
    let h = mm(pad.size[1]);
    let centre = at(centre);
    match pad.shape {
        PadShape::Round => {
            painter.add(CircleShape::filled(centre, (w / 2.0).max(LINE_FLOOR / 2.0), colour));
        }
        PadShape::Roundrect | PadShape::Oval => {
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(w, h)),
                (w.min(h) / 2.0).max(0.0),
                colour,
            );
        }
        _ => {
            painter.rect_filled(
                egui::Rect::from_center_size(centre, egui::vec2(w, h)),
                0.0,
                colour,
            );
        }
    }
    if let Some(drill) = pad.drill {
        if drill > 0.0 {
            let radius = (mm(drill) / 2.0).max(LINE_FLOOR / 2.0);
            painter.add(CircleShape::filled(centre, radius, DRILL));
        }
    }
}

/// The footprint's axis-aligned body, in board coordinates: the smallest
/// box holding every pad.
fn footprint_body(footprint: &elec_pcb::Footprint) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    for pad in &footprint.pads {
        let centre = pad_centre(footprint, pad);
        let half = [pad.size[0] / 2.0, pad.size[1] / 2.0];
        bounds.extend(Point {
            x: Millimetres(centre[0] - half[0]),
            y: Millimetres(centre[1] - half[1]),
        });
        bounds.extend(Point {
            x: Millimetres(centre[0] + half[0]),
            y: Millimetres(centre[1] + half[1]),
        });
    }
    bounds
}

/// The four corners of the rect `min`..`max`, in board coordinates.
fn footprint_rect(min: [f64; 2], max: [f64; 2]) -> [[f64; 2]; 4] {
    [
        [min[0], min[1]],
        [max[0], min[1]],
        [max[0], max[1]],
        [min[0], max[1]],
    ]
}

/// A pad's centre in board coordinates: the footprint's rotation applied to
/// the pad's local position.
fn pad_centre(footprint: &elec_pcb::Footprint, pad: &elec_pcb::Pad) -> [f64; 2] {
    let cos = footprint.rotation.to_radians().cos();
    let sin = footprint.rotation.to_radians().sin();
    let x = pad.at[0] * cos - pad.at[1] * sin + footprint.at[0];
    let y = pad.at[0] * sin + pad.at[1] * cos + footprint.at[1];
    [x, y]
}

/// The board's bounding box: every footprint, track, via and zone corner.
fn board_bounds(board: &Board) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    for footprint in &board.footprints {
        let body = footprint_body(footprint);
        bounds.min.x = Millimetres(bounds.min.x.0.min(body.min.x.0));
        bounds.min.y = Millimetres(bounds.min.y.0.min(body.min.y.0));
        bounds.max.x = Millimetres(bounds.max.x.0.max(body.max.x.0));
        bounds.max.y = Millimetres(bounds.max.y.0.max(body.max.y.0));
    }
    for segment in &board.segments {
        bounds.extend(Point {
            x: Millimetres(segment.start[0]),
            y: Millimetres(segment.start[1]),
        });
        bounds.extend(Point {
            x: Millimetres(segment.end[0]),
            y: Millimetres(segment.end[1]),
        });
    }
    for via in &board.vias {
        bounds.extend(Point {
            x: Millimetres(via.at[0]),
            y: Millimetres(via.at[1]),
        });
    }
    for zone in &board.zones {
        for corner in &zone.polygon {
            bounds.extend(Point {
                x: Millimetres(corner[0]),
                y: Millimetres(corner[1]),
            });
        }
    }
    bounds
}

/// The solid copper ink of a layer.
fn solid(layer: Layer) -> egui::Color32 {
    match layer {
        Layer::Fcu => TOP_COPPER,
        Layer::Bcu => BOTTOM_COPPER,
    }
}

/// The dimmed copper ink of a layer: the same hue, much darker, so the
/// other layer reads as under it.
fn dim(layer: Layer) -> egui::Color32 {
    match layer {
        Layer::Fcu => egui::Color32::from_rgb(90, 34, 34),
        Layer::Bcu => egui::Color32::from_rgb(34, 56, 90),
    }
}