//! The schematic view: what the code means, drawn with the seeded symbol
//! bodies.

use std::collections::BTreeSet;

use eframe::egui;
use egui::epaint::{PathShape, TextShape};
use cw_core::schematic::{Item, Schematic};

use crate::drawing::{Drawing, Element, Ink, Part, Primitive};
use crate::highlight::Highlight;
use crate::nav::{Click, Nav};
use crate::theme;
use crate::viewport::{Bounds, Canvas};

/// The grid of the sheet, in millimetres: KiCad's 100 mil.
const GRID: f64 = 2.54;

/// The floor a stroke is drawn at, in points, so a thin line stays visible.
const LINE_FLOOR: f32 = 1.0;

/// The floor a text element is drawn at, in points; below it the text is
/// dropped rather than drawn illegibly small.
const TEXT_FLOOR: f32 = 2.0;

/// The background fill KiCad's dark sheet uses for filled shapes.
const BACKGROUND_FILL: egui::Color32 = egui::Color32::from_rgb(64, 64, 64);

/// How far a click may miss an element's drawn geometry and still count as
/// a hit, in points.
const HIT_TOLERANCE: f32 = 8.0;

/// What the schematic view shows.
pub struct Scene<'a> {
    pub schematic: &'a Schematic,
    /// `schematic`, drawn.
    pub drawing: &'a Drawing,
    /// Tints each symbol with its heat colour, the ramp the Thermal
    /// table's swatches use.
    pub thermal: Option<&'a cw_thermal::ThermalReport>,
    pub lit: &'a Highlight,
    /// The lights and buttons, while the firmware runs.
    pub live: Option<&'a crate::live::Glow>,
    /// Whether a click does anything, which the pointer then shows.
    pub clickable: bool,
}

/// Where a symbol is on its sheet.
pub(crate) fn extent(symbol: &cw_core::schematic::SymbolInstance, drawing: &Drawing) -> Bounds {
    drawing
        .elements()
        .iter()
        .find(|element| element.item == symbol.uuid && element.ink == Ink::Symbol)
        .map(|element| element.bounds)
        .filter(|bounds| !bounds.is_empty())
        .unwrap_or_else(|| Bounds::around(symbol.at.position, 2.54, 2.54))
}

/// The box around those of `parts`, by reference, that are on the sheet.
pub fn place(schematic: &Schematic, drawing: &Drawing, parts: &BTreeSet<String>) -> Bounds {
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    });
    symbols
        .filter(|symbol| parts.contains(&cw_thermal::reference_of(symbol)))
        .fold(Bounds::EMPTY, |all, symbol| all.union(extent(symbol, drawing)))
}

/// Draws the schematic in `rect` and returns the item clicked.
pub fn show(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    nav: &mut Nav,
) -> Option<Click<uuid::Uuid>> {
    draw(ui, rect, scene, nav).0
}

