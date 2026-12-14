//! The schematic canvas below the code editor: the lowered schematic of the
//! open DSL buffer, drawn with the seeded symbol bodies, fitted to the pane.
//!
//! This is the read half of the split view — the canvas that shows what the
//! buffer means. It is stateless: every frame the drawing is rebuilt from
//! the workbench's [`elec_core::schematic::Schematic`], and the viewport is
//! re-fitted to its bounds, so the canvas always shows the whole schematic
//! without pan or zoom state.

use eframe::egui;
use egui::epaint::{PathShape, TextShape};
use elec_kicad::sch::LibSymbol;

use crate::drawing::{Drawing, Ink, Primitive};
use crate::viewport::{Canvas, Viewport};

/// The colour of the sheet the drawing sits on, as KiCad's dark sheet has it.
const SHEET: egui::Color32 = egui::Color32::from_rgb(12, 12, 12);

/// The floor a stroke is drawn at, in points, so a thin line stays visible.
const LINE_FLOOR: f32 = 1.0;

/// The floor a text element is drawn at, in points; below it the text is
/// dropped rather than drawn illegibly small.
const TEXT_FLOOR: f32 = 2.0;

/// The outline fill KiCad's dark sheet uses for filled shapes.
const OUTLINE_FILL: egui::Color32 = egui::Color32::from_rgb(24, 24, 24);

/// The background fill KiCad's dark sheet uses for filled shapes.
const BACKGROUND_FILL: egui::Color32 = egui::Color32::from_rgb(64, 64, 64);

/// How far a click may miss an element's drawn geometry and still count as
/// a hit, in points.
const HIT_TOLERANCE: f32 = 8.0;

