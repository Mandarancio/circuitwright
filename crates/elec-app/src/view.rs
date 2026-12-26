//! What the shell looks like: the status line, the canvas and, over them,
//! the palette or the help overlay, drawn with egui.
//!
//! The window ([`crate::app`] is the binary's) draws it every frame and
//! [`crate::render`] draws it once off-screen for a screenshot. The canvas
//! paints what [`Shell::visible`] lists of the drawing, in document
//! millimetres through the viewport, and hands the wheel and a drag of the
//! mouse to the shell.

use eframe::egui;
use egui::epaint::{PathShape, TextShape};
use egui::{
    Align, Color32, Event, FontId, MouseWheelUnit, PointerButton, Pos2, Sense, Shape, Stroke,
};

use crate::action::Action;
use crate::drawing::{Ink, Primitive};
use crate::shell::{Mode, Shell};
use crate::viewport::{WHEEL_LINES_PER_STEP, WHEEL_POINTS_PER_STEP};
use elec_kicad::sch::Fill;

/// The canvas's background: darker than the panels, as a sheet is in KiCad.
pub const SHEET: Color32 = Color32::from_rgb(12, 12, 12);
/// The colour of a symbol's body filled with its outline's colour.
const OUTLINE_FILL: Color32 = Color32::from_rgb(58, 58, 44);
/// The colour of a body filled with the background's colour.
const BACKGROUND_FILL: Color32 = Color32::from_rgb(40, 44, 48);
/// The least height of text that is drawn, in points: below it the glyphs
/// would be specks.
const TEXT_FLOOR: f32 = 2.0;
/// The least width of a line, in points, that a zoomed-out sheet still
/// shows.
const LINE_FLOOR: f32 = 1.0;

/// The colour of a selected element's outline.
const SELECT: Color32 = Color32::from_rgb(255, 176, 0);

/// Draws one frame of `shell`: the status line, the canvas and, over them,
/// the palette or the help overlay.
///
/// The window draws it every frame; [`crate::render::screenshot`] draws it
/// once, off-screen.
pub fn ui(shell: &mut Shell, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("status").show(ctx, |ui| status_line(shell, ui));
    let sheet = egui::Frame::NONE.fill(SHEET);
    egui::CentralPanel::default().frame(sheet).show(ctx, |ui| canvas(shell, ui));
    overlay(shell, ctx);
}

/// Draws `shell` within an area of the window.
pub fn ui_inside(shell: &mut Shell, ui: &mut egui::Ui) {
    egui::TopBottomPanel::bottom("status").show_inside(ui, |ui| status_line(shell, ui));
    let sheet = egui::Frame::NONE.fill(SHEET);
    egui::CentralPanel::default().frame(sheet).show_inside(ui, |ui| canvas(shell, ui));
    overlay(shell, ui.ctx());
}

fn overlay(shell: &mut Shell, ctx: &egui::Context) {
    match shell.mode() {
        Mode::Normal | Mode::DrawingWire | Mode::PlacingLabel => {}
        Mode::Palette => palette(shell, ctx),
        Mode::Help => help(shell, ctx),
        Mode::SymbolChooser => symbol_chooser(shell, ctx),
        Mode::EditingProperty => property_editor(shell, ctx),
    }
}

fn status_line(shell: &Shell, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.strong(shell.mode().name());
        ui.separator();
        ui.label(shell.status());
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            ui.weak(hint(shell, "palette", Action::OpenPalette));
            ui.separator();
            ui.weak(hint(shell, "help", Action::ToggleHelp));
        });
    });
}

/// `Ctrl+K palette`, with the key the keymap binds to `action` in the
/// active context; nothing when no key is bound to it.
fn hint(shell: &Shell, what: &str, action: Action) -> String {
    match shell.keymap().key_of(shell.context(), action) {
        Some(key) => format!("{key} {what}"),
        None => format!("<no key> {what}"),
    }
}

/// The canvas: the drawing in view, painted on a dark sheet, over which a
/// drag of the mouse pans and the wheel zooms.
fn canvas(shell: &mut Shell, ui: &mut egui::Ui) {
    let response = ui.allocate_rect(ui.max_rect(), Sense::click_and_drag());
    let rect = response.rect;
    shell.canvas_seen([rect.width(), rect.height()]);
    if response.hovered() {
        wheel(shell, ui, rect);
    }
    let dragged = [PointerButton::Primary, PointerButton::Middle]
        .into_iter()
        .any(|button| response.dragged_by(button));
    if dragged {
        let delta = response.drag_delta();
        shell.pan([delta.x, delta.y]);
    }
    select(shell, ui, &response, rect);
    paint(shell, ui, rect);
}

