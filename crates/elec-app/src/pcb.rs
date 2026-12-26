//! The PCB view: the board's copper, pads and missing connections, one
//! layer on top.

use eframe::egui;
use egui::epaint::PathShape;
use elec_core::geometry::{Millimetres, Point};
use elec_pcb::{Board, Layer, PadShape};

use crate::nav::Nav;
use crate::theme;
use crate::viewport::Bounds;

/// The board material.
pub const SUBSTRATE: egui::Color32 = egui::Color32::from_rgb(30, 52, 46);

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

/// The copper of a via, on every layer it joins.
const VIA: egui::Color32 = egui::Color32::from_rgb(196, 178, 112);

/// The drill hole of a through-hole pad or via.
const DRILL: egui::Color32 = egui::Color32::from_rgb(12, 12, 12);

/// The footprint outline and pad numbers.
const SILK: egui::Color32 = egui::Color32::from_rgb(220, 220, 220);

/// The floor a stroke is drawn at, in points, so a thin line stays visible.
const LINE_FLOOR: f32 = 1.0;

/// The floor a pad label is drawn at, in points; below it the label is
/// dropped rather than drawn illegibly small.
const LABEL_FLOOR: f32 = 6.0;

/// What the PCB view shows.
pub struct Scene<'a> {
    pub board: &'a Board,
    /// The copper layer on top; the other is dimmed.
    pub layer: Layer,
    /// The connections the copper has not made yet.
    pub rats: &'a [elec_pcb::Rat],
    /// Tints each footprint with its heat colour, the ramp the Thermal
    /// table's swatches use.
    pub thermal: Option<&'a elec_thermal::ThermalReport>,
    /// The part picked, by reference.
    pub selected: Option<&'a str>,
    /// Whether to draw the board body around the parts. The board model
    /// holds no outline, so only a board from the code, whose 3D model
    /// gets the same body, is drawn with one.
    pub body: bool,
}

/// The board material around the parts of a board without an outline of
/// its own, in millimetres.
pub(crate) const BODY_MARGIN: f64 = 2.0;

/// The grid of the board, in millimetres.
const GRID: f64 = 1.0;

