//! Changing the schematic: where its parts are, how its nets are drawn, and
//! what is connected.

use std::collections::BTreeSet;

use cw_core::geometry::Point;
use cw_core::schematic::{Item, Schematic, SymbolInstance};
use cw_doc::{Put, Subsheet, Way};
use eframe::egui::{self, Key, Modifiers, Rect, Response, Stroke, StrokeKind, Ui};

use super::{bar, keys, take_keyboard, undo_buttons, undo_key};
use crate::canvas;
use crate::drawing::{Drawing, Primitive};
use crate::nav::Nav;
use crate::theme;
use crate::workbench::{PartSheet, Workbench};

/// How far a click may miss a pin or a wire, in points.
const NEAR: f32 = 9.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tool {
    #[default]
    Select,
    Wire,
    Tag,
    Cut,
}

const TOOLS: [(Tool, &str, Key, &str); 4] = [
    (Tool::Select, "Select", Key::S, "Pick a part and drag it, or pick a net to choose how it is drawn"),
    (Tool::Wire, "Wire", Key::W, "Connect two pins, or a pin and a net: click one and then the other. Two that are connected already get a wire in place of their names"),
    (Tool::Tag, "Tag", Key::T, "Give the net of a pin the name in the field, drawn as a tag. With no name there, draw the net with tags"),
    (Tool::Cut, "Disconnect", Key::D, "Take a pin off its net: click the pin. All else on the net stays connected"),
];

/// What a wire can begin and end on.
#[derive(Debug, Clone, PartialEq)]
enum End {
    /// The reference of its part and its number.
    Pin(String, String),
    /// By its name in the netlist.
    Net(String),
}

#[derive(Debug, Clone, PartialEq)]
enum Picked {
    /// By its reference.
    Part(String),
    /// By its name in the netlist.
    Net(String),
}

/// What an area remembers of changing the schematic.
#[derive(Debug, Default)]
pub struct SheetEdit {
    pub on: bool,
    tool: Tool,
    picked: Option<Picked>,
    /// The part that is dragged, and how far its place is from the pointer.
    drag: Option<(String, [f64; 2])>,
    /// Where the wire begins that is being drawn.
    from: Option<(End, Point)>,
    name: String,
}

/// The sheet that is shown: of all the circuit or of a part of it.
#[derive(Clone, Copy)]
pub struct Shown<'a> {
    pub part: Option<&'a Subsheet>,
    pub sheet: Option<&'a PartSheet>,
}

impl Shown<'_> {
    fn net_of(&self, workbench: &Workbench, item: &uuid::Uuid) -> Option<String> {
        match self.sheet {
            Some(sheet) => sheet.net_of(item),
            None => workbench.net_of(item),
        }
    }

    fn drawn<'b>(&'b self, workbench: &'b Workbench) -> Option<(&'b Schematic, &'b Drawing)> {
        match self.sheet {
            Some(sheet) => Some((&sheet.schematic, &sheet.drawing)),
            None => workbench.schematic.as_ref().zip(workbench.drawing.as_deref()),
        }
    }
}

fn symbols(schematic: &Schematic) -> impl Iterator<Item = &SymbolInstance> {
    schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    })
}

fn symbol<'a>(schematic: &'a Schematic, part: &str) -> Option<&'a SymbolInstance> {
    symbols(schematic).find(|symbol| cw_thermal::reference_of(symbol) == part)
}

fn cell(mm: f64) -> i32 {
    (mm / cw_doc::GRID).round() as i32
}

/// Whether the code can have a net called this.
fn is_name(name: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    name.chars().all(word) && name.chars().next().is_some_and(|c| !c.is_ascii_digit())
}

/// Makes a change to the sheet, and takes it back if parts are then on top
/// of each other.
fn change(workbench: &mut Workbench, part: Option<&Subsheet>, by: impl FnOnce(&mut cw_build::edit::Editor)) -> bool {
    if !workbench.edit_code(by) {
        return false;
    }
    let sound = match part {
        Some(part) => workbench.sheet(part).is_none_or(|sheet| sheet.put),
        None => !workbench.diagnostics.iter().any(|problem| problem.message == cw_doc::layout::ON_TOP),
    };
    if !sound {
        workbench.refuse_edit("Not done: the part would be on top of another and join its nets");
    }
    sound
}