/// Selects with the left mouse over the canvas: a click picks the topmost
/// item under the pointer, `Shift` adds to what is already selected, and a
/// drag with `Shift` held selects what its box covers. A click that hits
/// nothing clears the selection.
fn select(shell: &mut Shell, ui: &egui::Ui, response: &egui::Response, rect: egui::Rect) {
    if !response.hovered() {
        return;
    }
    let shift = ui.input(|input| input.modifiers.shift);

    // In wire mode, clicks extend the wire; pointer moves update the preview.
    if shell.mode() == Mode::DrawingWire {
        if response.clicked() {
            let local = ui.input(|input| {
                input
                    .pointer
                    .latest_pos()
                    .map(|pos| [pos.x - rect.left(), pos.y - rect.top()])
            });
            if let Some(local) = local {
                let point = shell.viewport().to_document(local, shell.canvas());
                shell.wire_extend_at(point);
            }
        } else {
            // Update the pointer preview.
            let local = ui.input(|input| {
                input
                    .pointer
                    .latest_pos()
                    .map(|pos| [pos.x - rect.left(), pos.y - rect.top()])
            });
            let point = local.map(|p| shell.viewport().to_document(p, shell.canvas()));
            shell.wire_pointer(point);
        }
        return;
    }

    if shell.mode() != Mode::Normal {
        return;
    }

    if response.clicked() {
        let local = ui.input(|input| {
            input
                .pointer
                .latest_pos()
                .map(|pos| [pos.x - rect.left(), pos.y - rect.top()])
        });
        if let Some(local) = local {
            match shell.hit(local) {
                Some(hit) => shell.select(hit.item, shift),
                None => shell.clear_selection(),
            }
        }
    } else if shift && response.dragged() {
        // A drag with `Shift` is a box selection: the two corners, through
        // the viewport as a document box.
        let corners =
            ui.input(
                |input| match (input.pointer.press_origin(), input.pointer.latest_pos()) {
                    (Some(from), Some(to)) => {
                        Some((from - rect.min.to_vec2(), to - rect.min.to_vec2()))
                    }
                    _ => None,
                },
            );
        if let Some((from, to)) = corners {
            let view = shell.viewport();
            let canvas = shell.canvas();
            let a = view.to_document([from.x, from.y], canvas);
            let b = view.to_document([to.x, to.y], canvas);
            let bounds = crate::viewport::Bounds::spanning(a, b);
            shell.box_select(bounds, true);
        }
    }
}

/// Zooms by the wheel's turns over the canvas, about the pointer.
fn wheel(shell: &mut Shell, ui: &egui::Ui, rect: egui::Rect) {
    ui.ctx().input(|input| {
        // A wheel reports lines, a notch at a time, or points; a trackpad
        // reports fractions of either, which zoom by fractions of a step.
        let steps: f32 = input
            .events
            .iter()
            .filter_map(|event| match event {
                Event::MouseWheel { delta, unit, .. } => Some(match unit {
                    MouseWheelUnit::Line => delta.y / WHEEL_LINES_PER_STEP,
                    _ => delta.y / WHEEL_POINTS_PER_STEP,
                }),
                _ => None,
            })
            .sum();
        if let Some(pointer) = input
            .pointer
            .latest_pos()
            .filter(|_| steps != 0.0 && !input.pointer.any_down())
        {
            let anchor = [pointer.x - rect.left(), pointer.y - rect.top()];
            shell.wheel(steps, anchor);
        }
    });
}