/// Like [`show`], and also returns what the mouse does there.
pub fn draw(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    scene: &Scene,
    nav: &mut Nav,
) -> (Option<Click<uuid::Uuid>>, egui::Response) {
    let drawing = scene.drawing;
    let response = nav.interact(ui, rect, drawing.bounds());
    let painter = ui.painter().with_clip_rect(rect);
    nav.paint_grid(&painter, rect, GRID);
    let scale = nav.scale();

    let on = response.clicked().then(|| {
        let at = nav.to_document(rect, response.interact_pointer_pos()?);
        let tolerance = f64::from(HIT_TOLERANCE) / f64::from(scale);
        drawing.hit(at, tolerance).map(|hit| hit.item)
    });
    let clicked = on.map(|on| Click { on, twice: response.double_clicked() });
    if let Some(pointer) = response.hover_pos().filter(|_| scene.clickable && !response.dragged()) {
        let tolerance = f64::from(HIT_TOLERANCE) / f64::from(scale);
        let hit = drawing.hit(nav.to_document(rect, pointer), tolerance);
        if hit.is_some_and(|hit| leads_somewhere(scene.schematic, hit.item)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    if clicked.as_ref().is_some_and(|click| click.twice && click.on.is_none()) && !nav.hands {
        nav.fit();
        ui.ctx().request_repaint();
    }

    let viewport = nav.viewport();
    let canvas: Canvas = [rect.width(), rect.height()];
    let view = viewport.visible(canvas);
    let at_point = |point: cw_core::geometry::Point| nav.to_screen(rect, [point.x.0, point.y.0]);
    // Under the ink, so wires and text stay crisp: the heat of each symbol
    // and the mark of the one picked.
    let heat: std::collections::HashMap<&str, egui::Color32> =
        scene.thermal.map(theme::warm_parts).unwrap_or_default();
    for item in &scene.schematic.items {
        let Item::Symbol(symbol) = item else {
            continue;
        };
        let reference = cw_thermal::reference_of(symbol);
        let (colour, picked) =
            (heat.get(reference.as_str()), scene.lit.parts.contains(&reference));
        let bright = scene.live.and_then(|live| live.lamps.get(&reference)).copied();
        let closed = scene.live.is_some_and(|live| live.contacts.get(&reference) == Some(&true));
        if colour.is_none() && !picked && bright.is_none() && !closed {
            continue;
        }
        let extent = extent(symbol, drawing);
        let body = egui::Rect::from_two_pos(at_point(extent.min), at_point(extent.max));
        if let Some(colour) = colour {
            painter.rect_filled(body.expand(3.0), 4.0, *colour);
        }
        if let (Some(bright), Some(live)) = (bright, scene.live) {
            crate::live::paint_glow(&painter, body, live.colour(&reference), bright);
        }
        if closed {
            painter.rect_filled(body.expand(3.0), 4.0, theme::GOOD.gamma_multiply(0.35));
        }
        if picked {
            let mark = body.expand(5.0);
            painter.rect_filled(mark, 4.0, theme::PICKED.gamma_multiply(0.12));
            let edge = egui::Stroke::new(1.5_f32, theme::PICKED);
            painter.rect_stroke(mark, 4.0, edge, egui::StrokeKind::Middle);
        }
    }

    // Between the pieces of the net clicked, which only its name joins.
    for (from, to) in scene.lit.ties(scene.schematic) {
        let line = egui::Stroke::new(1.5_f32, theme::PICKED.gamma_multiply(0.8));
        if let Some(ends) = within(rect, at_point(from), at_point(to)) {
            painter.extend(egui::Shape::dashed_line(&ends, line, 7.0, 5.0));
        }
    }

    let lit = |element: &Element| match &element.part {
        Part::Pin(number) => scene.lit.has_pin(element.item, number),
        Part::Item => scene.lit.has_item(element.item),
    };
    // What is pointed out comes last, over what it crosses.
    let (picked, plain): (Vec<_>, Vec<_>) = drawing.visible(view).partition(|e| lit(e));
    let plain = plain.into_iter().map(|element| (element, false));
    for (element, lit) in plain.chain(picked.into_iter().map(|element| (element, true))) {
        let ink = if lit { theme::PICKED } else { colour(element.ink) };
        for primitive in &element.primitives {
            match primitive {
                Primitive::Path {
                    points,
                    closed,
                    width,
                    fill,
                } => {
                    let points: Vec<egui::Pos2> = points.iter().map(|p| at_point(*p)).collect();
                    if points.len() < 2 {
                        continue;
                    }
                    let mut stroke = stroke(*width, scale, ink);
                    if lit {
                        stroke.width = stroke.width.max(1.5) * 1.6;
                    }
                    let filled = *closed && points.len() > 2;
                    painter.add(egui::Shape::Path(PathShape {
                        points,
                        closed: filled,
                        fill: if filled {
                            fill_colour(*fill, ink)
                        } else {
                            egui::Color32::TRANSPARENT
                        },
                        stroke: stroke.into(),
                    }));
                }
                Primitive::Circle {
                    centre,
                    radius,
                    width,
                    fill,
                } => {
                    let centre = at_point(*centre);
                    let radius = (radius * f64::from(scale)) as f32;
                    let fill = fill_colour(*fill, ink);
                    if fill != egui::Color32::TRANSPARENT {
                        painter.circle_filled(centre, radius, fill);
                    }
                    if *width > 0.0 {
                        painter.circle_stroke(centre, radius, stroke(*width, scale, ink));
                    }
                }
                Primitive::Text(text) => {
                    let height = (text.size * f64::from(scale)) as f32;
                    if height < TEXT_FLOOR {
                        continue;
                    }
                    let galley = ui.fonts(|fonts| {
                        fonts.layout(
                            text.text.clone(),
                            egui::FontId::proportional(height),
                            ink,
                            f32::INFINITY,
                        )
                    });
                    // The anchor puts a box of the galley's size, not of the
                    // text's estimated extent, where the drawing has it. The
                    // galley's size is in points; the drawing's is in
                    // millimetres, so the scale converts one to the other.
                    let (width, line) = (
                        f64::from(galley.size().x) / f64::from(scale),
                        f64::from(galley.size().y) / f64::from(scale),
                    );
                    let corner = crate::drawing::Xy(text.at.x.0, text.at.y.0)
                        + text.corner(width, line);
                    let pos = viewport.to_canvas(
                        cw_core::geometry::Point {
                            x: cw_core::geometry::Millimetres(corner.0),
                            y: cw_core::geometry::Millimetres(corner.1),
                        },
                        canvas,
                    );
                    // egui turns text clockwise; the sheet's angles are
                    // counter-clockwise.
                    let angle = -(text.angle as f32).to_radians();
                    painter.add(
                        TextShape::new(
                            egui::pos2(rect.left() + pos[0], rect.top() + pos[1]),
                            galley,
                            ink,
                        )
                        .with_angle(angle),
                    );
                }
            }
        }
    }
    (clicked, response)
}

/// Whether a click on `item` picks something: a part or a net.
fn leads_somewhere(schematic: &Schematic, item: uuid::Uuid) -> bool {
    schematic.items.iter().any(|other| match other {
        Item::Symbol(symbol) => symbol.uuid == item,
        Item::Wire(wire) => wire.uuid == item,
        Item::Junction(dot) => dot.uuid == item,
        Item::Label(label) => label.uuid == item,
        _ => false,
    })
}

/// The piece of a line that is in `rect`: zoomed in, the rest would be a
/// great many dashes that nobody sees.
fn within(rect: egui::Rect, from: egui::Pos2, to: egui::Pos2) -> Option<[egui::Pos2; 2]> {
    let way = to - from;
    let (mut first, mut last) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        let (low, high) = (rect.min[axis] - from[axis], rect.max[axis] - from[axis]);
        if way[axis] == 0.0 {
            if low > 0.0 || high < 0.0 {
                return None;
            }
            continue;
        }
        let (a, b) = (low / way[axis], high / way[axis]);
        first = first.max(a.min(b));
        last = last.min(a.max(b));
    }
    (first < last).then(|| [from + way * first, from + way * last])
}

/// The line of a primitive `width` millimetres wide, in points.
fn stroke(width: f64, scale: f32, colour: egui::Color32) -> egui::Stroke {
    egui::Stroke::new(((width * f64::from(scale)) as f32).max(LINE_FLOOR), colour)
}

/// The colour a fill paints inside, as KiCad's dark sheet has them; none
/// leaves the sheet showing.
fn fill_colour(fill: Option<cw_kicad::sch::Fill>, ink: egui::Color32) -> egui::Color32 {
    use cw_kicad::sch::Fill;
    match fill {
        None | Some(Fill::None) => egui::Color32::TRANSPARENT,
        Some(Fill::Outline) => ink,
        Some(Fill::Background) => BACKGROUND_FILL,
    }
}

/// The colour of an element's ink, as KiCad's dark sheet has them.
fn colour(ink: Ink) -> egui::Color32 {
    use cw_core::schematic::LabelKind;
    match ink {
        Ink::Wire | Ink::Junction => egui::Color32::from_rgb(0, 200, 0),
        Ink::Bus => egui::Color32::from_rgb(72, 128, 255),
        Ink::Symbol => egui::Color32::from_rgb(200, 200, 0),
        Ink::Pin => egui::Color32::from_rgb(200, 112, 72),
        Ink::Field => egui::Color32::from_rgb(220, 220, 160),
        Ink::NoConnect => egui::Color32::from_rgb(72, 128, 255),
        Ink::Label(LabelKind::Local) => egui::Color32::from_rgb(0, 200, 200),
        Ink::Label(LabelKind::Global) => egui::Color32::from_rgb(236, 100, 100),
        Ink::Label(LabelKind::Hierarchical) => egui::Color32::from_rgb(200, 120, 255),
        Ink::Label(LabelKind::Power) => egui::Color32::from_rgb(255, 140, 0),
        Ink::Sheet => egui::Color32::from_rgb(160, 160, 160),
        Ink::Text => egui::Color32::from_rgb(200, 200, 200),
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture the roundtrip test uses: the same constructs the app's
    /// canvas draws. Lowering it must give a non-empty drawing.
    const SKETCH: &str = r#"
project "sketch" {
    simulate {
        analysis dc
    }
}

VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402

VCC -- R1.pin1
R1.pin2 -- GND
"#;

    #[test]
    fn a_line_is_cut_at_the_edges_of_the_view() {
        use egui::pos2;
        let rect = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(100.0, 50.0));
        let cut = |a, b| within(rect, a, b);
        assert_eq!(cut(pos2(-100.0, 20.0), pos2(300.0, 20.0)), Some([pos2(0.0, 20.0), pos2(100.0, 20.0)]));
        assert_eq!(cut(pos2(10.0, 10.0), pos2(90.0, 40.0)), Some([pos2(10.0, 10.0), pos2(90.0, 40.0)]));
        assert_eq!(cut(pos2(-10.0, 60.0), pos2(300.0, 60.0)), None);
        assert_eq!(cut(pos2(-10.0, 20.0), pos2(-5.0, 90.0)), None);
    }

    #[test]
    fn a_lowered_sketch_draws_a_non_empty_drawing() {
        let (doc, diags, _) = cw_lang::parse(SKETCH);
        assert!(diags.is_empty(), "parses: {diags:?}");
        let lowered = cw_doc::lower(&doc).expect("lowers");
        let library = cw_kicad::seed_symbols::prefixed_symbols();
        let drawing = Drawing::new(&lowered.schematic, &library);
        assert!(
            !drawing.bounds().is_empty(),
            "drawing has extent: {:?}",
            drawing.bounds()
        );
        assert!(
            !drawing.elements().is_empty(),
            "drawing has elements: {:?}",
            drawing.elements().len()
        );
    }
}