impl SheetEdit {
    fn take(&mut self, tool: Tool) {
        (self.tool, self.drag, self.from) = (tool, None, None);
        if tool != Tool::Select {
            self.picked = None;
        }
    }

    /// Draws the controls. Returns the room below them.
    pub fn controls(&mut self, ui: &mut Ui, rect: Rect, shown: Shown, workbench: &mut Workbench) -> Rect {
        bar(ui, rect, |ui| {
            for (tool, name, key, about) in TOOLS {
                let hint = format!("{about} ({})", key.name());
                if ui.selectable_label(self.tool == tool, name).on_hover_text(hint).clicked() {
                    self.take(tool);
                }
            }
            ui.separator();
            undo_buttons(ui, workbench);
            self.arrange_button(ui, shown.part, workbench);
            ui.separator();
            match (self.tool, self.picked.clone()) {
                (Tool::Tag, _) => {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(&mut self.name).desired_width(100.0));
                }
                (Tool::Wire, _) => {
                    ui.weak(if self.from.is_some() { "Click where it ends" } else { "Click where it begins" });
                }
                (Tool::Cut, _) => _ = ui.weak("Click the pin to take off its net"),
                (Tool::Select, None) => {
                    ui.weak("Pick something to change it");
                }
                (Tool::Select, Some(Picked::Part(part))) => {
                    ui.strong(&part);
                    if ui.button("Rotate").on_hover_text("A quarter turn (R)").clicked() {
                        self.turn(workbench, shown, false);
                    }
                    if ui.button("Mirror").on_hover_text("Left and right change places (M)").clicked() {
                        self.turn(workbench, shown, true);
                    }
                    if ui
                        .button("Usual place")
                        .on_hover_text("Leave its place to the program again (Del)")
                        .clicked()
                    {
                        self.release(workbench, shown);
                    }
                }
                (Tool::Select, Some(Picked::Net(net))) => {
                    let Some(name) = workbench.net_in_code(&net) else { return };
                    ui.strong(&name);
                    let ways = [
                        ("As usual", "Wires for what is near, and tags for what is far", Way::Usual),
                        ("Tags", "Draw no wires, but its name at each pin (Del)", Way::Tags),
                        ("Wires", "Draw wires between all of its pins", Way::Wires),
                    ];
                    for (label, about, way) in ways {
                        if ui.button(label).on_hover_text(about).clicked() {
                            draw_net(workbench, shown.part, &name, way);
                        }
                    }
                }
            }
        })
    }

    /// Gives all parts of the sheet back to the program.
    fn arrange_button(&mut self, ui: &mut Ui, part: Option<&Subsheet>, workbench: &mut Workbench) {
        let on = workbench.on_sheet(part);
        let Some(document) = &workbench.document else { return };
        let puts: Vec<String> =
            cw_build::edit::Editor::new(document, &[]).puts(&on).into_iter().map(str::to_owned).collect();
        let button = ui.add_enabled(!puts.is_empty(), egui::Button::new("Rearrange"));
        if button.on_hover_text("Leave the places of all parts on this sheet to the program again").clicked() {
            workbench.edit_code(|code| puts.iter().for_each(|part| code.put(&on, part, None)));
        }
    }

    // ----- what is done to the thing picked ---------------------------------

    fn turn(&mut self, workbench: &mut Workbench, shown: Shown, mirror: bool) {
        let Some(Picked::Part(part)) = &self.picked else { return };
        let Some(symbol) = shown.drawn(workbench).and_then(|(schematic, _)| symbol(schematic, part)) else {
            return;
        };
        let mut put = Put::of(&symbol.at);
        match mirror {
            true => put.mirrored = !put.mirrored,
            // The mirror comes after the turn, and changes its sense.
            false => put.turns = (put.turns + if put.mirrored { 3 } else { 1 }).rem_euclid(4),
        }
        write(workbench, shown.part, part, Some(put));
    }

    fn release(&mut self, workbench: &mut Workbench, shown: Shown) {
        match &self.picked {
            Some(Picked::Part(part)) => _ = write(workbench, shown.part, part, None),
            Some(Picked::Net(net)) => {
                if let Some(name) = workbench.net_in_code(net) {
                    draw_net(workbench, shown.part, &name, Way::Tags);
                }
            }
            None => {}
        }
    }

    // ----- the mouse --------------------------------------------------------

    /// What a wire would begin or end on at a place.
    fn end_at(&self, workbench: &Workbench, shown: Shown, at: Point, margin: f64) -> Option<(End, Point)> {
        let (schematic, drawing) = shown.drawn(workbench)?;
        let mut near: Option<(f64, End, Point)> = None;
        for symbol in symbols(schematic) {
            let part = cw_thermal::reference_of(symbol);
            if !workbench.paths.contains_key(&part) {
                continue;
            }
            let Some(kind) = workbench.library().iter().find(|kind| kind.lib_id == symbol.lib_id) else {
                continue;
            };
            for pin in &kind.pins {
                let Some(on) = cw_netlist::pin_at(symbol, workbench.library(), &pin.number) else { continue };
                let gap = (on.x.0 - at.x.0).hypot(on.y.0 - at.y.0);
                if gap <= margin.max(1.0) && near.as_ref().is_none_or(|near| gap < near.0) {
                    near = Some((gap, End::Pin(part.clone(), pin.number.clone()), on));
                }
            }
        }
        if let Some((_, end, on)) = near {
            return Some((end, on));
        }
        let hit = drawing.hit(at, margin)?;
        Some((End::Net(shown.net_of(workbench, &hit.item)?), at))
    }

    fn part_at(&self, workbench: &Workbench, shown: Shown, at: Point, margin: f64) -> Option<String> {
        let (schematic, drawing) = shown.drawn(workbench)?;
        let known = symbols(schematic).filter(|symbol| workbench.paths.contains_key(&cw_thermal::reference_of(symbol)));
        // Its name and value, and all of its body.
        let hit = drawing.hit(at, margin / 2.0).map(|hit| hit.item);
        let size = |symbol: &&SymbolInstance| {
            let (width, height) = canvas::extent(symbol, drawing).size();
            width * height
        };
        let mut under: Vec<&SymbolInstance> = known
            .filter(|symbol| hit == Some(symbol.uuid) || canvas::extent(symbol, drawing).contains(at))
            .collect();
        under.sort_by(|a, b| size(a).total_cmp(&size(b)));
        under.first().map(|symbol| cw_thermal::reference_of(symbol))
    }

    fn pick(&self, workbench: &Workbench, shown: Shown, at: Point, margin: f64) -> Option<Picked> {
        if let Some(part) = self.part_at(workbench, shown, at, margin) {
            return Some(Picked::Part(part));
        }
        let (_, drawing) = shown.drawn(workbench)?;
        let hit = drawing.hit(at, margin)?;
        shown.net_of(workbench, &hit.item).map(Picked::Net)
    }

    /// Does what the mouse and the keys say over the sheet, which is drawn
    /// already, and draws what is being done.
    pub fn act(&mut self, ui: &Ui, rect: Rect, response: &Response, nav: &Nav, shown: Shown, workbench: &mut Workbench) {
        take_keyboard(ui, response);
        let margin = f64::from(NEAR / nav.scale().max(1e-6));
        let pointer =
            response.hover_pos().or(response.interact_pointer_pos()).map(|pos| nav.to_document(rect, pos));
        for (key, modifiers) in keys(ui, rect) {
            self.key(workbench, shown, key, modifiers);
        }
        let primary = egui::PointerButton::Primary;
        if self.tool == Tool::Select
            && response.drag_started_by(primary)
            && let Some(from) = ui.input(|input| input.pointer.press_origin())
        {
            let from = nav.to_document(rect, from);
            let part = self.part_at(workbench, shown, from, margin);
            let on = part.as_ref().and_then(|part| symbol(shown.drawn(workbench)?.0, part));
            if let (Some(part), Some(on)) = (part, on) {
                let by = [on.at.position.x.0 - from.x.0, on.at.position.y.0 - from.y.0];
                self.picked = Some(Picked::Part(part.clone()));
                self.drag = Some((part, by));
            }
        }
        if response.drag_stopped_by(primary)
            && let Some((part, by)) = self.drag.take()
            && let Some(to) = pointer
            && let Some(on) = shown.drawn(workbench).and_then(|(schematic, _)| symbol(schematic, &part))
        {
            let old = Put::of(&on.at);
            let put = Put { at: (cell(to.x.0 + by[0]), cell(to.y.0 + by[1])), ..old };
            if put != old {
                write(workbench, shown.part, &part, Some(put));
            }
        }
        if response.clicked()
            && let Some(at) = pointer
        {
            match self.tool {
                Tool::Select => {
                    self.picked = self.pick(workbench, shown, at, margin);
                    match self.picked.clone() {
                        Some(Picked::Part(part)) => workbench.select(Some(part)),
                        Some(Picked::Net(net)) => workbench.select_net(net),
                        None => workbench.select(None),
                    }
                }
                Tool::Wire => match (self.from.take(), self.end_at(workbench, shown, at, margin)) {
                    (None, None) => {
                        workbench.message = Some("A wire begins on a pin or on another wire".into());
                    }
                    (None, begin) => self.from = begin,
                    // Clicked beside everything: it still goes on.
                    (from, None) => self.from = from,
                    (Some((from, _)), Some((to, _))) => {
                        if from != to {
                            connect(workbench, shown.part, &from, &to);
                        }
                    }
                },
                Tool::Tag => match self.end_at(workbench, shown, at, margin) {
                    Some((end, _)) => tag(workbench, shown.part, &end, self.name.trim()),
                    None => workbench.message = Some("A tag goes on a pin or on a wire".into()),
                },
                Tool::Cut => match self.end_at(workbench, shown, at, margin) {
                    Some((End::Pin(part, number), _)) => _ = workbench.disconnect(&part, &number),
                    _ => workbench.message = Some("Click the pin that is to come off its net".into()),
                },
            }
        }
        if response.secondary_clicked() {
            (self.drag, self.from) = (None, None);
        }
        let Some(pointer) = pointer else { return };
        if response.hovered() {
            let over = self.tool == Tool::Select && self.part_at(workbench, shown, pointer, margin).is_some();
            ui.ctx().set_cursor_icon(match self.tool {
                Tool::Select if self.drag.is_some() => egui::CursorIcon::Grabbing,
                Tool::Select if over => egui::CursorIcon::Grab,
                Tool::Select => egui::CursorIcon::Default,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        self.paint(ui, rect, nav, workbench, shown, pointer, margin);
    }

    fn key(&mut self, workbench: &mut Workbench, shown: Shown, key: Key, modifiers: Modifiers) {
        if undo_key(workbench, key, modifiers) {
            (self.drag, self.from) = (None, None);
            return;
        }
        if modifiers.any() && !modifiers.shift_only() {
            return;
        }
        match key {
            Key::Escape if self.drag.is_some() || self.from.is_some() => (self.drag, self.from) = (None, None),
            Key::Escape if self.tool != Tool::Select => self.take(Tool::Select),
            Key::Escape => self.picked = None,
            Key::R => self.turn(workbench, shown, false),
            Key::M | Key::X => self.turn(workbench, shown, true),
            Key::Delete | Key::Backspace => self.release(workbench, shown),
            _ => {
                if let Some(tool) = TOOLS.iter().find(|tool| tool.2 == key) {
                    self.take(tool.0);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(&self, ui: &Ui, rect: Rect, nav: &Nav, workbench: &Workbench, shown: Shown, pointer: Point, margin: f64) {
        let painter = ui.painter().with_clip_rect(rect);
        let at = |point: Point| nav.to_screen(rect, [point.x.0, point.y.0]);
        let mark = Stroke::new(1.5_f32, theme::PICKED);
        if let Some((part, by)) = &self.drag
            && let Some((schematic, drawing)) = shown.drawn(workbench)
            && let Some(symbol) = symbol(schematic, part)
        {
            // Its outline, where it will be.
            let to = [cell(pointer.x.0 + by[0]), cell(pointer.y.0 + by[1])].map(|c| f64::from(c) * cw_doc::GRID);
            let shift = nav.to_screen(rect, to) - at(symbol.at.position);
            for element in drawing.elements().iter().filter(|element| element.item == symbol.uuid) {
                for primitive in &element.primitives {
                    match primitive {
                        Primitive::Path { points, .. } => {
                            let points = points.iter().map(|point| at(*point) + shift).collect();
                            painter.add(egui::Shape::line(points, mark));
                        }
                        Primitive::Circle { centre, radius, .. } => {
                            painter.circle_stroke(at(*centre) + shift, *radius as f32 * nav.scale(), mark);
                        }
                        Primitive::Text(_) => {}
                    }
                }
            }
            return;
        }
        if self.tool == Tool::Select {
            return;
        }
        let over = self.end_at(workbench, shown, pointer, margin);
        let over = over.filter(|over| self.tool != Tool::Cut || matches!(over.0, End::Pin(..)));
        if let Some((_, on)) = &over {
            painter.circle_stroke(at(*on), 6.0, mark);
        }
        if let Some((_, from)) = &self.from {
            let to = over.map_or(pointer, |over| over.1);
            let corner = Point { x: to.x, y: from.y };
            painter.add(egui::Shape::line(vec![at(*from), at(corner), at(to)], mark));
        }
        if self.tool == Tool::Tag && !self.name.is_empty() {
            let font = egui::FontId::proportional(13.0);
            let galley = painter.layout_no_wrap(self.name.clone(), font, theme::PICKED);
            let corner = at(pointer) + egui::vec2(12.0, 6.0);
            let plate = Rect::from_min_size(corner, galley.size()).expand(3.0);
            painter.rect(plate, 2.0, theme::CANVAS, mark, StrokeKind::Middle);
            painter.galley(corner, galley, theme::PICKED);
        }
    }
}

/// Writes down where a part is on the sheet.
fn write(workbench: &mut Workbench, sheet: Option<&Subsheet>, part: &str, put: Option<Put>) -> bool {
    let Some(path) = workbench.paths.get(part).cloned() else { return false };
    let on = workbench.on_sheet(sheet);
    change(workbench, sheet, |code| code.put(&on, &path, put.as_ref()))
}

fn draw_net(workbench: &mut Workbench, sheet: Option<&Subsheet>, net: &str, way: Way) {
    let on = workbench.on_sheet(sheet);
    change(workbench, sheet, |code| code.draw(&on, net, way));
}

/// What the code calls an end, and the net it is on: by its name in the
/// code, if it has one of its own.
fn called(workbench: &Workbench, end: &End) -> Option<(String, Option<String>, Option<String>)> {
    let (term, net) = match end {
        End::Pin(part, number) => {
            let path = workbench.paths.get(part)?;
            (format!("{path}.{number}"), workbench.net_of_pin(part, number))
        }
        End::Net(net) => (workbench.net_in_code(net)?, Some(net.clone())),
    };
    let name = net.as_ref().and_then(|net| workbench.net_in_code(net)).filter(|name| !name.contains('.'));
    Some((term, net, name))
}

/// Draws a wire between two ends: a new connection, unless there is one.
fn connect(workbench: &mut Workbench, sheet: Option<&Subsheet>, from: &End, to: &End) {
    let ends = called(workbench, from).zip(called(workbench, to));
    let Some(((a, net_a, name_a), (b, net_b, name_b))) = ends else { return };
    if net_a.is_some() && net_a == net_b {
        let net = net_a.and_then(|net| workbench.net_in_code(&net)).unwrap_or(a);
        draw_net(workbench, sheet, &net, Way::Wires);
        return;
    }
    if let (Some(one), Some(other)) = (&name_a, &name_b) {
        workbench.message = Some(format!("Not done: this would join the nets {one} and {other}. Do that in the code"));
        return;
    }
    let file = workbench.file_of_sheet(sheet);
    workbench.edit_code(|code| code.connect(file, format!("{a} -- {b}")));
}

/// Gives the net at `end` a name, or draws it with tags when it has that.
fn tag(workbench: &mut Workbench, sheet: Option<&Subsheet>, end: &End, wanted: &str) {
    let Some((term, net, name)) = called(workbench, end) else { return };
    if wanted.is_empty() || name.as_deref() == Some(wanted) {
        let net = net.and_then(|net| workbench.net_in_code(&net)).unwrap_or(term);
        draw_net(workbench, sheet, &net, Way::Tags);
        return;
    }
    if !is_name(wanted) {
        workbench.message = Some("The name of a net has letters, digits and _, and no digit first".into());
        return;
    }
    if let Some(name) = name {
        workbench.message = Some(format!("This net is called {name}: rename it in the code"));
        return;
    }
    let parts: BTreeSet<&String> = workbench.paths.values().collect();
    if parts.contains(&wanted.to_string()) {
        workbench.message = Some(format!("{wanted} is a part"));
        return;
    }
    let (on, file) = (workbench.on_sheet(sheet), workbench.file_of_sheet(sheet));
    change(workbench, sheet, |code| {
        code.connect(file, format!("{wanted} -- {term}"));
        code.draw(&on, wanted, Way::Tags);
    });
}