/// Paints the drawing in view on the sheet, each element in its ink.
fn paint(shell: &Shell, ui: &egui::Ui, rect: egui::Rect) {
    let painter = ui.painter().with_clip_rect(rect);
    let view = shell.viewport();
    let scale = view.scale();
    let canvas = shell.canvas();
    let at = |point: elec_core::geometry::Point| {
        let [x, y] = view.to_canvas(point, canvas);
        egui::pos2(rect.left() + x, rect.top() + y)
    };
    let selection = shell.selection();
    for element in shell.visible() {
        let ink = colour(element.ink, selection.contains(element.item));
        for primitive in &element.primitives {
            match primitive {
                Primitive::Path {
                    points,
                    closed,
                    width,
                    fill,
                } => {
                    let points: Vec<Pos2> = points.iter().map(|p| at(*p)).collect();
                    if points.len() < 2 {
                        continue;
                    }
                    let stroke = stroke(*width, scale, ink);
                    let filled = *closed && points.len() > 2;
                    painter.add(Shape::Path(PathShape {
                        points,
                        closed: filled,
                        fill: if filled {
                            fill_colour(*fill)
                        } else {
                            Color32::TRANSPARENT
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
                    let centre = at(*centre);
                    let radius = (radius * f64::from(scale)) as f32;
                    let fill = fill_colour(*fill);
                    if fill != Color32::TRANSPARENT {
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
                            FontId::proportional(height),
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
                    let corner = xy(text.at) + text.corner(width, line);
                    let pos = view.to_canvas(
                        elec_core::geometry::Point {
                            x: elec_core::geometry::Millimetres(corner.0),
                            y: elec_core::geometry::Millimetres(corner.1),
                        },
                        canvas,
                    );
                    // egui turns text clockwise; the sheet's angles are counter-clockwise.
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

    // Paint the in-progress wire, if any, in a distinct colour.
    if shell.mode() == Mode::DrawingWire {
        let wire_colour = Color32::from_rgb(0, 200, 0);
        let stroke = stroke(0.5, scale, wire_colour);
        if let Some(points) = shell.wire() {
            for pair in points.windows(2) {
                let ca = view.to_canvas(pair[0], canvas);
                let cb = view.to_canvas(pair[1], canvas);
                painter.line_segment(
                    [
                        egui::pos2(rect.left() + ca[0], rect.top() + ca[1]),
                        egui::pos2(rect.left() + cb[0], rect.top() + cb[1]),
                    ],
                    stroke,
                );
            }
        }
        // Draw the preview line from the last point to the pointer.
        if let (Some(last), Some(pointer)) = (
            shell.wire().and_then(|p| p.last()),
            shell.wire_pointer_point(),
        ) {
            let ca = view.to_canvas(*last, canvas);
            let cb = view.to_canvas(pointer, canvas);
            painter.line_segment(
                [
                    egui::pos2(rect.left() + ca[0], rect.top() + ca[1]),
                    egui::pos2(rect.left() + cb[0], rect.top() + cb[1]),
                ],
                stroke,
            );
        }
    }
}

/// The line of a primitive `width` millimetres wide, in points.
fn stroke(width: f64, scale: f32, colour: Color32) -> Stroke {
    Stroke::new(((width * f64::from(scale)) as f32).max(LINE_FLOOR), colour)
}

/// The colour a fill paints inside, as KiCad's dark sheet has them; none
/// leaves the sheet showing.
fn fill_colour(fill: Option<Fill>) -> Color32 {
    match fill {
        None | Some(Fill::None) => Color32::TRANSPARENT,
        Some(Fill::Outline) => OUTLINE_FILL,
        Some(Fill::Background) => BACKGROUND_FILL,
    }
}

/// The colour of an element's ink, as KiCad's dark sheet has them; a
/// selected element is drawn in the selection's colour instead.
fn colour(ink: Ink, selected: bool) -> Color32 {
    if selected {
        return SELECT;
    }
    match ink {
        Ink::Wire | Ink::Junction => Color32::from_rgb(0, 200, 0),
        Ink::Bus => Color32::from_rgb(72, 128, 255),
        Ink::Symbol => Color32::from_rgb(200, 200, 0),
        Ink::Pin => Color32::from_rgb(200, 112, 72),
        Ink::Field => Color32::from_rgb(220, 220, 160),
        Ink::NoConnect => Color32::from_rgb(72, 128, 255),
        Ink::Label(kind) => match kind {
            elec_core::schematic::LabelKind::Local => Color32::from_rgb(0, 200, 200),
            elec_core::schematic::LabelKind::Global => Color32::from_rgb(236, 100, 100),
            elec_core::schematic::LabelKind::Hierarchical => Color32::from_rgb(200, 120, 255),
            elec_core::schematic::LabelKind::Power => Color32::from_rgb(255, 140, 0),
        },
        Ink::Sheet => Color32::from_rgb(160, 160, 160),
        Ink::Text => Color32::from_rgb(200, 200, 200),
    }
}

/// A document point, as the drawing's own vectors.
fn xy(point: elec_core::geometry::Point) -> crate::drawing::Xy {
    crate::drawing::Xy(point.x.0, point.y.0)
}

/// The palette over the canvas: the query and the matching entries.
fn palette(shell: &Shell, ctx: &egui::Context) {
    let mut open = true;
    egui::Window::new("Command palette")
        .id(egui::Id::new("palette"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
        .show(ctx, |ui| {
            let query = if shell.palette().query.is_empty() {
                "…".to_string()
            } else {
                shell.palette().query.clone()
            };
            ui.horizontal(|ui| {
                ui.label("›");
                ui.add(egui::Label::new(egui::RichText::new(query).strong()));
            });
            ui.separator();
            let matches = shell.palette_matches();
            if matches.is_empty() {
                ui.weak("no matching action");
            }
            for (position, (_, label, description)) in matches.iter().enumerate() {
                let text = format!("{label} — {description}");
                if shell.is_selected(position) {
                    ui.add(egui::Label::new(egui::RichText::new(text).strong()).selectable(false));
                } else {
                    ui.add(egui::Label::new(text).selectable(false));
                }
            }
        });
}

/// The symbol chooser over the canvas: the query, then the library symbols
/// matching it, the highlighted one strong; typing refines, Enter places.
fn symbol_chooser(shell: &Shell, ctx: &egui::Context) {
    let mut open = true;
    egui::Window::new("Symbol chooser")
        .id(egui::Id::new("symbol_chooser"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.strong("›");
                ui.monospace(shell.chooser_query());
            });
            ui.separator();
            let entries = shell.chooser();
            let index = shell.chooser_index();
            if entries.is_empty() {
                ui.weak("no matching symbol");
                return;
            }
            for (position, lib_id) in entries.iter().enumerate() {
                if position == index {
                    ui.add(
                        egui::Label::new(egui::RichText::new(lib_id).strong()).selectable(false),
                    );
                } else {
                    ui.add(egui::Label::new(lib_id).selectable(false));
                }
            }
            ui.separator();
            ui.weak("type filters · ⌫ deletes · Enter places · ↑↓ walk · Esc closes");
        });
}

/// The property editor over the canvas: the symbol's properties in a grid,
/// the one under the cursor strong; `v`/`V` type its value or name and
/// Enter commits.
fn property_editor(shell: &mut Shell, ctx: &egui::Context) {
    let Some(edit) = shell.property_edit().cloned() else {
        return;
    };
    let symbol = match shell.sheet().file.document.find(edit.symbol_uuid) {
        Some(elec_core::schematic::ItemRef::Item(elec_core::schematic::Item::Symbol(symbol))) => {
            symbol.clone()
        }
        _ => return,
    };
    let mut open = true;
    egui::Window::new("Properties")
        .id(egui::Id::new("property_editor"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 80.0])
        .show(ctx, |ui| {
            ui.strong(&symbol.lib_id);
            ui.separator();
            egui::Grid::new("property-grid")
                .num_columns(3)
                .show(ui, |ui| {
                    for (position, property) in symbol.properties.iter().enumerate() {
                        let on = position == edit.index;
                        let name = egui::Label::new(egui::RichText::new(&property.name).strong())
                            .selectable(false);
                        ui.add(name);
                        if on && edit.typing {
                            ui.strong(format!(
                                "{}{}",
                                property.value,
                                if edit.field == crate::shell::PropertyField::Value {
                                    " ✎"
                                } else {
                                    ""
                                }
                            ));
                            ui.label(&edit.text);
                        } else {
                            ui.monospace(&property.value);
                            ui.label("");
                        }
                        ui.end_row();
                    }
                });
            ui.separator();
            ui.weak(if edit.typing {
                "type edits · Enter commits · Esc cancels"
            } else {
                "↑↓ walk · v value · V name · Enter commits · Esc closes"
            });
        });
}

fn help(shell: &Shell, ctx: &egui::Context) {
    let mut open = true;
    egui::Window::new("Keys")
        .id(egui::Id::new("help"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            egui::Grid::new("help-grid").num_columns(2).show(ui, |ui| {
                for entry in shell.help() {
                    ui.monospace(entry.key);
                    ui.label(entry.description);
                    ui.end_row();
                }
            });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawing::{Anchor, Element, Text, Xy};
    use crate::key::Key;
    use crate::render::{Image, SIZE};
    use crate::shell::HOME_CANVAS;
    use crate::viewport::Canvas;
    use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
    use elec_core::project::Project;
    use elec_core::schematic::{Item, Label, LabelKind, Property, Schematic, SymbolInstance, Wire};
    use elec_kicad::sch::{
        Fill, Graphic, KICAD10_VERSION, LibPin, LibSymbol, PinType, SchematicFile,
    };

    /// A shell over a project whose root sheet holds `document`, its
    /// symbols drawn from `library`, read back from the file as the
    /// application reads it.
    fn over(document: &Schematic, library: &[LibSymbol]) -> Shell {
        let dir = std::env::temp_dir().join(format!("elec-app-view-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut file = SchematicFile {
            document: document.clone(),
            lib_symbols: library.to_vec(),
            power_references: Vec::new(),
        };
        file.document.version = KICAD10_VERSION;
        std::fs::write(
            dir.join("robot.kicad_sch"),
            elec_kicad::sch::write_schematic(&file),
        )
        .unwrap();
        std::fs::write(dir.join("robot.kicad_pro"), "{}").unwrap();
        let shell = Shell::new(Project::new(dir.join("robot.kicad_pro")));
        let _ = std::fs::remove_dir_all(&dir);
        shell
    }

    /// A shell over a sheet of the `elec-kicad` fixtures.
    fn fixture(name: &str) -> Shell {
        let text = std::fs::read_to_string(format!(
            "{}/../elec-kicad/fixtures/kicad-10/{name}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let file = elec_kicad::sch::read_schematic(&text).unwrap();
        over(&file.document, &file.lib_symbols)
    }

    /// Draws `shell`'s frame once, which tells it its canvas: the shell,
    /// fitted, and the frame.
    fn rendered(mut shell: Shell) -> (Shell, Image) {
        let image = crate::render::render(&mut shell);
        (shell, image)
    }

    fn point(x: f64, y: f64) -> Point {
        Point {
            x: Millimetres(x),
            y: Millimetres(y),
        }
    }

    /// A chip with named, numbered pins and a body with room for their names.
    fn chip() -> LibSymbol {
        let pin = |number: &str, name: &str, at: (f64, f64, f64)| LibPin {
            number: number.to_owned(),
            name: name.to_owned(),
            pin_type: PinType::Input,
            at: Placement {
                position: point(at.0, at.1),
                rotation: Degrees(at.2),
                mirror: None,
            },
            length: Millimetres(2.54),
            unit: 0,
            body_style: 0,
        };
        LibSymbol {
            lib_id: "Demo:Chip".to_owned(),
            power: None,
            graphics: vec![Graphic {
                shape: elec_kicad::sch::Shape::Rectangle {
                    start: point(-5.08, -5.08),
                    end: point(5.08, 5.08),
                },
                fill: Fill::Outline,
                unit: 0,
                body_style: 0,
            }],
            pins: vec![
                pin("1", "IN", (-7.62, 0.0, 0.0)),
                pin("2", "OUT", (7.62, 0.0, 180.0)),
            ],
            pin_numbers: true,
            pin_names: true,
            pin_name_offset: Millimetres(0.508),
        }
    }

    /// A sheet with the chip, its reference and value, a wire to each pin
    /// and a label at the far end of each.
    fn sheet() -> Schematic {
        let mut symbol = SymbolInstance::new(
            "Demo:Chip",
            Placement {
                position: point(60.96, 63.5),
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        symbol.properties = vec![
            Property {
                name: "Reference".to_owned(),
                value: "U1".to_owned(),
                hidden: false,
            },
            Property {
                name: "Value".to_owned(),
                value: "Demo".to_owned(),
                hidden: false,
            },
        ];
        let mut document = Schematic::new("elecagent");
        document.items = vec![
            Item::Symbol(symbol),
            Item::Wire(Wire::new(vec![point(45.72, 63.5), point(53.34, 63.5)])),
            Item::Wire(Wire::new(vec![point(68.58, 63.5), point(76.2, 63.5)])),
            Item::Wire(Wire::new(vec![point(45.72, 63.5), point(45.72, 76.2)])),
            Item::Label(Label::new(
                LabelKind::Global,
                "VIN",
                point(45.72, 63.5),
                Degrees(180.0),
            )),
            Item::Label(Label::new(
                LabelKind::Local,
                "MID",
                point(76.2, 63.5),
                Degrees(0.0),
            )),
        ];
        document
    }

    impl Image {
        /// How many pixels of the canvas rectangle from `from` to `to` are
        /// painted: something other than the bare sheet.
        fn painted(&self, from: Canvas, to: Canvas) -> usize {
            self.pixels(from, to)
                .into_iter()
                .filter(|pixel| *pixel != rgb(SHEET))
                .count()
        }

        /// The pixels of the canvas rectangle from `from` to `to`, as RGB.
        fn pixels(&self, from: Canvas, to: Canvas) -> Vec<[u8; 3]> {
            let rgba = self.rgba8();
            let (x0, y0) = (from[0].round() as i32, from[1].round() as i32);
            let (x1, y1) = (to[0].round() as i32, to[1].round() as i32);
            let mut pixels = Vec::new();
            for y in y0..y1 {
                for x in x0..x1 {
                    if (0..SIZE[0] as i32).contains(&x) && (0..SIZE[1] as i32).contains(&y) {
                        let offset = (y as usize * SIZE[0] as usize + x as usize) * 4;
                        pixels.push([rgba[offset], rgba[offset + 1], rgba[offset + 2]]);
                    }
                }
            }
            pixels
        }
    }

    /// The RGB triple of a `Color32`, as [`Image::pixels`] returns them.
    fn rgb(colour: Color32) -> [u8; 3] {
        let [r, g, b, _] = colour.to_array();
        [r, g, b]
    }

    /// How many pixels of the canvas rectangle from `from` to `to` are
    /// painted.
    fn inked(image: &Image, rect: [Canvas; 2]) -> usize {
        image.painted(rect[0], rect[1])
    }

    /// The canvas position of a sheet point on `shell`.
    fn canvas(shell: &Shell, x: f64, y: f64) -> Canvas {
        shell.viewport().to_canvas(point(x, y), shell.canvas())
    }

    /// The canvas rectangle around the sheet point (`x`, `y`), `reach`
    /// millimetres each way.
    fn around(shell: &Shell, x: f64, y: f64, reach: f64) -> [Canvas; 2] {
        let reach = (reach * f64::from(shell.viewport().scale())) as f32;
        let [x, y] = canvas(shell, x, y);
        [[x - reach, y - reach], [x + reach, y + reach]]
    }

    /// The canvas rectangle holding the sheet points from `a` to `b`, grown
    /// a little so that a line on its edge is inside.
    fn holding(shell: &Shell, a: Point, b: Point) -> [Canvas; 2] {
        let give = 1.0;
        let [x0, y0] = canvas(shell, a.x.0.min(b.x.0), a.y.0.min(b.y.0));
        let [x1, y1] = canvas(shell, a.x.0.max(b.x.0), a.y.0.max(b.y.0));
        [[x0 - give, y0 - give], [x1 + give, y1 + give]]
    }

    /// The canvas rectangle of the element's texts, as the drawing places
    /// them, grown by the reach egui's layout may add over the drawing's
    /// own estimate.
    fn text_window(shell: &Shell, element: &Element) -> [Canvas; 2] {
        const REACH: f32 = 4.0;
        let view = shell.viewport();
        let canvas = shell.canvas();
        let at = |x: f64, y: f64| {
            view.to_canvas(
                Point {
                    x: Millimetres(x),
                    y: Millimetres(y),
                },
                canvas,
            )
        };
        let mut corners = Vec::new();
        for primitive in &element.primitives {
            if let Primitive::Text(text) = primitive {
                for Xy(x, y) in text.corners() {
                    corners.push(at(x, y));
                }
            }
        }
        assert!(!corners.is_empty(), "a field carries no text");
        let x0 = corners.iter().map(|c| c[0]).fold(f32::INFINITY, f32::min);
        let x1 = corners
            .iter()
            .map(|c| c[0])
            .fold(f32::NEG_INFINITY, f32::max);
        let y0 = corners.iter().map(|c| c[1]).fold(f32::INFINITY, f32::min);
        let y1 = corners
            .iter()
            .map(|c| c[1])
            .fold(f32::NEG_INFINITY, f32::max);
        [[x0 - REACH, y0 - REACH], [x1 + REACH, y1 + REACH]]
    }

    /// The texts the shell draws, by what they say, with their corners.
    fn texts(shell: &Shell) -> Vec<(String, [Xy; 4])> {
        shell
            .visible()
            .flat_map(|element| element.primitives.iter())
            .filter_map(|primitive| match primitive {
                Primitive::Text(text) => Some((text.text.clone(), text.corners())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_canvas_draws_wires_junctions_symbols_and_fields_from_the_document() {
        let (shell, image) = rendered(fixture("divider.kicad_sch"));
        assert!(shell.drawing().elements().len() > 10);

        // The junction where three wires meet, a wire beside it, each
        // resistor's body and each field: painted where the drawing has it.
        assert!(
            inked(&image, around(&shell, 50.8, 73.66, 0.5)) >= 5,
            "the junction"
        );
        assert!(
            inked(&image, around(&shell, 60.0, 73.66, 0.2)) > 0,
            "a wire"
        );
        for element in shell.visible() {
            match element.ink {
                Ink::Symbol => {
                    let body = element.bounds.inflated(-0.2);
                    assert!(
                        inked(&image, holding(&shell, body.min, body.max)) > 20,
                        "the body {body:?}"
                    );
                }
                Ink::Field => {
                    // The drawing estimates the extent of a text from its
                    // characters; egui lays the glyphs out, and the real box
                    // may reach past that estimate. The window is the text's
                    // own corners grown by that reach, and it must carry ink.
                    let window = text_window(&shell, element);
                    assert!(inked(&image, window) > 0, "the field {window:?}");
                    // A field is text and nothing else: most of its box is
                    // bare. A fixture may place a junction or a wire over a
                    // field's box, so the bareness check only holds where no
                    // other element's bounds overlap the window.
                    let view = shell.viewport();
                    let canvas = shell.canvas();
                    let lo = view.to_document([window[0][0], window[0][1]], canvas);
                    let hi = view.to_document([window[1][0], window[1][1]], canvas);
                    let overlaps = shell.visible().any(|other| {
                        other.ink != Ink::Field
                            && other.bounds.min.x.0 <= hi.x.0
                            && other.bounds.max.x.0 >= lo.x.0
                            && other.bounds.min.y.0 <= hi.y.0
                            && other.bounds.max.y.0 >= lo.y.0
                    });
                    if !overlaps {
                        let area = image.pixels(window[0], window[1]).len();
                        assert!(inked(&image, window) * 5 < area, "{window:?}");
                    }
                }
                _ => {}
            }
        }

        // The bare sheet to the left of the drawing.
        let bounds = shell.drawing().bounds();
        let left = holding(
            &shell,
            point(bounds.min.x.0 - 10.0, bounds.min.y.0 - 10.0),
            point(bounds.min.x.0 - 2.0, bounds.max.y.0),
        );
        assert_eq!(inked(&image, left), 0);

        // The pixels on a wire are the wire's green.
        let window = around(&shell, 60.0, 73.66, 0.2);
        assert!(
            image
                .pixels(window[0], window[1])
                .into_iter()
                .any(|[r, g, b]| g > 100 && r < g / 2 && b < g / 2),
            "a wire is green"
        );
    }

    #[test]
    fn pin_names_and_numbers_and_labels_are_painted_where_the_drawing_has_them() {
        let (shell, image) = rendered(over(&sheet(), &[chip()]));
        let mut written: Vec<String> = texts(&shell).into_iter().map(|(text, _)| text).collect();
        written.sort();
        assert_eq!(written, ["1", "2", "Demo", "IN", "MID", "OUT", "U1", "VIN"]);
        for (text, corners) in texts(&shell) {
            let window = holding(&shell, corners[0].point(), corners[2].point());
            assert!(inked(&image, window) > 0, "{text}");
        }
        // The global label is outlined, the local one is not: more ink
        // around the same three letters.
        let label = |kind| {
            let element = shell
                .visible()
                .find(|e| e.ink == Ink::Label(kind))
                .unwrap_or_else(|| panic!("{kind:?}"));
            holding(&shell, element.bounds.min, element.bounds.max)
        };
        let outlined = label(LabelKind::Global);
        let bare = label(LabelKind::Local);
        let (outlined, bare) = (inked(&image, outlined), inked(&image, bare));
        assert!(outlined > bare * 3 / 2, "{outlined} against {bare}");
    }

    #[test]
    fn text_reads_from_its_anchor_the_way_the_drawing_turns_it() {
        let mut document = Schematic::new("elecagent");
        for (index, rotation) in [0.0, 90.0, 180.0, 270.0].into_iter().enumerate() {
            document.items.push(Item::Label(Label::new(
                LabelKind::Local,
                "NETNET",
                point(40.0 + 30.0 * index as f64, 60.0),
                Degrees(rotation),
            )));
        }
        let (shell, image) = rendered(over(&document, &[]));
        // A millimetre, in points. A label is a line of letters 1.27
        // millimetres tall and about five long, on its anchor's line.
        let pt = |mm: f64| (mm * f64::from(shell.viewport().scale())) as f32;
        let across = |x: f32, y: f32| [[x - pt(0.6), y - pt(0.6)], [x + pt(0.6), y + pt(0.6)]];

        // Reading rightwards from its anchor: ink to the right, none left.
        let [x, y] = canvas(&shell, 40.0, 60.0);
        assert!(
            inked(&image, [[x + 1.0, y - pt(0.6)], [x + pt(4.0), y + pt(0.6)]]) > 0,
            "right of the anchor"
        );
        assert_eq!(
            inked(&image, [[x - pt(2.0), y - pt(0.6)], [x - 1.0, y + pt(0.6)]]),
            0,
            "left of it"
        );

        // Turned a half turn it still reads rightwards, ending at its
        // anchor.
        let [x, y] = canvas(&shell, 100.0, 60.0);
        assert!(
            inked(&image, [[x - pt(4.0), y - pt(0.6)], [x - 1.0, y + pt(0.6)]]) > 0,
            "left of the anchor"
        );
        assert_eq!(
            inked(&image, [[x + 1.0, y - pt(0.6)], [x + pt(2.0), y + pt(0.6)]]),
            0,
            "right of it"
        );

        // Turned a quarter turn it reads upwards from its anchor.
        let [x, y] = canvas(&shell, 70.0, 60.0);
        let [low, high] = across(x, y);
        assert!(
            inked(&image, [[low[0], y - pt(4.0)], [high[0], y - 1.0]]) > 0,
            "above the anchor"
        );
        assert_eq!(
            inked(&image, [[low[0], y + 1.0], [high[0], y + pt(2.0)]]),
            0,
            "below it"
        );

        // Turned three quarters it reads upwards still, rising to its
        // anchor.
        let [x, y] = canvas(&shell, 130.0, 60.0);
        let [low, high] = across(x, y);
        assert!(
            inked(&image, [[low[0], y + 1.0], [high[0], y + pt(4.0)]]) > 0,
            "below the anchor"
        );
        assert_eq!(
            inked(&image, [[low[0], y - pt(2.0)], [high[0], y - 1.0]]),
            0,
            "above it"
        );
    }

    #[test]
    fn zooming_and_scrolling_change_what_is_painted() {
        let (fitted, image) = rendered(over(&sheet(), &[chip()]));
        let frame = image.pixels([0.0, 0.0], [1200.0, 760.0]);

        // Two zoom steps in from the fitted view: the chip is larger.
        let mut zoomed = over(&sheet(), &[chip()]);
        zoomed.canvas_seen(HOME_CANVAS);
        zoomed.key(Key::Char('+'));
        zoomed.key(Key::Char('+'));
        let (zoomed, image) = rendered(zoomed);
        assert!(zoomed.viewport().scale() > fitted.viewport().scale() * 1.5);
        assert_ne!(frame, image.pixels([0.0, 0.0], [1200.0, 760.0]));

        // Scrolled far from the sheet: the canvas is bare.
        let mut gone = over(&sheet(), &[chip()]);
        gone.canvas_seen(HOME_CANVAS);
        for _ in 0..60 {
            gone.key(Key::Char('l'));
        }
        let (gone, image) = rendered(gone);
        assert_eq!(gone.visible().count(), 0);
        assert_eq!(inked(&image, [[0.0, 0.0], [1200.0, 760.0]]), 0);
    }

    #[test]
    fn a_corner_follows_the_anchor_and_the_reading() {
        let text = |anchor: Anchor, angle: f64| Text {
            text: "abcd".to_owned(),
            at: point(10.0, 20.0),
            angle,
            anchor,
            size: 1.0,
        };
        let is = |a: Xy, b: Xy| (a - b).length() < 1e-9;
        // A box 10 wide and 4 high.
        assert!(is(
            text(Anchor::START, 0.0).corner(10.0, 4.0),
            Xy(0.0, -2.0)
        ));
        assert!(is(
            text(Anchor::END, 0.0).corner(10.0, 4.0),
            Xy(-10.0, -2.0)
        ));
        assert!(is(
            text(Anchor::ABOVE, 0.0).corner(10.0, 4.0),
            Xy(-5.0, -4.0)
        ));
        assert!(is(
            text(Anchor::BELOW, 0.0).corner(10.0, 4.0),
            Xy(-5.0, 0.0)
        ));
        // Reading upwards: the box is as wide as it is long, over to the left
        // of the anchor, and rises from it, or rises to it.
        assert!(is(
            text(Anchor::START, 90.0).corner(10.0, 4.0),
            Xy(-2.0, 0.0)
        ));
        assert!(is(
            text(Anchor::END, 90.0).corner(10.0, 4.0),
            Xy(-2.0, 10.0)
        ));
    }

    #[test]
    fn every_ink_shows_against_the_sheet() {
        let inks = [
            Ink::Wire,
            Ink::Bus,
            Ink::Symbol,
            Ink::Pin,
            Ink::Field,
            Ink::Junction,
            Ink::NoConnect,
            Ink::Label(LabelKind::Local),
            Ink::Label(LabelKind::Global),
            Ink::Label(LabelKind::Hierarchical),
            Ink::Label(LabelKind::Power),
            Ink::Sheet,
            Ink::Text,
        ];
        for ink in inks {
            let [r, g, b, _] = colour(ink, false).to_array().map(i32::from);
            assert!(r + g + b > 150, "{ink:?} is too dark to see");
            assert_ne!(colour(ink, false), SHEET, "{ink:?}");
        }
        // The kinds of label are told apart by colour.
        let kinds = [
            LabelKind::Local,
            LabelKind::Global,
            LabelKind::Hierarchical,
            LabelKind::Power,
        ];
        for (i, kind) in kinds.iter().enumerate() {
            for other in &kinds[i + 1..] {
                assert_ne!(
                    colour(Ink::Label(*kind), false),
                    colour(Ink::Label(*other), false)
                );
            }
        }
        // A selected element is drawn in the selection's colour, not its
        // ink's: the ink decides nothing while selected.
        assert_eq!(colour(Ink::Wire, true), SELECT);
        assert_eq!(colour(Ink::Label(LabelKind::Power), true), SELECT);
    }
}
