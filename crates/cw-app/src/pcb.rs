//! The PCB view: the board's copper, pads and missing connections, one
//! layer on top.

use std::collections::BTreeSet;

use eframe::egui;
use egui::epaint::PathShape;
use cw_core::geometry::{Millimetres, Point};
use cw_pcb::{Board, Layer, PadShape};

use crate::highlight::Highlight;
use crate::nav::{Click, Nav};
use crate::theme;
use crate::viewport::Bounds;

/// The board material.
pub const SUBSTRATE: egui::Color32 = egui::Color32::from_rgb(30, 52, 46);

/// The top copper layer's ink.
const TOP_COPPER: egui::Color32 = egui::Color32::from_rgb(255, 96, 96);

/// The bottom copper layer's ink.
const BOTTOM_COPPER: egui::Color32 = egui::Color32::from_rgb(96, 160, 255);

/// The inks of the layers inside the board, over again after the last.
const INNER_COPPER: [egui::Color32; 4] = [
    egui::Color32::from_rgb(112, 204, 128),
    egui::Color32::from_rgb(226, 148, 74),
    egui::Color32::from_rgb(88, 206, 206),
    egui::Color32::from_rgb(222, 116, 190),
];

/// The copper of a plane: see-through, so that tracks and the layers under
/// it stay in sight.
pub fn plane_ink(layer: Layer, on_top: bool) -> egui::Color32 {
    let [r, g, b, _] = solid(layer).to_array();
    egui::Color32::from_rgba_unmultiplied(r, g, b, if on_top { 84 } else { 20 })
}