/// Draws `schematic` in the pane `ui` owns, fitted to the drawing's bounds.
/// The canvas is rebuilt from scratch every frame, so this is the whole
/// rendering; the pane must be at least a point tall.
///
/// Clicks on a symbol are pushed onto `clicks`: the UUID of the item that
/// was hit. The caller maps them back to the buffer.
///
/// `thermal`, when given, tints each symbol's body with its heat colour
/// (the same ramp the Thermal table's swatches use), so a hot part reads
/// hot on the canvas at a glance.
pub fn schematic(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    schematic: &elec_core::schematic::Schematic,
    clicks: &mut Vec<uuid::Uuid>,
    thermal: Option<&elec_thermal::ThermalReport>,
) {
    let canvas: Canvas = [rect.width(), rect.height()];

    let library: Vec<LibSymbol> = elec_kicad::seed_symbols::prefixed_symbols();
    let drawing = Drawing::new(schematic, &library);
    let bounds = drawing.bounds();

    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, SHEET);

    let mut viewport = Viewport::default();
    if bounds.is_empty() || canvas[0] <= 0.0 || canvas[1] <= 0.0 {
        return;
    }
    viewport.fit(bounds, canvas);
    let scale = viewport.scale();

    // Capture clicks on the pane. `Ui::interact` takes a rect in ui-space;
    // this child ui is laid out at `rect`, so the pane's own rect is it.
    let response = ui.interact(rect, egui::Id::new("schematic_canvas"), egui::Sense::click());
    if response.clicked() {
        let local = ui
            .input(|input| {
                input
                    .pointer
                    .latest_pos()
                    .map(|pos| [pos.x - rect.left(), pos.y - rect.top()])
            })
            .unwrap_or([0.0, 0.0]);
        let at = viewport.to_document(local, canvas);
        let tolerance = f64::from(HIT_TOLERANCE) / f64::from(scale);
        if let Some(hit) = drawing.hit(at, tolerance) {
            clicks.push(hit.item);
        }
    }

    let view = viewport.visible(canvas);
    let at_point = |point: elec_core::geometry::Point| {
        let [x, y] = viewport.to_canvas(point, canvas);
        egui::pos2(rect.left() + x, rect.top() + y)
    };
    // The thermal tint: a translucent heat-coloured rect over every
    // symbol's body, drawn before the elements so the wires and text stay
    // crisp on top. The colour is the same ramp the Thermal table's
    // swatches use, so canvas and table always agree.
    if let Some(report) = thermal {
        let colours: std::collections::HashMap<String, elec_thermal::Color> = report
            .parts
            .iter()
            .map(|part| (part.reference.clone(), report.colour_for(part)))
            .collect();
        for symbol in &schematic.items {
            let elec_core::schematic::Item::Symbol(symbol) = symbol else {
                continue;
            };
            let colour = colours.get(&elec_thermal::reference_of(symbol)).copied();
            let Some(colour) = colour else {
                continue;
            };
            let body = drawing
                .elements()
                .iter()
                .find(|element| element.item == symbol.uuid && element.ink == Ink::Symbol);
            let extent = body.map(|b| b.bounds).unwrap_or_else(|| {
                crate::viewport::Bounds::around(symbol.at.position, 2.54, 2.54)
            });
            if extent.is_empty() {
                continue;
            }
            let [x0, y0] = viewport.to_canvas(
                elec_core::geometry::Point {
                    x: elec_core::geometry::Millimetres(extent.min.x.0),
                    y: elec_core::geometry::Millimetres(extent.min.y.0),
                },
                canvas,
            );
            let [x1, y1] = viewport.to_canvas(
                elec_core::geometry::Point {
                    x: elec_core::geometry::Millimetres(extent.max.x.0),
                    y: elec_core::geometry::Millimetres(extent.max.y.0),
                },
                canvas,
            );
            let tint = egui::Rect::from_two_pos(
                egui::pos2(rect.left() + x0, rect.top() + y0),
                egui::pos2(rect.left() + x1, rect.top() + y1),
            );
            painter.rect_filled(tint, 2.0, heat_alpha(colour));
        }
    }

    for element in drawing.visible(view) {
        let ink = colour(element.ink);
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
                    let stroke = stroke(*width, scale, ink);
                    let filled = *closed && points.len() > 2;
                    painter.add(egui::Shape::Path(PathShape {
                        points,
                        closed: filled,
                        fill: if filled {
                            fill_colour(*fill)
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
                    let fill = fill_colour(*fill);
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
                        elec_core::geometry::Point {
                            x: elec_core::geometry::Millimetres(corner.0),
                            y: elec_core::geometry::Millimetres(corner.1),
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
}

/// The line of a primitive `width` millimetres wide, in points.
fn stroke(width: f64, scale: f32, colour: egui::Color32) -> egui::Stroke {
    egui::Stroke::new(((width * f64::from(scale)) as f32).max(LINE_FLOOR), colour)
}

/// The colour a fill paints inside, as KiCad's dark sheet has them; none
/// leaves the sheet showing.
fn fill_colour(fill: Option<elec_kicad::sch::Fill>) -> egui::Color32 {
    use elec_kicad::sch::Fill;
    match fill {
        None | Some(Fill::None) => egui::Color32::TRANSPARENT,
        Some(Fill::Outline) => OUTLINE_FILL,
        Some(Fill::Background) => BACKGROUND_FILL,
    }
}

/// A heat colour made translucent, so a symbol's body still reads through
/// the tint.
fn heat_alpha(colour: elec_thermal::Color) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(colour.r, colour.g, colour.b, 110)
}

/// The colour of an element's ink, as KiCad's dark sheet has them.
fn colour(ink: Ink) -> egui::Color32 {
    use elec_core::schematic::LabelKind;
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
    fn a_lowered_sketch_draws_a_non_empty_drawing() {
        let (doc, diags, _) = elec_lang::parse(SKETCH);
        assert!(diags.is_empty(), "parses: {diags:?}");
        let lowered = elec_doc::lower(&doc).expect("lowers");
        let library = elec_kicad::seed_symbols::prefixed_symbols();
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