/// Draws the board in `rect` and returns the reference of the footprint
/// clicked: `Some(None)` for a click on nothing.
pub fn show(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    nav: &mut Nav,
) -> Option<Option<String>> {
    let (board, layer) = (scene.board, scene.layer);
    let parts = board_bounds(board);
    let mut bounds = parts;
    if scene.body && !parts.is_empty() {
        bounds.min.x.0 -= BODY_MARGIN;
        bounds.min.y.0 -= BODY_MARGIN;
        bounds.max.x.0 += BODY_MARGIN;
        bounds.max.y.0 += BODY_MARGIN;
    }
    let response = nav.interact(ui, rect, bounds);
    let painter = ui.painter().with_clip_rect(rect);
    nav.paint_grid(&painter, rect, GRID);
    if bounds.is_empty() {
        return None;
    }
    let at = |point: [f64; 2]| nav.to_screen(rect, point);
    let mm = |value: f64| (value * f64::from(nav.scale())) as f32;
    let on_screen =
        |b: &Bounds| egui::Rect::from_two_pos(at([b.min.x.0, b.min.y.0]), at([b.max.x.0, b.max.y.0]));
    if scene.body {
        painter.rect_filled(on_screen(&bounds), 3.0, SUBSTRATE);
    }

    let clicked = response.clicked().then(|| {
        let pointer = response.interact_pointer_pos()?;
        board
            .footprints
            .iter()
            .filter(|f| on_screen(&footprint_body(f)).expand(4.0).contains(pointer))
            // The smallest is on top of what it lies within.
            .min_by(|a, b| {
                let area = |f| on_screen(&footprint_body(f)).area();
                area(a).total_cmp(&area(b))
            })
            .map(|f| f.reference.clone())
    });

    // The far side first, then the near one over it.
    let order = |on: Layer| if on == layer { solid(on) } else { dim(on) };
    let far = if layer == Layer::Fcu { Layer::Bcu } else { Layer::Fcu };
    for side in [far, layer] {
        for zone in &board.zones {
            let zone_layer = match zone.layer {
                elec_pcb::ZoneLayer::Fcu => Layer::Fcu,
                elec_pcb::ZoneLayer::Bcu => Layer::Bcu,
            };
            if zone_layer != side || zone.polygon.len() < 3 {
                continue;
            }
            // An outline as well as a tint: egui fills a hollow shape wrong.
            let points: Vec<egui::Pos2> = zone.polygon.iter().map(|p| at(*p)).collect();
            painter.add(PathShape {
                points,
                closed: true,
                fill: zone_fill(side).gamma_multiply(if side == layer { 1.0 } else { 0.4 }),
                stroke: egui::Stroke::new(1.0, order(side)).into(),
            });
        }
        for segment in board.segments.iter().filter(|segment| segment.layer == side) {
            let width = mm(segment.width).max(LINE_FLOOR);
            let (start, end) = (at(segment.start), at(segment.end));
            painter.line_segment([start, end], egui::Stroke::new(width, order(side)));
            for tip in [start, end] {
                painter.circle_filled(tip, width / 2.0, order(side));
            }
        }
    }

    let heat: std::collections::HashMap<&str, elec_thermal::Color> = scene
        .thermal
        .iter()
        .flat_map(|report| {
            report.parts.iter().map(|part| (part.reference.as_str(), report.colour_for(part)))
        })
        .collect();
    for footprint in &board.footprints {
        let body = on_screen(&footprint_body(footprint));
        let near = footprint.layer == layer;
        if let Some(colour) = heat.get(footprint.reference.as_str()) {
            let alpha = if near { 110 } else { 40 };
            let fill =
                egui::Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, alpha);
            painter.rect_filled(body, 2.0, fill);
        }
        for pad in &footprint.pads {
            let ink = if pad.layers.contains(&layer) { solid(layer) } else { dim(far) };
            draw_pad(&painter, at(footprint.pad_centre(pad)), mm, pad, ink);
        }
        let picked = scene.selected == Some(footprint.reference.as_str());
        let edge = if picked {
            egui::Stroke::new(2.0, theme::PICKED)
        } else {
            egui::Stroke::new(1.0, SILK.gamma_multiply(if near { 0.6 } else { 0.25 }))
        };
        let outline = body.expand(mm(0.3).max(2.0));
        painter.rect_stroke(outline, 1.0, edge, egui::StrokeKind::Outside);

        // Names, as large as the part has room for.
        let size = (mm(1.3)).min(16.0);
        if size >= LABEL_FLOOR && !footprint.reference.is_empty() {
            painter.text(
                outline.center_top() - egui::vec2(0.0, 3.0),
                egui::Align2::CENTER_BOTTOM,
                &footprint.reference,
                egui::FontId::proportional(size.max(10.0)),
                if picked { theme::PICKED } else { SILK },
            );
        }
        for pad in &footprint.pads {
            let room = mm(pad.extent()[0].min(pad.extent()[1])) * 0.6;
            if room >= LABEL_FLOOR {
                painter.text(
                    at(footprint.pad_centre(pad)),
                    egui::Align2::CENTER_CENTER,
                    &pad.number,
                    egui::FontId::proportional(room.min(14.0)),
                    egui::Color32::WHITE,
                );
            }
        }
    }
    for via in &board.vias {
        let ink = if via.layers.contains(&layer) { VIA } else { dim(far) };
        painter.circle_filled(at(via.at), (mm(via.size) / 2.0).max(LINE_FLOOR), ink);
        if via.drill > 0.0 {
            painter.circle_filled(at(via.at), mm(via.drill) / 2.0, DRILL);
        }
    }
    for rat in scene.rats {
        painter.line_segment([at(rat.a), at(rat.b)], egui::Stroke::new(1.0, RATS));
    }
    clicked
}

/// Draws one pad at `centre`, as its shape and turned as it is, with its
/// drill hole.
fn draw_pad(
    painter: &egui::Painter,
    centre: egui::Pos2,
    mm: impl Fn(f64) -> f32,
    pad: &elec_pcb::Pad,
    ink: egui::Color32,
) {
    let [w, h] = pad.extent().map(&mm);
    let square = pad.rotation.rem_euclid(90.0) < 0.01;
    let rounding = match pad.shape {
        PadShape::Round | PadShape::Oval => 0.5,
        PadShape::Roundrect => 0.25,
        _ => 0.0,
    };
    if pad.shape == PadShape::Round {
        painter.circle_filled(centre, (mm(pad.size[0]) / 2.0).max(LINE_FLOOR), ink);
    } else if square {
        let shape = egui::Rect::from_center_size(centre, egui::vec2(w, h));
        painter.rect_filled(shape, w.min(h) * rounding, ink);
    } else {
        let corners = pad.corners().map(|[x, y]| centre + egui::vec2(mm(x), mm(y)));
        painter.add(PathShape::convex_polygon(corners.to_vec(), ink, egui::Stroke::NONE));
    }
    if let Some(drill) = pad.drill.filter(|drill| *drill > 0.0) {
        painter.circle_filled(centre, mm(drill) / 2.0, DRILL);
    }
}

/// The footprint's axis-aligned body, in board coordinates: the smallest
/// box holding every pad.
fn footprint_body(footprint: &elec_pcb::Footprint) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    for pad in &footprint.pads {
        let centre = footprint.pad_centre(pad);
        let half = pad.extent().map(|side| side / 2.0);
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

/// The board's bounding box: every footprint, track, via and zone corner.
pub(crate) fn board_bounds(board: &Board) -> Bounds {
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