/// What a layer is called in the window.
pub fn layer_label(layer: Layer) -> String {
    match layer {
        Layer::Fcu => "Top".into(),
        Layer::Inner(number) => format!("Inner {number}"),
        Layer::Bcu => "Bottom".into(),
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
    /// The copper layer on top; the others are dimmed.
    pub layer: Layer,
    /// The connections the copper has not made yet.
    pub rats: &'a [cw_pcb::Rat],
    /// Tints each footprint with its heat colour, the ramp the Thermal
    /// table's swatches use.
    pub thermal: Option<&'a cw_thermal::ThermalReport>,
    pub lit: &'a Highlight,
    /// Whether a board that states no outline is drawn with the body its 3D
    /// model gets around the parts: one from the code is.
    pub body: bool,
    /// Whether a click does anything, which the pointer then shows.
    pub clickable: bool,
}

/// The grid of the board, in millimetres.
const GRID: f64 = 1.0;

fn has_body(scene: &Scene) -> bool {
    scene.body || scene.board.outline.len() >= 3
}

/// The box around all that the view shows.
pub fn extent(scene: &Scene) -> Bounds {
    if has_body(scene) { board_body(scene.board) } else { board_bounds(scene.board) }
}

/// The box around those of `parts`, by reference, that are on the board.
pub fn place(board: &Board, parts: &BTreeSet<String>) -> Bounds {
    let footprints = board.footprints.iter().filter(|f| parts.contains(&f.reference));
    footprints.fold(Bounds::EMPTY, |all, footprint| all.union(footprint_body(footprint)))
}

/// Draws the board in `rect` and returns the reference of the footprint
/// clicked.
pub fn show(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    nav: &mut Nav,
) -> Option<Click<String>> {
    draw(ui, rect, scene, nav).0
}

/// Like [`show`], and also returns what the mouse does there.
pub fn draw(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    nav: &mut Nav,
) -> (Option<Click<String>>, egui::Response) {
    let (board, layer) = (scene.board, scene.layer);
    let has_body = has_body(scene);
    let bounds = extent(scene);
    let response = nav.interact(ui, rect, bounds);
    let painter = ui.painter().with_clip_rect(rect);
    nav.paint_grid(&painter, rect, GRID);
    if bounds.is_empty() {
        return (None, response);
    }
    let at = |point: [f64; 2]| nav.to_screen(rect, point);
    let mm = |value: f64| (value * f64::from(nav.scale())) as f32;
    let on_screen =
        |b: &Bounds| egui::Rect::from_two_pos(at([b.min.x.0, b.min.y.0]), at([b.max.x.0, b.max.y.0]));
    if let Some(edge) = cw_pcb::edge(board).filter(|_| has_body) {
        let mut mesh = egui::Mesh::default();
        for strip in cw_pcb::plane::strips(&edge) {
            let first = mesh.vertices.len() as u32;
            strip.iter().for_each(|corner| mesh.colored_vertex(at(*corner), SUBSTRATE));
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first, first + 2, first + 3);
        }
        painter.add(mesh);
        let rim = edge.iter().map(|corner| at(*corner)).collect();
        painter.add(PathShape::closed_line(rim, egui::Stroke::new(1.0_f32, SILK.gamma_multiply(0.5))));
    }

    let part_at = |pointer: egui::Pos2| {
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
    };
    let on = response.clicked().then(|| part_at(response.interact_pointer_pos()?));
    let hover = response.hover_pos().filter(|_| scene.clickable && !response.dragged());
    if hover.and_then(part_at).is_some() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let clicked = on.map(|on| Click { on, twice: response.double_clicked() });

    // The farthest first, and the chosen one over all.
    let order = |on: Layer| if on == layer { solid(on) } else { dim(on) };
    let mut layers = board.copper();
    if layer <= Layer::Fcu {
        layers.reverse();
    }
    layers.retain(|other| *other != layer);
    layers.push(layer);
    let fills = fills(ui.ctx(), board);
    for side in layers {
        for (number, zone) in board.zones.iter().enumerate().filter(|(_, zone)| zone.layer == side) {
            let lit = scene.lit.has_net(board, zone.net);
            let ink = match lit {
                true => theme::PICKED.gamma_multiply(if side == layer { 0.35 } else { 0.2 }),
                false => plane_ink(side, side == layer),
            };
            let mut mesh = egui::Mesh::default();
            for strip in &fills[number].0 {
                let first = mesh.vertices.len() as u32;
                strip.iter().for_each(|corner| mesh.colored_vertex(at(*corner), ink));
                mesh.add_triangle(first, first + 1, first + 2);
                mesh.add_triangle(first, first + 2, first + 3);
            }
            painter.add(mesh);
            let stroke = egui::Stroke::new(1.0_f32, order(side).gamma_multiply(0.6));
            if zone.fill.is_empty() {
                // There is no copper yet, but this is where it goes.
                let points = zone.polygon.iter().map(|corner| at(*corner)).collect();
                painter.add(PathShape::closed_line(points, stroke));
            } else if side == layer {
                for [a, b] in &fills[number].1 {
                    painter.line_segment([at(*a), at(*b)], stroke);
                }
            }
        }
        for segment in board.segments.iter().filter(|segment| segment.layer == side) {
            let width = mm(segment.width).max(LINE_FLOOR);
            let (start, end) = (at(segment.start), at(segment.end));
            let ink = match scene.lit.has_net(board, segment.net) {
                true if side == layer => theme::PICKED,
                true => theme::PICKED.gamma_multiply(0.6),
                false => order(side),
            };
            painter.line_segment([start, end], egui::Stroke::new(width, ink));
            for tip in [start, end] {
                painter.circle_filled(tip, width / 2.0, ink);
            }
        }
    }

    for area in board.bare_areas() {
        let ink = theme::WARN.gamma_multiply(if area.on(layer) { 0.7 } else { 0.25 });
        let stroke = egui::Stroke::new(1.0_f32, ink);
        let step = f64::from(9.0 / mm(1.0).max(1e-3)).max(0.8);
        for [a, b] in hatch(&area.polygon, step) {
            painter.line_segment([at(a), at(b)], egui::Stroke::new(1.0_f32, ink.gamma_multiply(0.5)));
        }
        painter.add(PathShape::closed_line(area.polygon.iter().map(|corner| at(*corner)).collect(), stroke));
    }

    // An area with a name is told by its edge alone.
    for area in &board.areas {
        let ink = theme::ACCENT.gamma_multiply(if area.on(layer) { 0.8 } else { 0.3 });
        let corners: Vec<egui::Pos2> = area.polygon.iter().map(|corner| at(*corner)).collect();
        let closed: Vec<egui::Pos2> = corners.iter().chain(corners.first()).copied().collect();
        painter.extend(egui::Shape::dashed_line(&closed, egui::Stroke::new(1.0_f32, ink), 6.0, 4.0));
        if let Some(first) = corners.iter().min_by(|a, b| (a.y + a.x).total_cmp(&(b.y + b.x))) {
            let font = egui::FontId::proportional(11.0);
            painter.text(*first + egui::vec2(3.0, 2.0), egui::Align2::LEFT_TOP, &area.name, font, ink);
        }
    }

    let heat: std::collections::HashMap<&str, egui::Color32> =
        scene.thermal.map(theme::warm_parts).unwrap_or_default();
    for footprint in &board.footprints {
        let body = on_screen(&footprint_body(footprint));
        let near = footprint.layer == layer;
        if let Some(colour) = heat.get(footprint.reference.as_str()) {
            painter.rect_filled(body, 2.0, colour.gamma_multiply(if near { 1.0 } else { 0.4 }));
        }
        for pad in &footprint.pads {
            let ink = match pad.layers.contains(&layer) {
                _ if scene.lit.has_pad(board, footprint, pad) => theme::PICKED,
                true => solid(layer),
                false => dim(pad.layers.first().copied().unwrap_or_default()),
            };
            draw_pad(&painter, at(footprint.pad_centre(pad)), mm, pad, ink);
        }
        let picked = scene.lit.parts.contains(&footprint.reference);
        let edge = if picked {
            egui::Stroke::new(2.0_f32, theme::PICKED)
        } else {
            egui::Stroke::new(1.0_f32, SILK.gamma_multiply(if near { 0.6 } else { 0.25 }))
        };
        let outline = body.expand(mm(0.3).max(2.0));
        painter.rect_stroke(outline, 1.0, edge, egui::StrokeKind::Outside);

        if let Some(label) = board.label(footprint) {
            let ink = match picked {
                true => theme::PICKED,
                false => SILK.gamma_multiply(if near { 1.0 } else { 0.45 }),
            };
            letter(&painter, at(label.at), mm(label.size), &label, ink);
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
        let ink = if scene.lit.has_net(board, via.net) {
            theme::PICKED
        } else if via.on(layer) {
            VIA
        } else { dim(Layer::Bcu) };
        painter.circle_filled(at(via.at), (mm(via.size) / 2.0).max(LINE_FLOOR), ink);
        if via.drill > 0.0 {
            painter.circle_filled(at(via.at), mm(via.drill) / 2.0, DRILL);
        }
    }
    for text in &board.texts {
        let ink = SILK.gamma_multiply(if text.layer == layer { 1.0 } else { 0.45 });
        letter(&painter, at(text.at), mm(text.size), text, ink);
    }
    for rat in scene.rats {
        painter.line_segment([at(rat.a), at(rat.b)], egui::Stroke::new(1.0_f32, RATS));
    }
    // Where the mouse is, as `place` and `track` have it.
    if let Some(pointer) = response.hover_pos() {
        let Point { x, y } = nav.to_document(rect, pointer);
        painter.text(
            rect.right_bottom() - egui::vec2(8.0, 6.0),
            egui::Align2::RIGHT_BOTTOM,
            format!("{:.1}, {:.1}", x.0, y.0),
            egui::FontId::monospace(12.0),
            SILK,
        );
    }
    if clicked.as_ref().is_some_and(|click| click.twice && click.on.is_none()) && !nav.hands {
        nav.fit();
        ui.ctx().request_repaint();
    }
    (clicked, response)
}

/// Writes a text of the silkscreen around `centre`, with letters `high`.
fn letter(painter: &egui::Painter, centre: egui::Pos2, high: f32, text: &cw_pcb::Text, ink: egui::Color32) {
    // A font is measured with what is above and below its capitals.
    let size = high / 0.72;
    if size < LABEL_FLOOR {
        return;
    }
    let galley = painter.layout_no_wrap(text.text.clone(), egui::FontId::proportional(size), ink);
    let angle = -(text.rotation as f32).to_radians();
    let corner = egui::emath::Rot2::from_angle(angle) * (galley.size() / 2.0);
    painter.add(egui::epaint::TextShape::new(centre - corner, galley, ink).with_angle(angle));
}

/// Slanted lines over a polygon, `step` apart along its sides.
fn hatch(polygon: &[[f64; 2]], step: f64) -> Vec<[[f64; 2]; 2]> {
    // Each is where x + y is the same.
    let sums = || polygon.iter().map(|at| at[0] + at[1]);
    let (low, high) = (sums().fold(f64::INFINITY, f64::min), sums().fold(f64::NEG_INFINITY, f64::max));
    let mut lines = Vec::new();
    if !(low.is_finite() && step > 0.0) {
        return lines;
    }
    for number in (low / step).ceil() as i64..=(high / step).floor() as i64 {
        let sum = number as f64 * step;
        let mut met: Vec<[f64; 2]> = Vec::new();
        for (a, b) in polygon.iter().zip(polygon.iter().cycle().skip(1)) {
            let (from, to) = (a[0] + a[1] - sum, b[0] + b[1] - sum);
            if (from < 0.0) != (to < 0.0) {
                let along = from / (from - to);
                met.push([a[0] + along * (b[0] - a[0]), a[1] + along * (b[1] - a[1])]);
            }
        }
        met.sort_by(|a, b| a[0].total_cmp(&b[0]));
        lines.extend(met.as_chunks::<2>().0);
    }
    lines
}

/// The copper of each zone in strips, and its rim.
type Fills = Vec<(Vec<[[f64; 2]; 4]>, Vec<[[f64; 2]; 2]>)>;

/// The fills of the board's zones in pieces to draw, kept from one frame to
/// the next.
fn fills(ctx: &egui::Context, board: &Board) -> std::sync::Arc<Fills> {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for zone in &board.zones {
        zone.fill.len().hash(&mut hasher);
        for corner in zone.fill.iter().flatten() {
            corner.map(f64::to_bits).hash(&mut hasher);
        }
    }
    let (key, id) = (hasher.finish(), egui::Id::new("fills of the board"));
    type Kept = (u64, std::sync::Arc<Fills>);
    if let Some((_, fills)) = ctx.data(|data| data.get_temp::<Kept>(id)).filter(|kept| kept.0 == key) {
        return fills;
    }
    let pieces = |zone: &cw_pcb::Zone| {
        let strips = zone.fill.iter().flat_map(|polygon| cw_pcb::plane::strips(polygon));
        let rim = zone.fill.iter().flat_map(|polygon| cw_pcb::plane::rim(polygon));
        (strips.collect(), rim.collect())
    };
    let fills = std::sync::Arc::new(board.zones.iter().map(pieces).collect::<Fills>());
    ctx.data_mut(|data| data.insert_temp(id, (key, fills.clone())));
    fills
}

/// Draws one pad at `centre`, as its shape and turned as it is, with its
/// drill hole.
fn draw_pad(
    painter: &egui::Painter,
    centre: egui::Pos2,
    mm: impl Fn(f64) -> f32,
    pad: &cw_pcb::Pad,
    ink: egui::Color32,
) {
    let [w, h] = pad.extent().map(&mm);
    let square = pad.rotation.rem_euclid(90.0) < 0.01;
    let rounding = match pad.shape {
        PadShape::Round | PadShape::Oval => 0.5,
        PadShape::Roundrect => pad.round.unwrap_or(cw_pcb::Pad::ROUND) as f32,
        _ => 0.0,
    };
    for strip in pad.own.iter().flat_map(|shape| cw_pcb::plane::strips(shape)) {
        let corners = strip.map(|corner| cw_pcb::rotated(corner, pad.rotation));
        let corners = corners.map(|[x, y]| centre + egui::vec2(mm(x), mm(y)));
        painter.add(PathShape::convex_polygon(corners.to_vec(), ink, egui::Stroke::NONE));
    }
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
pub(crate) fn footprint_body(footprint: &cw_pcb::Footprint) -> Bounds {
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

/// The box around the board material.
fn board_body(board: &Board) -> Bounds {
    bounds_of(cw_pcb::body(board))
}

/// The box around everything on the board.
fn board_bounds(board: &Board) -> Bounds {
    bounds_of(cw_pcb::bounds(board))
}

fn bounds_of(corners: Option<([f64; 2], [f64; 2])>) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    for [x, y] in corners.into_iter().flat_map(|(min, max)| [min, max]) {
        bounds.extend(Point { x: Millimetres(x), y: Millimetres(y) });
    }
    bounds
}

/// The solid copper ink of a layer.
pub(crate) fn solid(layer: Layer) -> egui::Color32 {
    match layer {
        Layer::Fcu => TOP_COPPER,
        Layer::Inner(number) => {
            INNER_COPPER[(usize::from(number) + INNER_COPPER.len() - 1) % INNER_COPPER.len()]
        }
        Layer::Bcu => BOTTOM_COPPER,
    }
}

/// The dimmed copper ink of a layer: the same hue, much darker, so the
/// other layer reads as under it.
fn dim(layer: Layer) -> egui::Color32 {
    let [r, g, b, _] = solid(layer).to_array();
    let dark = |value: u8| (f32::from(value) * 0.36) as u8;
    egui::Color32::from_rgb(dark(r), dark(g), dark(b))
}
