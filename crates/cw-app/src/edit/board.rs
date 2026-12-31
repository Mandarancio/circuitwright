//! Changing the board in the PCB view.

use cw_build::{edit, reuse};
use cw_lang::Span;
use cw_pcb::copper::{self, HandPair, Run};
use cw_pcb::{Board, Footprint, Layer, Pad, Pair, Text};
use eframe::egui::{self, Key, Modifiers, Pos2, Rect, Response, Stroke, StrokeKind, Ui};

use super::{bar, keys, take_keyboard, undo_buttons, undo_key};
use crate::nav::Nav;
use crate::workbench::Workbench;
use crate::{pcb, theme};

type Point = [f64; 2];

/// How far a click may miss something, in points.
const NEAR: f32 = 6.0;
/// The grids to choose from, in millimetres.
const GRIDS: [f64; 6] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.54];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tool {
    #[default]
    Select,
    Track,
    Pair,
    Via,
    Plane,
    Keepout,
    Text,
}

const TOOLS: [(Tool, &str, Key, &str); 7] = [
    (Tool::Select, "Select", Key::S, "Pick something and drag it: parts, texts, names, corners of tracks and planes"),
    (Tool::Track, "Track", Key::X, "Lay a track: begin on a pad or a track, click its corners, and end on a pad. V goes through the board"),
    (Tool::Pair, "Pair", Key::D, "Lay two tracks side by side: click a pad of a pair, or a pad of each net, then the corners, and end on a pad"),
    (Tool::Via, "Via", Key::V, "Put a via on a track, a pad or a plane"),
    (Tool::Plane, "Plane", Key::P, "Fill a region with a net: drag a rectangle, or click its corners"),
    (Tool::Keepout, "Keep-out", Key::K, "Keep a region free of copper: drag a rectangle, or click its corners"),
    (Tool::Text, "Text", Key::T, "Write on the silkscreen"),
];

/// Where something is in the code. Its end moves with what is changed in it.
type Place = (u32, usize);

fn place_of(span: Span) -> Place {
    (span.file, span.start)
}

/// What is picked.
#[derive(Debug, Clone, PartialEq)]
enum Picked {
    /// By their references.
    Part(String),
    Label(String),
    /// A circuit in use, by its path, that is placed as a whole.
    Block(String),
    /// By its number on the board.
    Text(usize),
    /// Laid by hand.
    Track(Place),
    Via(Place),
    Plane(Place),
    /// Laid by the router.
    Auto(Run),
}

/// What the mouse moves.
#[derive(Debug, Clone, PartialEq)]
enum Drag {
    /// How far the place is from where it was taken.
    Part(String, Point),
    Block(String, Point),
    Label(String, Point),
    Text(usize, Point),
    Via(Place),
    /// A corner of a track, or a new one after it.
    Corner { track: Picked, corners: Vec<(Point, Layer)>, at: usize, new: bool },
    PlaneCorner { plane: Place, corners: Vec<Point>, at: usize },
    /// The first corner of a new plane.
    Region(Point),
}

/// What is being laid.
#[derive(Debug, Clone, PartialEq)]
enum Draft {
    Track { net: usize, starts: Option<Layer>, corners: Vec<(Point, Layer, Option<String>)> },
    /// The pad of the first net, until there is one of the second.
    HalfPair { net: usize, at: Point, pin: String },
    Pair { pair: Pair, layer: Layer, from: [Point; 2], pins: [String; 2], centre: Vec<Point> },
    Plane(Vec<Point>),
}

/// What an area remembers of changing the board.
#[derive(Debug)]
pub struct BoardEdit {
    pub on: bool,
    tool: Tool,
    picked: Option<Picked>,
    drag: Option<Drag>,
    draft: Option<Draft>,
    grid: f64,
    /// Whether a part of a circuit that is placed as a whole moves all of it.
    whole: bool,
    /// Of new tracks; that of the net's route when it is zero.
    width: f64,
    /// Whether the two tracks of a pair get the same length.
    even: bool,
    text: String,
    size: f64,
    /// The net of new planes, as the code calls it.
    net: Option<String>,
}

impl Default for BoardEdit {
    fn default() -> Self {
        Self {
            on: false,
            tool: Tool::default(),
            picked: None,
            drag: None,
            draft: None,
            grid: 0.5,
            whole: true,
            width: 0.0,
            even: true,
            text: "Text".into(),
            size: cw_pcb::board::LETTERS,
            net: None,
        }
    }
}

fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn plus(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn far(a: Point, b: Point) -> f64 {
    let by = minus(a, b);
    by[0].hypot(by[1])
}

/// How far a place is from a line, and where on it is the nearest.
fn off_line(at: Point, a: Point, b: Point) -> (f64, Point) {
    let way = minus(b, a);
    let length = way[0] * way[0] + way[1] * way[1];
    let share = match length > 0.0 {
        true => ((minus(at, a)[0] * way[0] + minus(at, a)[1] * way[1]) / length).clamp(0.0, 1.0),
        false => 0.0,
    };
    let on = [a[0] + way[0] * share, a[1] + way[1] * share];
    (far(at, on), on)
}

/// The pad at a place, with copper on `layer` if there is one.
fn pad_at(board: &Board, at: Point, layer: Layer, margin: f64) -> Option<(&Footprint, &Pad)> {
    let over = board.pads().filter(|(part, pad)| {
        let by = minus(at, part.pad_centre(pad));
        let extent = pad.extent();
        (0..2).all(|axis| by[axis].abs() <= extent[axis] / 2.0 + margin)
    });
    let other = |pad: &Pad| !pad.layers.contains(&layer) && pad.drill.is_none();
    over.min_by(|a, b| {
        let key = |(part, pad): &(&Footprint, &Pad)| far(at, part.pad_centre(pad));
        other(a.1).cmp(&other(b.1)).then(key(a).total_cmp(&key(b)))
    })
}

/// The segment at a place, the one on `layer` first.
fn segment_at(board: &Board, at: Point, layer: Layer, margin: f64) -> Option<usize> {
    let gap = |index: usize| {
        let track = &board.segments[index];
        off_line(at, track.start, track.end).0 - track.width / 2.0
    };
    let near = (0..board.segments.len()).filter(|index| gap(*index) <= margin);
    near.min_by(|a, b| {
        let other = |index: usize| board.segments[index].layer != layer;
        other(*a).cmp(&other(*b)).then(gap(*a).total_cmp(&gap(*b)))
    })
}

/// The corners of a track laid by hand.
fn hand_corners(workbench: &Workbench, board: &Board, track: Place) -> Vec<(Point, Layer)> {
    let spans = workbench.hand.segments.iter().enumerate();
    let own: Vec<_> = spans
        .filter(|(_, span)| place_of(**span) == track)
        .filter_map(|(index, _)| board.segments.get(index))
        .collect();
    let mut corners: Vec<(Point, Layer)> = own.iter().map(|one| (one.start, one.layer)).collect();
    corners.extend(own.last().map(|one| (one.end, one.layer)));
    corners
}

/// The corners of a plane that has a region of its own, or of an area
/// without copper.
fn plane_corners(workbench: &Workbench, plane: Place) -> Option<Vec<Point>> {
    let zone = plane_span(workbench, plane)?;
    let document = workbench.document.as_ref()?;
    let editor = edit::Editor::new(document, &[]);
    if let Some(area) = editor.keepout_at(zone) {
        return Some(edit::region(&area.within));
    }
    editor.plane_at(zone)?.within.as_ref().map(|within| edit::region(within))
}

fn plane_span(workbench: &Workbench, plane: Place) -> Option<Span> {
    let mut all = workbench.hand.zones.iter().chain(&workbench.hand.keepouts);
    all.find(|span| place_of(**span) == plane).copied()
}

fn is_keepout(workbench: &Workbench, at: Place) -> bool {
    workbench.hand.keepouts.iter().any(|span| place_of(*span) == at)
}

fn track_span(workbench: &Workbench, track: Place) -> Option<Span> {
    workbench.hand.segments.iter().copied().find(|span| place_of(*span) == track)
}

fn via_span(workbench: &Workbench, via: Place) -> Option<Span> {
    workbench.hand.vias.iter().copied().find(|span| place_of(*span) == via)
}

/// The circuit in use that has put something on the board, and where.
fn block_of<'a>(workbench: &'a Workbench, picked: &Picked) -> Option<(&'a cw_doc::Block, &'a cw_doc::Spot)> {
    let mut placed = workbench.blocks.iter().filter_map(|block| Some((block, block.put.as_ref()?)));
    let at = |place: Place| move |spot: &cw_doc::Spot| place_of(spot.span) == place;
    match picked {
        Picked::Block(path) => placed.find(|(block, _)| block.path == *path),
        Picked::Part(part) | Picked::Label(part) => placed.find(|(_, spot)| spot.parts.contains(part)),
        Picked::Text(index) => {
            let span = workbench.hand.texts.get(*index)?;
            placed.find(|(_, spot)| at(place_of(*span))(spot))
        }
        Picked::Track(place) | Picked::Via(place) | Picked::Plane(place) => placed.find(|(_, spot)| at(*place)(spot)),
        Picked::Auto(_) => None,
    }
}

/// What the code calls a pad, if that tells which one it is.
fn pin_name(workbench: &Workbench, part: &Footprint, pad: &Pad) -> Option<String> {
    let alone = part.pads.iter().filter(|other| other.number == pad.number).count() == 1;
    let path = workbench.paths.get(&part.reference)?;
    (alone && !pad.number.is_empty()).then(|| format!("{path}.{}", pad.number))
}

/// The pin that a track on `net` ends on at a place, and the layer of its
/// pad if it has only one.
fn pin_there(workbench: &Workbench, board: &Board, net: usize, at: Point) -> Option<(String, Option<Layer>)> {
    let on = |(part, pad): &(&Footprint, &Pad)| pad.net == net && far(part.pad_centre(pad), at) < 1e-4;
    let (part, pad) = board.pads().find(on)?;
    let layer = pad.layers.first().copied().filter(|_| pad.drill.is_none());
    Some((pin_name(workbench, part, pad)?, layer))
}

/// The width of the tracks of a net that the code asks for.
fn usual_width(workbench: &Workbench, net: usize) -> Option<f64> {
    let plan = &workbench.plan;
    let order = plan.orders.iter().find(|order| order.net == net).map(|order| order.width);
    order.or(plan.pairs.iter().find(|pair| pair.nets.contains(&net)).map(|pair| pair.width))
}

/// A line of code for a track through some corners.
fn track_line(workbench: &Workbench, board: &Board, net: usize, corners: &[(Point, Layer)], width: f64) -> Option<String> {
    let name = workbench.net_in_code(board.net_name(net))?;
    let last = corners.len().checked_sub(1)?;
    let mut starts = None;
    let corners: Vec<(Point, Layer, Option<String>)> = corners
        .iter()
        .enumerate()
        .map(|(index, (at, layer))| {
            let end = (index == 0 || index == last).then(|| pin_there(workbench, board, net, *at)).flatten();
            if let (0, Some((_, own))) = (index, &end) {
                starts = *own;
            }
            (*at, *layer, end.map(|end| end.0))
        })
        .collect();
    let own = usual_width(workbench, net).is_none_or(|usual| (usual - width).abs() > 1e-9);
    Some(edit::track(&name, &corners, starts, own.then_some(width)))
}

/// Lines of code for all that the router has laid of a net, but for the
/// track `without`.
fn as_code(workbench: &Workbench, board: &Board, net: usize, without: Option<&Run>) -> Vec<String> {
    let runs = copper::runs(board, net, workbench.hand.segments.len());
    let name = workbench.net_in_code(board.net_name(net)).unwrap_or_default();
    let vias = copper::loose_vias(board, net, workbench.hand.vias.len(), &runs);
    let left = runs.iter().filter(|run| without.is_none_or(|not| not.segments != run.segments));
    let tracks = left.filter_map(|run| track_line(workbench, board, net, &run.corners, run.width));
    let mut lines: Vec<String> = tracks.collect();
    lines.extend(vias.into_iter().map(|at| edit::via(&name, at, None)));
    lines
}

impl BoardEdit {
    fn snap(&self, at: Point) -> Point {
        at.map(|v| {
            let on = (v / self.grid).round() * self.grid;
            (on * 1e6).round() / 1e6
        })
    }

    /// Lets go of all that is not done.
    fn clear(&mut self) {
        (self.drag, self.draft) = (None, None);
    }

    fn take(&mut self, tool: Tool) {
        self.clear();
        self.tool = tool;
        if tool != Tool::Select {
            self.picked = None;
        }
    }

    /// Whether what is picked is still there.
    fn still_there(&self, workbench: &Workbench, board: &Board) -> bool {
        match &self.picked {
            None => true,
            Some(Picked::Part(part) | Picked::Label(part)) => board.footprint_by_reference(part).is_some(),
            Some(picked @ Picked::Block(_)) => block_of(workbench, picked).is_some(),
            Some(Picked::Text(index)) => *index < board.texts.len(),
            Some(Picked::Track(at)) => track_span(workbench, *at).is_some(),
            Some(Picked::Via(at)) => via_span(workbench, *at).is_some(),
            Some(Picked::Plane(at)) => plane_span(workbench, *at).is_some(),
            Some(Picked::Auto(run)) => {
                let same = |(index, two): (&usize, &[(Point, Layer)])| {
                    board.segments.get(*index).is_some_and(|track| {
                        let ends = [track.start, track.end];
                        track.net == run.net && ends.contains(&two[0].0) && ends.contains(&two[1].0)
                    })
                };
                run.segments.iter().zip(run.corners.windows(2)).all(same)
            }
        }
    }

    // ----- the bar ----------------------------------------------------------

    /// Draws the controls. Returns the room below them.
    pub fn controls(&mut self, ui: &mut Ui, rect: Rect, layer: Layer, workbench: &mut Workbench) -> Rect {
        let Some(board) = workbench.pcb.board.clone() else { return rect };
        if !self.still_there(workbench, &board) {
            self.picked = None;
        }
        bar(ui, rect, |ui| {
            for (tool, name, key, about) in TOOLS {
                let hint = format!("{about} ({})", key.name());
                if ui.selectable_label(self.tool == tool, name).on_hover_text(hint).clicked() {
                    self.take(tool);
                }
            }
            ui.separator();
            egui::ComboBox::from_id_salt("grid of the board")
                .selected_text(format!("{} mm", self.grid))
                .width(64.0)
                .show_ui(ui, |ui| {
                    for grid in GRIDS {
                        ui.selectable_value(&mut self.grid, grid, format!("{grid} mm"));
                    }
                })
                .response
                .on_hover_text("The grid that things are put on");
            self.unplaced(ui, workbench, &board);
            undo_buttons(ui, workbench);
            ui.separator();
            match self.tool {
                Tool::Select => self.picked_controls(ui, workbench, &board),
                Tool::Track => {
                    let field = egui::DragValue::new(&mut self.width).range(0.0..=20.0).speed(0.02).max_decimals(3);
                    let field = field.custom_formatter(|width, _| {
                        if width <= 0.0 { "as its route".into() } else { format!("{width:.3} mm") }
                    });
                    ui.label("Width");
                    ui.add(field);
                    ui.weak(format!("on {}", edit::layer(layer)));
                }
                Tool::Pair => {
                    ui.checkbox(&mut self.even, "Equal lengths")
                        .on_hover_text("Give the shorter track of the two meanders, where there is room");
                }
                Tool::Via => _ = ui.weak("Click a track, a pad or a plane"),
                Tool::Keepout => _ = ui.weak("No tracks, vias or planes there, on any layer"),
                Tool::Plane => {
                    let nets = nets(workbench, &board);
                    if self.net.as_ref().is_none_or(|net| !nets.contains(net)) {
                        self.net = nets.iter().find(|net| *net == "GND").or(nets.first()).cloned();
                    }
                    egui::ComboBox::from_id_salt("net of the plane")
                        .selected_text(self.net.clone().unwrap_or_default())
                        .height(400.0)
                        .show_ui(ui, |ui| {
                            for net in nets {
                                let on = self.net.as_ref() == Some(&net);
                                if ui.selectable_label(on, &net).clicked() {
                                    self.net = Some(net);
                                }
                            }
                        });
                    ui.weak(format!("on {}", edit::layer(layer)));
                }
                Tool::Text => {
                    ui.add(egui::TextEdit::singleline(&mut self.text).desired_width(120.0));
                    ui.add(size_field(&mut self.size));
                }
            }
        })
    }

    /// The parts that are not on the board, to put them there.
    fn unplaced(&mut self, ui: &mut Ui, workbench: &mut Workbench, board: &Board) {
        let missing: Vec<(String, String)> = workbench
            .paths
            .iter()
            .filter(|(reference, _)| board.footprint_by_reference(reference).is_none())
            .map(|(reference, path)| (reference.clone(), path.clone()))
            .collect();
        if missing.is_empty() {
            return;
        }
        // Circuits with a layout, but not those in others of these.
        let mut whole: Vec<&cw_doc::Block> = Vec::new();
        for block in &workbench.blocks {
            let off = block.parts.iter().all(|part| missing.iter().any(|one| one.0 == *part));
            let inside = whole.iter().any(|other| block.path.starts_with(&format!("{}.", other.path)));
            if block.laid_out && block.put.is_none() && off && !inside {
                whole.push(block);
            }
        }
        let mut wanted = None;
        ui.menu_button(format!("Place ({})", missing.len()), |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            egui::ScrollArea::vertical().max_height(400.0).show(ui, |ui| {
                for block in &whole {
                    if ui.button(format!("{} ({})", block.path, block.circuit)).clicked() {
                        wanted = Some((None, block.path.clone()));
                        ui.close();
                    }
                }
                if !whole.is_empty() {
                    ui.separator();
                }
                for (reference, path) in &missing {
                    if ui.button(path).clicked() {
                        wanted = Some((Some(reference.clone()), path.clone()));
                        ui.close();
                    }
                }
            });
        })
        .response
        .on_hover_text("The parts that are not on the board yet");
        if let Some((reference, path)) = wanted {
            // Beside the board, for it to be dragged to its place.
            let body = cw_pcb::body(board);
            let at = self.snap(body.map_or([0.0; 2], |(min, max)| [max[0] + 5.0, min[1] + 5.0]));
            if workbench.edit_code(|code| code.place(&path, at, 0.0, Layer::Fcu)) {
                self.take(Tool::Select);
                self.picked = Some(match reference {
                    Some(reference) => {
                        workbench.select(Some(reference.clone()));
                        Picked::Part(reference)
                    }
                    None => Picked::Block(path),
                });
            }
        }
    }

    fn picked_controls(&mut self, ui: &mut Ui, workbench: &mut Workbench, board: &Board) {
        let Some(picked) = self.picked.clone() else {
            ui.weak("Pick something to change it");
            return;
        };
        if let Some((block, _)) = block_of(workbench, &picked) {
            let hint = format!(
                "Move all of {}, which has the layout of the circuit {}. Without, a part of it gets a place of its own",
                block.path, block.circuit
            );
            if ui.checkbox(&mut self.whole, "As a whole").on_hover_text(hint).changed() {
                self.picked = None;
                return;
            }
        }
        match &picked {
            Picked::Part(part) => {
                ui.strong(part);
                self.reuse(ui, workbench, board, part);
            }
            Picked::Block(path) => {
                ui.strong(path);
            }
            Picked::Label(part) => {
                ui.label(format!("Name of {part}"));
                self.lettering(ui, workbench, board, &picked);
                if ui.button("Usual place").clicked()
                    && let Some(path) = workbench.paths.get(part).cloned()
                {
                    workbench.edit_code(|code| code.label(&path, None));
                }
            }
            Picked::Text(_) => {
                ui.label("Text");
                self.lettering(ui, workbench, board, &picked);
            }
            Picked::Track(at) => {
                if let Some((index, _)) =
                    workbench.hand.segments.iter().enumerate().find(|(_, span)| place_of(**span) == *at)
                    && let Some(track) = board.segments.get(index)
                {
                    ui.label(format!("Track of {}", net_label(workbench, board, track.net)));
                    let id = ui.id().with("width of the track");
                    let mut width = ui.data(|data| data.get_temp(id)).unwrap_or(track.width);
                    let field = egui::DragValue::new(&mut width).range(0.05..=20.0).speed(0.02).max_decimals(3);
                    let field = ui.add(field.suffix(" mm"));
                    ui.data_mut(|data| data.insert_temp(id, width));
                    if settled(&field) {
                        ui.data_mut(|data| data.remove::<f64>(id));
                        if (width - track.width).abs() > 1e-9
                            && let Some(span) = track_span(workbench, *at)
                        {
                            workbench.edit_code(|code| code.set_width(span, Some(width)));
                        }
                    }
                    self.net_controls(ui, workbench, board, track.net);
                }
            }
            Picked::Auto(run) => {
                ui.label(format!("Routed track of {}", net_label(workbench, board, run.net)));
                if ui
                    .button("Keep")
                    .on_hover_text("Write all tracks of this net into the code, where they stay as they are and can be changed")
                    .clicked()
                {
                    let lines = as_code(workbench, board, run.net, None);
                    workbench.edit_code(|code| lines.into_iter().for_each(|line| code.add(line)));
                    self.picked = None;
                }
                self.net_controls(ui, workbench, board, run.net);
            }
            Picked::Via(_) => _ = ui.label("Via"),
            Picked::Plane(at) if is_keepout(workbench, *at) => {
                ui.label("Keep free of");
                self.keepout_controls(ui, workbench, *at);
            }
            Picked::Plane(at) => {
                ui.label("Plane");
                if plane_corners(workbench, *at).is_none() {
                    ui.weak("over all of the board");
                }
            }
        }
        if matches!(picked, Picked::Part(_) | Picked::Block(_) | Picked::Label(_) | Picked::Text(_))
            && ui.button("Rotate").on_hover_text("A quarter turn (R)").clicked()
        {
            self.rotate(workbench, board);
        }
        if matches!(picked, Picked::Part(_) | Picked::Block(_) | Picked::Text(_))
            && ui.button("Flip").on_hover_text("To the other side of the board (F)").clicked()
        {
            self.flip(workbench, board);
        }
        let hint = match picked {
            Picked::Part(_) | Picked::Block(_) => "Take it off the board (Del)",
            Picked::Label(_) => "Leave the name off the board (Del)",
            Picked::Auto(_) => "Delete this track. The rest of the net stays, and the router leaves it alone (Del)",
            _ => "Delete it (Del)",
        };
        if ui.button("Delete").on_hover_text(hint).clicked() {
            self.delete(workbench, board);
        }
    }

    /// Makes what is laid out for one use of a circuit the layout of it.
    fn reuse(&mut self, ui: &mut Ui, workbench: &mut Workbench, board: &Board, part: &str) {
        // The innermost circuit around it.
        let around = workbench.blocks.iter().rfind(|block| block.parts.iter().any(|own| own == part));
        let Some(block) = around.filter(|block| reuse::can(block, board)).cloned() else { return };
        let hint = format!(
            "Write where the parts of {} are into the circuit {}, for each use of it to be placed as a whole \
             with the same layout",
            block.path, block.circuit
        );
        if !ui.button("Make layout").on_hover_text(hint).clicked() {
            return;
        }
        let (blocks, paths) = (workbench.blocks.clone(), workbench.paths.clone());
        if workbench.edit_code(|code| _ = reuse::make_layout(code, &block, &blocks, &paths, board)) {
            self.whole = true;
            self.picked = Some(Picked::Block(block.path));
        }
    }

    /// Whether the router is to route a net.
    fn net_controls(&mut self, ui: &mut Ui, workbench: &mut Workbench, board: &Board, net: usize) {
        let Some(name) = workbench.net_in_code(board.net_name(net)) else { return };
        let Some(document) = &workbench.document else { return };
        let mut on = !edit::Editor::new(document, &[]).is_off(&name);
        if ui.checkbox(&mut on, "Autoroute").on_hover_text("Let the router lay what is missing of this net").changed() {
            workbench.edit_code(|code| code.set_off(&name, !on));
        }
    }

    /// The words and the size of a text.
    fn lettering(&mut self, ui: &mut Ui, workbench: &mut Workbench, board: &Board, picked: &Picked) {
        let Some(now) = text_of(board, picked) else { return };
        let id = ui.id().with("the text picked");
        let (mut words, mut size) =
            ui.data(|data| data.get_temp::<(String, f64)>(id)).unwrap_or((now.text.clone(), now.size));
        let mut done = false;
        let mut busy = false;
        if matches!(picked, Picked::Text(_)) {
            let field = ui.add(egui::TextEdit::singleline(&mut words).desired_width(120.0));
            done |= field.lost_focus();
            busy |= field.has_focus();
        }
        let field = ui.add(size_field(&mut size));
        done |= settled(&field);
        busy |= field.has_focus() || field.dragged();
        match busy && !done {
            true => ui.data_mut(|data| data.insert_temp(id, (words.clone(), size))),
            false => ui.data_mut(|data| _ = data.remove_temp::<(String, f64)>(id)),
        }
        if done && !words.trim().is_empty() && (words != now.text || size != now.size) {
            write_text(workbench, board, picked, Text { text: words, size, ..now });
        }
    }

    // ----- what is done to the thing picked ---------------------------------

    fn rotate(&mut self, workbench: &mut Workbench, board: &Board) {
        match self.picked.clone() {
            Some(Picked::Part(part)) => {
                let (Some(on), Some(path)) = (board.footprint_by_reference(&part), workbench.paths.get(&part).cloned())
                else {
                    return;
                };
                let (at, turn, side) = (on.at, on.rotation + 90.0, on.layer);
                workbench.edit_code(|code| code.place(&path, at, turn, side));
            }
            Some(picked @ Picked::Block(_)) => {
                let Some((path, spot)) = block_of(workbench, &picked).map(|(b, s)| (b.path.clone(), s.clone())) else {
                    return;
                };
                workbench.edit_code(|code| code.place(&path, spot.at, spot.rotation + 90.0, spot.side));
            }
            Some(picked) => {
                if let Some(text) = text_of(board, &picked) {
                    let rotation = (text.rotation + 90.0).rem_euclid(360.0);
                    write_text(workbench, board, &picked, Text { rotation, ..text });
                }
            }
            None => {}
        }
    }

    fn flip(&mut self, workbench: &mut Workbench, board: &Board) {
        let other = |side: Layer| if side == Layer::Bcu { Layer::Fcu } else { Layer::Bcu };
        match self.picked.clone() {
            Some(Picked::Part(part)) => {
                let (Some(on), Some(path)) = (board.footprint_by_reference(&part), workbench.paths.get(&part).cloned())
                else {
                    return;
                };
                let (at, turn, side) = (on.at, on.rotation, other(on.layer));
                workbench.edit_code(|code| code.place(&path, at, turn, side));
            }
            Some(picked @ Picked::Block(_)) => {
                let Some((path, spot)) = block_of(workbench, &picked).map(|(b, s)| (b.path.clone(), s.clone())) else {
                    return;
                };
                workbench.edit_code(|code| code.place(&path, spot.at, spot.rotation, other(spot.side)));
            }
            Some(picked @ Picked::Text(_)) => {
                if let Some(text) = text_of(board, &picked) {
                    write_text(workbench, board, &picked, Text { layer: other(text.layer), ..text });
                }
            }
            _ => {}
        }
    }

    fn delete(&mut self, workbench: &mut Workbench, board: &Board) {
        let Some(picked) = self.picked.take() else { return };
        let span = match &picked {
            Picked::Part(part) => {
                let path = workbench.paths.get(part);
                let document = workbench.document.as_ref();
                path.zip(document).and_then(|(path, document)| edit::Editor::new(document, &[]).placed(path))
            }
            Picked::Block(_) => block_of(workbench, &picked).map(|(_, spot)| spot.span),
            Picked::Label(part) => {
                if let Some(path) = workbench.paths.get(part).cloned() {
                    workbench.edit_code(|code| code.label(&path, Some(edit::label(&path, None))));
                }
                return;
            }
            Picked::Text(index) => workbench.hand.texts.get(*index).copied(),
            Picked::Track(at) => track_span(workbench, *at),
            Picked::Via(at) => via_span(workbench, *at),
            Picked::Plane(at) => plane_span(workbench, *at),
            Picked::Auto(run) => {
                // What is left of the net becomes code: the router would lay
                // the track again.
                let lines = as_code(workbench, board, run.net, Some(run));
                if let Some(name) = workbench.net_in_code(board.net_name(run.net)) {
                    workbench.edit_code(|code| {
                        lines.into_iter().for_each(|line| code.add(line));
                        code.set_off(&name, true);
                    });
                }
                return;
            }
        };
        if let Some(span) = span {
            workbench.edit_code(|code| code.delete(span));
        }
    }

    // ----- the mouse --------------------------------------------------------

    /// What a click at a place picks: all of a circuit where that is placed
    /// as a whole.
    fn at(&self, workbench: &Workbench, board: &Board, at: Point, layer: Layer, margin: f64) -> Option<Picked> {
        let picked = self.single_at(workbench, board, at, layer, margin)?;
        let alone = !self.whole && matches!(picked, Picked::Part(_) | Picked::Label(_));
        let block = block_of(workbench, &picked).filter(|_| !alone);
        Some(block.map_or(picked.clone(), |(block, _)| Picked::Block(block.path.clone())))
    }

    /// What is at a place. The small things are over the large ones.
    fn single_at(&self, workbench: &Workbench, board: &Board, at: Point, layer: Layer, margin: f64) -> Option<Picked> {
        let on_text = |text: &Text| text.is_at(at, margin / 2.0);
        if let Some(index) = board.texts.iter().position(on_text) {
            return Some(Picked::Text(index));
        }
        let pad = pad_at(board, at, layer, 0.0).filter(|(part, _)| workbench.paths.contains_key(&part.reference));
        if let Some((part, _)) = pad {
            return Some(Picked::Part(part.reference.clone()));
        }
        let vias = board.vias.iter().zip(&workbench.hand.vias);
        for (via, span) in vias {
            if far(via.at, at) <= via.size / 2.0 + margin / 2.0 {
                return Some(Picked::Via(place_of(*span)));
            }
        }
        if let Some(index) = segment_at(board, at, layer, margin / 2.0) {
            if let Some(span) = workbench.hand.segments.get(index) {
                return Some(Picked::Track(place_of(*span)));
            }
            let runs = copper::runs(board, board.segments[index].net, workbench.hand.segments.len());
            return runs.into_iter().find(|run| run.segments.contains(&index)).map(Picked::Auto);
        }
        let place = |[x, y]: Point| cw_core::geometry::Point {
            x: cw_core::geometry::Millimetres(x),
            y: cw_core::geometry::Millimetres(y),
        };
        // The name of a small part may reach over it: there it is the part.
        let named = board.footprints.iter().find(|part| {
            workbench.paths.contains_key(&part.reference)
                && board.label(part).as_ref().is_some_and(on_text)
                && !pcb::footprint_body(part).contains(place(at))
        });
        if let Some(part) = named {
            return Some(Picked::Label(part.reference.clone()));
        }
        let size = |part: &&Footprint| {
            let (width, height) = pcb::footprint_body(part).size();
            width * height
        };
        let over = board.footprints.iter().filter(|part| {
            workbench.paths.contains_key(&part.reference)
                && pcb::footprint_body(part).inflated(margin / 2.0).contains(place(at))
        });
        if let Some(part) = over.min_by(|a, b| size(a).total_cmp(&size(b))) {
            return Some(Picked::Part(part.reference.clone()));
        }
        // A plane by its edge: it is under everything.
        let planes = workbench.hand.zones.iter().zip(&board.zones).map(|(span, zone)| (span, zone.layer == layer));
        let areas = workbench.hand.keepouts.iter().zip(&board.keepouts).map(|(span, area)| (span, area.on(layer)));
        areas.chain(planes).find_map(|(span, here)| {
            let corners = plane_corners(workbench, place_of(*span))?;
            let sides = corners.iter().zip(corners.iter().cycle().skip(1));
            let near = sides.map(|(a, b)| off_line(at, *a, *b).0).fold(f64::INFINITY, f64::min);
            (near <= margin && here).then(|| Picked::Plane(place_of(*span)))
        })
    }

    /// What a drag that begins at a place moves.
    fn grab(&self, workbench: &Workbench, board: &Board, at: Point, picked: &Picked, margin: f64) -> Option<Drag> {
        match picked {
            Picked::Part(part) => {
                let on = board.footprint_by_reference(part)?;
                Some(Drag::Part(part.clone(), minus(on.at, at)))
            }
            Picked::Block(path) => Some(Drag::Block(path.clone(), minus(block_of(workbench, picked)?.1.at, at))),
            Picked::Label(part) => {
                Some(Drag::Label(part.clone(), minus(text_of(board, picked)?.at, at)))
            }
            Picked::Text(index) => Some(Drag::Text(*index, minus(board.texts.get(*index)?.at, at))),
            Picked::Via(via) => Some(Drag::Via(*via)),
            Picked::Track(_) | Picked::Auto(_) => {
                let corners = match picked {
                    Picked::Track(track) => hand_corners(workbench, board, *track),
                    Picked::Auto(run) => run.corners.clone(),
                    _ => return None,
                };
                let net = match picked {
                    Picked::Auto(run) => run.net,
                    _ => segment_at(board, at, corners.first()?.1, margin).map(|index| board.segments[index].net)?,
                };
                // One on a pad stays there: the track bends beside it.
                let last = corners.len() - 1;
                let held = |index: usize| {
                    (index == 0 || index == last) && pin_there(workbench, board, net, corners[index].0).is_some()
                };
                let near = (0..corners.len()).filter(|index| !held(*index) && far(corners[*index].0, at) <= 2.0 * margin);
                let near = near.min_by(|a, b| far(corners[*a].0, at).total_cmp(&far(corners[*b].0, at)));
                let (index, new) = match near {
                    Some(index) => (index, false),
                    None => {
                        let gap = |index: &usize| off_line(at, corners[*index].0, corners[*index + 1].0).0;
                        ((0..last).min_by(|a, b| gap(a).total_cmp(&gap(b)))?, true)
                    }
                };
                Some(Drag::Corner { track: picked.clone(), corners, at: index, new })
            }
            Picked::Plane(plane) => {
                let mut corners = plane_corners(workbench, *plane)?;
                let near = (0..corners.len()).min_by(|a, b| far(corners[*a], at).total_cmp(&far(corners[*b], at)))?;
                if far(corners[near], at) <= 2.0 * margin {
                    return Some(Drag::PlaneCorner { plane: *plane, corners, at: near });
                }
                let count = corners.len();
                let gap = |index: &usize| off_line(at, corners[*index], corners[(*index + 1) % count]).0;
                let side = (0..count).min_by(|a, b| gap(a).total_cmp(&gap(b)))?;
                corners.insert(side + 1, at);
                Some(Drag::PlaneCorner { plane: *plane, corners, at: side + 1 })
            }
        }
    }

    /// The board as it is while something is dragged over it.
    pub fn preview(&self, workbench: &Workbench, to: Option<Point>) -> Option<Board> {
        let (drag, to) = (self.drag.as_ref()?, to?);
        let mut board = workbench.pcb.board.clone()?;
        match drag {
            Drag::Part(part, by) => {
                let at = self.snap(plus(to, *by));
                board.footprints.iter_mut().filter(|other| other.reference == *part).for_each(|on| on.at = at);
            }
            Drag::Block(path, by) => {
                let spot = block_of(workbench, &Picked::Block(path.clone()))?.1;
                let by = minus(self.snap(plus(to, *by)), spot.at);
                let own = |span: &Span| place_of(*span) == place_of(spot.span);
                let parts = board.footprints.iter_mut().filter(|part| spot.parts.contains(&part.reference));
                parts.for_each(|part| part.at = plus(part.at, by));
                let hand = &workbench.hand;
                for (track, _) in board.segments.iter_mut().zip(&hand.segments).filter(|one| own(one.1)) {
                    (track.start, track.end) = (plus(track.start, by), plus(track.end, by));
                }
                for (via, _) in board.vias.iter_mut().zip(&hand.vias).filter(|one| own(one.1)) {
                    via.at = plus(via.at, by);
                }
                for (text, _) in board.texts.iter_mut().zip(&hand.texts).filter(|one| own(one.1)) {
                    text.at = plus(text.at, by);
                }
            }
            Drag::Text(index, by) => board.texts.get_mut(*index)?.at = self.snap(plus(to, *by)),
            Drag::Label(part, by) => {
                let on = board.footprint_by_reference(part)?;
                let label = board.label(on)?;
                let at = minus(self.snap(plus(to, *by)), on.at);
                board.labels.retain(|other| other.part != *part);
                board.labels.push(cw_pcb::Label {
                    part: part.clone(),
                    shown: true,
                    at: Some(at),
                    rotation: label.rotation,
                    size: label.size,
                });
            }
            Drag::Via(via) => {
                let index = workbench.hand.vias.iter().position(|span| place_of(*span) == *via)?;
                board.vias.get_mut(index)?.at = self.snap(to);
            }
            Drag::Corner { track, .. } => {
                let gone: Vec<usize> = match track {
                    Picked::Auto(run) => run.segments.clone(),
                    Picked::Track(at) => {
                        let spans = workbench.hand.segments.iter().enumerate();
                        spans.filter(|(_, span)| place_of(**span) == *at).map(|(index, _)| index).collect()
                    }
                    _ => Vec::new(),
                };
                let like = board.segments.get(*gone.first()?)?.clone();
                let mut index = 0;
                board.segments.retain(|_| {
                    index += 1;
                    !gone.contains(&(index - 1))
                });
                let corners = self.bent(to)?;
                board.segments.extend(corners.windows(2).map(|two| cw_pcb::Segment {
                    start: two[0].0,
                    end: two[1].0,
                    layer: two[0].1,
                    ..like.clone()
                }));
            }
            Drag::PlaneCorner { .. } | Drag::Region(_) => return None,
        }
        Some(board)
    }

    /// The corners of the track that is dragged.
    fn bent(&self, to: Point) -> Option<Vec<(Point, Layer)>> {
        let Some(Drag::Corner { corners, at, new, .. }) = &self.drag else { return None };
        let mut corners = corners.clone();
        let to = self.snap(to);
        match new {
            true => corners.insert(at + 1, (to, corners[*at].1)),
            false => corners[*at].0 = to,
        }
        Some(corners)
    }

    /// Writes down what was dragged.
    fn drop(&mut self, workbench: &mut Workbench, board: &Board, layer: Layer, to: Point) {
        let bent = self.bent(to);
        let Some(drag) = self.drag.take() else { return };
        match drag {
            Drag::Part(part, by) => {
                let at = self.snap(plus(to, by));
                if let (Some(on), Some(path)) =
                    (board.footprint_by_reference(&part), workbench.paths.get(&part).cloned())
                    && on.at != at
                {
                    let (turn, side) = (on.rotation, on.layer);
                    workbench.edit_code(|code| code.place(&path, at, turn, side));
                }
            }
            Drag::Block(path, by) => {
                let Some(spot) = block_of(workbench, &Picked::Block(path.clone())).map(|one| one.1.clone()) else {
                    return;
                };
                let at = self.snap(plus(to, by));
                if at != spot.at {
                    workbench.edit_code(|code| code.place(&path, at, spot.rotation, spot.side));
                }
            }
            Drag::Label(part, by) => {
                let picked = Picked::Label(part);
                if let Some(text) = text_of(board, &picked) {
                    write_text(workbench, board, &picked, Text { at: self.snap(plus(to, by)), ..text });
                }
            }
            Drag::Text(index, by) => {
                let picked = Picked::Text(index);
                if let Some(text) = text_of(board, &picked) {
                    write_text(workbench, board, &picked, Text { at: self.snap(plus(to, by)), ..text });
                }
            }
            Drag::Via(via) => {
                let index = workbench.hand.vias.iter().position(|span| place_of(*span) == via);
                let net = index.and_then(|index| board.vias.get(index)).map(|via| via.net);
                // Its size where that is its own.
                let size = index.and_then(|index| board.vias.get(index)).map(|via| [via.size, via.drill]);
                let size = size.filter(|size| *size != [workbench.plan.rules.via_size, workbench.plan.rules.via_drill]);
                let name = net.and_then(|net| workbench.net_in_code(board.net_name(net)));
                let Some((span, name)) = via_span(workbench, via).zip(name) else { return };
                let to = self.snap(to);
                let is_line = |code: &str| code.starts_with("via");
                workbench.edit_code(|code| {
                    // That of a track is where the track changes layers.
                    if is_line(code.code(span)) {
                        code.replace(span, edit::via(&name, to, size));
                    }
                });
            }
            Drag::Corner { track: Picked::Track(track), corners, at, new } => {
                let Some(span) = track_span(workbench, track) else { return };
                let to = self.snap(to);
                if new {
                    workbench.edit_code(|code| code.bend(span, at, to));
                } else if corners[at].0 != to {
                    workbench.edit_code(|code| _ = code.move_corner(span, at, to));
                }
            }
            Drag::Corner { track: Picked::Auto(run), .. } => {
                let line = bent.and_then(|corners| track_line(workbench, board, run.net, &corners, run.width));
                if let Some(line) = line {
                    workbench.edit_code(|code| code.add(line));
                }
                self.picked = None;
            }
            Drag::Corner { .. } => {}
            Drag::PlaneCorner { plane, mut corners, at } => {
                corners[at] = self.snap(to);
                let Some(span) = plane_span(workbench, plane) else { return };
                workbench.edit_code(|code| {
                    if let Some(area) = code.keepout_at(span) {
                        let words = |words: &'_ [cw_lang::ast::Ident]| words.iter().map(|word| word.name.clone()).collect::<Vec<_>>();
                        let (what, on) = (words(&area.what), words(&area.layers));
                        let [what, on] = [&what, &on].map(|words| words.iter().map(String::as_str).collect::<Vec<_>>());
                        return code.replace(span, edit::keepout(&what, &corners, &on));
                    }
                    let Some(plane) = code.plane_at(span) else { return };
                    let nets: Vec<&str> = plane.nets.iter().map(|net| net.name.as_str()).collect();
                    let on = plane.layer.as_ref().map(|layer| layer.name.as_str());
                    code.replace(span, edit::plane(&nets, on, Some(&corners)));
                });
            }
            Drag::Region(from) => {
                let to = self.snap(to);
                if (from[0] - to[0]).abs() > 1e-6 && (from[1] - to[1]).abs() > 1e-6 {
                    self.fill(workbench, layer, &[from, to]);
                }
            }
        }
    }

    /// What an area is free of, to choose.
    fn keepout_controls(&mut self, ui: &mut Ui, workbench: &mut Workbench, at: Place) {
        const WHAT: [&str; 3] = ["tracks", "vias", "planes"];
        let Some(span) = plane_span(workbench, at) else { return };
        let index = workbench.hand.keepouts.iter().position(|other| *other == span);
        let Some(area) = index.and_then(|index| workbench.pcb.board.as_ref()?.keepouts.get(index)).cloned() else { return };
        let Some(corners) = plane_corners(workbench, at) else { return };
        let mut bars = [area.tracks, area.vias, area.planes];
        let mut changed = false;
        for (what, bars) in WHAT.iter().zip(&mut bars) {
            changed |= ui.checkbox(bars, *what).changed();
        }
        // One that is free of nothing is none: that is what Delete is for.
        if !changed || !bars.contains(&true) {
            return;
        }
        let all = !bars.contains(&false);
        let what: Vec<&str> = WHAT.iter().zip(bars).filter(|(_, bars)| *bars && !all).map(|(what, _)| *what).collect();
        let on: Vec<String> = area.layers.iter().map(|layer| edit::layer(*layer)).collect();
        let on: Vec<&str> = on.iter().map(String::as_str).collect();
        let line = edit::keepout(&what, &corners, &on);
        workbench.edit_code(|code| code.replace(span, line));
    }

    fn fill(&mut self, workbench: &mut Workbench, layer: Layer, corners: &[Point]) {
        if self.tool == Tool::Keepout {
            let line = edit::keepout(&[], corners, &[]);
            workbench.edit_code(|code| code.add(line));
            return;
        }
        let Some(net) = self.net.clone() else { return };
        let line = edit::plane(&[&net], Some(&edit::layer(layer)), Some(corners));
        workbench.edit_code(|code| code.add(line));
    }

    /// Where a click is meant to be: on a pad it hits, or else on the grid.
    fn target<'a>(&self, board: &'a Board, at: Point, layer: Layer, margin: f64) -> (Point, Option<(&'a Footprint, &'a Pad)>) {
        match pad_at(board, at, layer, margin / 2.0).filter(|(_, pad)| pad.net != 0) {
            Some((part, pad)) => (part.pad_centre(pad), Some((part, pad))),
            None => (self.snap(at), None),
        }
    }

    /// A click while a track is laid.
    fn click_track(&mut self, workbench: &mut Workbench, board: &Board, at: Point, layer: &mut Layer, margin: f64) {
        let (to, pad) = self.target(board, at, *layer, margin);
        let Some(Draft::Track { net, corners, .. }) = &mut self.draft else {
            let begin = |net: usize, at: Point, on: Layer, pin: Option<String>, starts: Option<Layer>| {
                Some(Draft::Track { net, starts, corners: vec![(at, on, pin)] })
            };
            self.draft = match pad {
                Some((part, pad)) => {
                    let own = pad.layers.first().copied().filter(|_| pad.drill.is_none());
                    let on = own.unwrap_or(*layer);
                    let pin = pin_name(workbench, part, pad);
                    let starts = own.filter(|_| pin.is_some());
                    begin(pad.net, to, on, pin, starts)
                }
                None => match segment_at(board, at, *layer, margin) {
                    Some(index) => {
                        let track = &board.segments[index];
                        begin(track.net, off_line(at, track.start, track.end).1, track.layer, None, None)
                    }
                    None => {
                        workbench.message = Some("A track begins on a pad or on another track".into());
                        None
                    }
                },
            };
            if let Some(Draft::Track { corners, .. }) = &self.draft {
                *layer = corners[0].1;
            }
            return;
        };
        let net = *net;
        if let Some((part, pad)) = pad {
            if pad.net != net {
                workbench.message = Some(format!("Pad {} of {} is on another net", pad.number, part.reference));
                return;
            }
            corners.push((to, *layer, pin_name(workbench, part, pad)));
            // Down to a pad on the other side.
            if let (Some(own), None) = (pad.layers.first(), pad.drill)
                && own != layer
                && let Some(last) = corners.last_mut()
            {
                *layer = *own;
                last.1 = *own;
                let on_via = last.clone();
                corners.push(on_via);
            }
            self.finish(workbench, board);
            return;
        }
        // On a track of its own net it is done as well.
        let ends = segment_at(board, at, *layer, margin / 2.0).map(|index| &board.segments[index]);
        if let Some(track) = ends.filter(|track| track.net == net && track.layer == *layer) {
            corners.push((off_line(at, track.start, track.end).1, *layer, None));
            self.finish(workbench, board);
            return;
        }
        if corners.last().is_some_and(|last| last.0 == to) {
            // Twice at one place.
            self.finish(workbench, board);
            return;
        }
        corners.push((to, *layer, None));
    }

    fn click_pair(&mut self, workbench: &mut Workbench, board: &Board, at: Point, layer: &mut Layer, margin: f64) {
        let (to, pad) = self.target(board, at, *layer, margin);
        // The pad of another net next to a place.
        let beside = |net: usize, at: Point| {
            let own = board.pads().filter(|(_, pad)| pad.net == net);
            own.min_by(|a, b| far(a.0.pad_centre(a.1), at).total_cmp(&far(b.0.pad_centre(b.1), at)))
        };
        let pin = |part: &Footprint, pad: &Pad| {
            pin_name(workbench, part, pad).unwrap_or_else(|| edit::point(part.pad_centre(pad)))
        };
        let message = match (self.draft.take(), pad) {
            (Some(Draft::Pair { pair, layer, from, pins, mut centre }), pad) => {
                let Some((part, pad)) = pad.filter(|(_, pad)| pair.nets.contains(&pad.net)) else {
                    match centre.last() == Some(&to) {
                        true => {
                            self.draft = Some(Draft::Pair { pair, layer, from, pins, centre });
                            self.finish(workbench, board);
                        }
                        false => {
                            centre.push(to);
                            self.draft = Some(Draft::Pair { pair, layer, from, pins, centre });
                        }
                    }
                    return;
                };
                let first = usize::from(pair.nets[0] != pad.net);
                let Some((other_part, other)) = beside(pair.nets[1 - first], to) else { return };
                let mut ends = [to; 2];
                let mut names = [pin(part, pad), pin(part, pad)];
                ends[1 - first] = other_part.pad_centre(other);
                names[1 - first] = pin(other_part, other);
                if ends == from {
                    self.draft = Some(Draft::Pair { pair, layer, from, pins, centre });
                    return;
                }
                let hand = HandPair { pair: pair.clone(), layer, from, to: Some(ends), centre: centre.clone() };
                let lines = self.pair_lines(workbench, board, &hand);
                match lines {
                    Ok(lines) => {
                        self.write_pair(workbench, board, &hand, lines, &pins, Some(&names));
                        return;
                    }
                    Err(why) => {
                        self.draft = Some(Draft::Pair { pair, layer, from, pins, centre });
                        why
                    }
                }
            }
            (Some(Draft::HalfPair { net, at, pin: first }), Some((part, pad))) if pad.net != net => {
                let rules = &workbench.plan.rules;
                let width = Some(self.width).filter(|width| *width > 0.0).or(usual_width(workbench, net));
                let pair = Pair { nets: [net, pad.net], width: width.unwrap_or(0.2), gap: rules.clearance, on: Vec::new() };
                let pins = [first, pin(part, pad)];
                self.draft = Some(Draft::Pair { pair, layer: *layer, from: [at, to], pins, centre: Vec::new() });
                return;
            }
            (_, Some((part, pad))) => {
                if let Some(own) = pad.layers.first().filter(|_| pad.drill.is_none()) {
                    *layer = *own;
                }
                let pair = workbench.plan.pairs.iter().find(|pair| pair.nets.contains(&pad.net)).cloned();
                let partner = pair.and_then(|pair| {
                    let first = usize::from(pair.nets[0] != pad.net);
                    Some((beside(pair.nets[1 - first], to)?, first, pair))
                });
                self.draft = Some(match partner {
                    Some(((other_part, other), first, pair)) => {
                        let mut from = [to; 2];
                        let mut pins = [pin(part, pad), pin(part, pad)];
                        from[1 - first] = other_part.pad_centre(other);
                        pins[1 - first] = pin(other_part, other);
                        Draft::Pair { pair, layer: *layer, from, pins, centre: Vec::new() }
                    }
                    None => Draft::HalfPair { net: pad.net, at: to, pin: pin(part, pad) },
                });
                return;
            }
            (draft, None) => {
                self.draft = draft;
                "A pair begins on two pads: click one of each net".to_string()
            }
        };
        workbench.message = Some(message);
    }

    /// The corners of the two tracks, made equally long if they are to be.
    fn pair_lines(&self, workbench: &Workbench, board: &Board, hand: &HandPair) -> Result<[Vec<Point>; 2], String> {
        // The router goes around them: only what else is laid by hand is in
        // the way.
        let mut bare = board.clone();
        bare.segments.truncate(workbench.hand.segments.len());
        bare.vias.truncate(workbench.hand.vias.len());
        let even = (self.even && hand.to.is_some()).then_some(&workbench.plan.rules);
        copper::lay_pair(&bare, hand, even)
    }

    fn write_pair(
        &mut self,
        workbench: &mut Workbench,
        board: &Board,
        hand: &HandPair,
        lines: [Vec<Point>; 2],
        from: &[String; 2],
        to: Option<&[String; 2]>,
    ) {
        let names = hand.pair.nets.map(|net| workbench.net_in_code(board.net_name(net)));
        let [Some(a), Some(b)] = names else { return };
        let lengths = lines.each_ref().map(|line| copper::length(line));
        let pads = |index: usize| {
            let own = board.pads().find(|(part, pad)| part.pad_centre(pad) == hand.from[index]);
            own.and_then(|(_, pad)| pad.layers.first().copied().filter(|_| pad.drill.is_none()))
        };
        let code_of = |index: usize| {
            // A pad without a name of its own is given by its place.
            let name = |pin: &String| Some(pin.clone()).filter(|pin| !pin.contains(','));
            let last = lines[index].len() - 1;
            let corners: Vec<(Point, Layer, Option<String>)> = lines[index]
                .iter()
                .enumerate()
                .map(|(at, corner)| {
                    let pin = match at {
                        0 => name(&from[index]),
                        at if at == last => to.and_then(|to| name(&to[index])),
                        _ => None,
                    };
                    (*corner, hand.layer, pin)
                })
                .collect();
            let starts = corners[0].2.as_ref().and_then(|_| pads(index));
            let known = usual_width(workbench, hand.pair.nets[index]) == Some(hand.pair.width);
            edit::track([&a, &b][index], &corners, starts, (!known).then_some(hand.pair.width))
        };
        let tracks = [code_of(0), code_of(1)];
        let stated = workbench.plan.pairs.iter().any(|pair| pair.nets == hand.pair.nets);
        let said = format!(
            "pair {a}, {b} {}mm gap {}mm",
            edit::number(hand.pair.width),
            edit::number(hand.pair.gap)
        );
        let done = workbench.edit_code(|code| {
            if !stated {
                code.add(said);
            }
            tracks.into_iter().for_each(|line| code.add(line));
        });
        if done && self.even && to.is_some() {
            let apart = (lengths[0] - lengths[1]).abs();
            workbench.message = Some(match apart <= 0.11 {
                true => format!("Both tracks are {:.2} mm long", lengths[0]),
                false => format!("There is no room to make the two equally long: they differ by {apart:.2} mm"),
            });
        }
    }

    /// Writes down what is being laid.
    fn finish(&mut self, workbench: &mut Workbench, board: &Board) {
        match self.draft.take() {
            Some(Draft::Track { net, starts, corners }) if corners.len() > 1 => {
                let Some(name) = workbench.net_in_code(board.net_name(net)) else { return };
                let width = Some(self.width).filter(|width| *width > 0.0);
                let line = edit::track(&name, &corners, starts, width);
                workbench.edit_code(|code| code.add(line));
            }
            Some(Draft::Pair { pair, layer, from, pins, centre }) if !centre.is_empty() => {
                let hand = HandPair { pair, layer, from, to: None, centre };
                match self.pair_lines(workbench, board, &hand) {
                    Ok(lines) => self.write_pair(workbench, board, &hand, lines, &pins, None),
                    Err(why) => workbench.message = Some(why),
                }
            }
            _ => {}
        }
    }

    fn click_plane(&mut self, workbench: &mut Workbench, layer: Layer, at: Point, margin: f64) {
        let to = self.snap(at);
        let Some(Draft::Plane(corners)) = &mut self.draft else {
            self.draft = Some(Draft::Plane(vec![to]));
            return;
        };
        let closes = far(corners[0], at) <= 2.0 * margin || corners.last() == Some(&to);
        if !closes {
            corners.push(to);
        } else if corners.len() > 2 {
            let corners = std::mem::take(corners);
            self.draft = None;
            self.fill(workbench, layer, &corners);
        }
    }

    fn click_via(&mut self, workbench: &mut Workbench, board: &Board, layer: Layer, at: Point, margin: f64) {
        let pad = pad_at(board, at, layer, 0.0).filter(|(_, pad)| pad.net != 0);
        let track = segment_at(board, at, layer, margin).map(|index| &board.segments[index]);
        let (net, to) = match (pad, track) {
            (Some((_, pad)), _) => (pad.net, self.snap(at)),
            // In the middle of the track.
            (None, Some(track)) => (track.net, off_line(self.snap(at), track.start, track.end).1),
            (None, None) => match board.plane_at(layer, at) {
                Some(zone) => (zone.net, self.snap(at)),
                None => {
                    workbench.message = Some("There is no net here: a via goes on a track, a pad or a plane".into());
                    return;
                }
            },
        };
        if let Some(name) = workbench.net_in_code(board.net_name(net)) {
            workbench.edit_code(|code| code.add(edit::via(&name, to, None)));
        }
    }

    /// Does what the mouse and the keys say over the board, which is drawn
    /// already, and draws what is picked and what is being laid.
    pub fn act(
        &mut self,
        ui: &Ui,
        rect: Rect,
        response: &Response,
        nav: &Nav,
        layer: &mut Layer,
        workbench: &mut Workbench,
    ) {
        let Some(board) = workbench.pcb.board.clone() else { return };
        take_keyboard(ui, response);
        let at = |pos: Pos2| {
            let point = nav.to_document(rect, pos);
            [point.x.0, point.y.0]
        };
        let margin = f64::from(NEAR / nav.scale().max(1e-6));
        let pointer = response.hover_pos().or(response.interact_pointer_pos()).map(at);
        for (key, modifiers) in keys(ui, rect) {
            self.key(workbench, &board, layer, key, modifiers);
        }
        let primary = egui::PointerButton::Primary;
        if response.drag_started_by(primary)
            && let Some(from) = ui.input(|input| input.pointer.press_origin()).map(at)
        {
            match self.tool {
                Tool::Select => {
                    // What is picked already is taken before what is over it.
                    let picked = self.at(workbench, &board, from, *layer, margin);
                    self.drag = picked.as_ref().and_then(|picked| self.grab(workbench, &board, from, picked, margin));
                    self.picked = picked;
                }
                Tool::Plane | Tool::Keepout if self.draft.is_none() => self.drag = Some(Drag::Region(self.snap(from))),
                _ => {}
            }
        }
        if response.drag_stopped_by(primary) {
            match pointer {
                Some(to) => self.drop(workbench, &board, *layer, to),
                None => self.drag = None,
            }
        }
        if response.clicked()
            && let Some(at) = pointer
        {
            match self.tool {
                Tool::Select => {
                    self.picked = self.at(workbench, &board, at, *layer, margin);
                    match &self.picked {
                        Some(Picked::Part(part)) => workbench.select(Some(part.clone())),
                        Some(Picked::Auto(run)) => workbench.select_net(board.net_name(run.net).to_string()),
                        // The part of it that was hit.
                        Some(Picked::Block(_)) => match self.single_at(workbench, &board, at, *layer, margin) {
                            Some(Picked::Part(part)) => workbench.select(Some(part)),
                            _ => workbench.select(None),
                        },
                        _ => workbench.select(None),
                    }
                }
                Tool::Track => self.click_track(workbench, &board, at, layer, margin),
                Tool::Pair => self.click_pair(workbench, &board, at, layer, margin),
                Tool::Via => self.click_via(workbench, &board, *layer, at, margin),
                Tool::Plane | Tool::Keepout => self.click_plane(workbench, *layer, at, margin),
                Tool::Text => {
                    if !self.text.trim().is_empty() {
                        let side = if *layer == Layer::Bcu { Layer::Bcu } else { Layer::Fcu };
                        let text = Text {
                            text: self.text.clone(),
                            at: self.snap(at),
                            rotation: 0.0,
                            size: self.size,
                            layer: side,
                        };
                        workbench.edit_code(|code| code.add(edit::text(&text)));
                    }
                }
            }
        }
        // The last button puts down what is being laid.
        if response.secondary_clicked() {
            self.clear();
        }
        if response.hovered() {
            let over = pointer.and_then(|at| self.at(workbench, &board, at, *layer, margin));
            ui.ctx().set_cursor_icon(match self.tool {
                Tool::Select if self.drag.is_some() => egui::CursorIcon::Grabbing,
                Tool::Select if over.is_some() => egui::CursorIcon::Grab,
                Tool::Select => egui::CursorIcon::Default,
                Tool::Text => egui::CursorIcon::Text,
                _ => egui::CursorIcon::Crosshair,
            });
        }
        // The board may be another now.
        if let Some(board) = &workbench.pcb.board {
            self.paint(ui, rect, nav, *layer, workbench, board, pointer);
        }
    }

    fn key(&mut self, workbench: &mut Workbench, board: &Board, layer: &mut Layer, key: Key, modifiers: Modifiers) {
        if undo_key(workbench, key, modifiers) {
            self.clear();
            return;
        }
        if modifiers.any() && !modifiers.shift_only() {
            return;
        }
        match key {
            Key::Escape if self.draft.is_some() || self.drag.is_some() => self.clear(),
            Key::Escape if self.tool != Tool::Select => self.take(Tool::Select),
            Key::Escape => self.picked = None,
            Key::Enter => {
                if let Some(Draft::Plane(corners)) = &self.draft
                    && corners.len() > 2
                {
                    let corners = corners.clone();
                    self.draft = None;
                    self.fill(workbench, *layer, &corners);
                } else {
                    self.finish(workbench, board);
                }
            }
            Key::Backspace if self.draft.is_some() => match &mut self.draft {
                Some(Draft::Track { corners, .. }) if corners.len() > 1 => _ = corners.pop(),
                Some(Draft::Pair { centre, .. }) if !centre.is_empty() => _ = centre.pop(),
                Some(Draft::Plane(corners)) if corners.len() > 1 => _ = corners.pop(),
                _ => self.draft = None,
            },
            Key::Delete | Key::Backspace => self.delete(workbench, board),
            Key::R => self.rotate(workbench, board),
            Key::F => self.flip(workbench, board),
            // Through the board, where the track is now.
            Key::V if matches!(self.draft, Some(Draft::Track { .. })) => {
                let copper = board.copper();
                *layer = if *layer == Layer::Fcu { copper[copper.len() - 1] } else { Layer::Fcu };
                if let Some(Draft::Track { corners, .. }) = &mut self.draft
                    && let Some(last) = corners.last_mut()
                {
                    last.1 = *layer;
                }
            }
            _ => {
                if let Some(tool) = TOOLS.iter().find(|tool| tool.2 == key) {
                    self.take(tool.0);
                }
            }
        }
    }

    // ----- what is seen of it -----------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn paint(
        &self,
        ui: &Ui,
        rect: Rect,
        nav: &Nav,
        layer: Layer,
        workbench: &Workbench,
        board: &Board,
        pointer: Option<Point>,
    ) {
        let painter = ui.painter().with_clip_rect(rect);
        let at = |point: Point| nav.to_screen(rect, point);
        let mm = |v: f64| (v * f64::from(nav.scale())) as f32;
        let mark = Stroke::new(1.5_f32, theme::PICKED);
        let line = |points: &[Point], stroke: Stroke| {
            painter.add(egui::Shape::line(points.iter().map(|point| at(*point)).collect(), stroke));
        };
        let handle = |point: Point| {
            let square = Rect::from_center_size(at(point), egui::vec2(7.0, 7.0));
            painter.rect(square, 1.0, theme::CANVAS, mark, StrokeKind::Middle);
        };
        if self.drag.is_none() {
            match &self.picked {
                Some(picked @ (Picked::Label(_) | Picked::Text(_))) => {
                    if let Some(text) = text_of(board, picked) {
                        let [w, h] = text.extent().map(|side| side / 2.0 + 0.2);
                        let turn = |[x, y]: Point| {
                            let (sin, cos) = text.rotation.to_radians().sin_cos();
                            plus(text.at, [x * cos + y * sin, y * cos - x * sin])
                        };
                        line(&[[-w, -h], [w, -h], [w, h], [-w, h], [-w, -h]].map(turn), mark);
                    }
                }
                Some(picked @ Picked::Block(_)) => {
                    let parts = block_of(workbench, picked).map_or(&[][..], |(_, spot)| &spot.parts);
                    let bodies = parts.iter().filter_map(|part| board.footprint_by_reference(part)).map(|part| {
                        let body = pcb::footprint_body(part);
                        Rect::from_two_pos(at([body.min.x.0, body.min.y.0]), at([body.max.x.0, body.max.y.0]))
                    });
                    if let Some(area) = bodies.reduce(|a, b| a.union(b)) {
                        painter.rect_stroke(area.expand(4.0), 2.0, mark, StrokeKind::Outside);
                    }
                }
                Some(Picked::Track(track)) => {
                    let corners = hand_corners(workbench, board, *track);
                    line(&corners.iter().map(|corner| corner.0).collect::<Vec<_>>(), mark);
                    corners.iter().for_each(|corner| handle(corner.0));
                }
                Some(Picked::Auto(run)) => {
                    line(&run.corners.iter().map(|corner| corner.0).collect::<Vec<_>>(), mark);
                    run.corners.iter().for_each(|corner| handle(corner.0));
                }
                Some(Picked::Via(via)) => {
                    let index = workbench.hand.vias.iter().position(|span| place_of(*span) == *via);
                    if let Some(via) = index.and_then(|index| board.vias.get(index)) {
                        painter.circle_stroke(at(via.at), mm(via.size / 2.0) + 3.0, mark);
                    }
                }
                Some(Picked::Plane(plane)) => {
                    if let Some(mut corners) = plane_corners(workbench, *plane) {
                        corners.iter().for_each(|corner| handle(*corner));
                        corners.extend(corners.first().copied());
                        line(&corners, mark);
                    }
                }
                _ => {}
            }
        }
        let Some(pointer) = pointer else { return };
        match &self.drag {
            Some(Drag::PlaneCorner { corners, at: index, .. }) => {
                let mut corners = corners.clone();
                corners[*index] = self.snap(pointer);
                corners.extend(corners.first().copied());
                line(&corners, mark);
            }
            Some(Drag::Region(from)) => {
                let area = Rect::from_two_pos(at(*from), at(self.snap(pointer)));
                painter.rect(area, 0.0, pcb::plane_ink(layer, true), mark, StrokeKind::Middle);
            }
            _ => {}
        }
        let margin = f64::from(NEAR / nav.scale().max(1e-6));
        let (to, _) = self.target(board, pointer, layer, margin);
        match &self.draft {
            Some(Draft::Track { net, corners, .. }) => {
                let width = Some(self.width).filter(|width| *width > 0.0).or(usual_width(workbench, *net));
                let width = mm(width.unwrap_or(0.2)).max(1.5);
                for two in corners.windows(2) {
                    line(&[two[0].0, two[1].0], Stroke::new(width, pcb::solid(two[0].1)));
                }
                for two in corners.windows(2).filter(|two| two[0].1 != two[1].1) {
                    painter.circle_filled(at(two[1].0), mm(workbench.plan.rules.via_size / 2.0), theme::PICKED);
                }
                if let Some(last) = corners.last() {
                    line(&[last.0, to], Stroke::new(width, pcb::solid(layer).gamma_multiply(0.7)));
                }
            }
            Some(Draft::HalfPair { at: first, .. }) => {
                painter.circle_stroke(at(*first), 8.0, mark);
            }
            Some(Draft::Pair { pair, layer, from, centre, .. }) => {
                let mut centre = centre.clone();
                centre.push(to);
                let hand = HandPair { pair: pair.clone(), layer: *layer, from: *from, to: None, centre };
                if let Ok(lines) = copper::lay_pair(board, &hand, None) {
                    let stroke = Stroke::new(mm(pair.width).max(1.5), pcb::solid(*layer).gamma_multiply(0.8));
                    lines.iter().for_each(|points| line(points, stroke));
                }
            }
            Some(Draft::Plane(corners)) => {
                let mut corners = corners.clone();
                corners.push(self.snap(pointer));
                line(&corners, mark);
                handle(corners[0]);
            }
            None if self.tool == Tool::Text => {
                let half = mm(self.size / 2.0).max(4.0);
                let here = at(self.snap(pointer));
                painter.line_segment([here - egui::vec2(0.0, half), here + egui::vec2(0.0, half)], mark);
            }
            None => {}
        }
    }
}

/// The nets of the board, as the code calls them: those it names first.
fn nets(workbench: &Workbench, board: &Board) -> Vec<String> {
    let named = board.nets.iter().filter(|net| net.index != 0);
    let mut nets: Vec<String> = named.filter_map(|net| workbench.net_in_code(&net.name)).collect();
    nets.sort_by_key(|name| (name.contains('.'), name.to_lowercase()));
    nets.dedup();
    nets
}

fn net_label(workbench: &Workbench, board: &Board, net: usize) -> String {
    workbench.net_in_code(board.net_name(net)).unwrap_or_else(|| "a net".into())
}

fn size_field(size: &mut f64) -> egui::DragValue<'_> {
    egui::DragValue::new(size).range(0.3..=50.0).speed(0.05).max_decimals(2).suffix(" mm")
}

/// Whether a value was just set, and is not on its way any more.
fn settled(field: &Response) -> bool {
    field.drag_stopped() || field.lost_focus()
}

/// The text that is picked, or the name of a part.
fn text_of(board: &Board, picked: &Picked) -> Option<Text> {
    match picked {
        Picked::Text(index) => board.texts.get(*index).cloned(),
        Picked::Label(part) => board.label(board.footprint_by_reference(part)?),
        _ => None,
    }
}

/// Writes down a text, or the name of a part, as it is to be.
fn write_text(workbench: &mut Workbench, board: &Board, picked: &Picked, text: Text) -> bool {
    match picked {
        Picked::Text(index) => {
            let Some(span) = workbench.hand.texts.get(*index).copied() else { return false };
            workbench.edit_code(|code| code.replace(span, edit::text(&text)))
        }
        Picked::Label(part) => {
            let (Some(on), Some(path)) = (board.footprint_by_reference(part), workbench.paths.get(part).cloned())
            else {
                return false;
            };
            let at = minus(text.at, on.at);
            workbench.edit_code(|code| {
                code.label(&path, Some(edit::label(&path, Some((at, text.rotation, text.size)))));
            })
        }
        _ => false,
    }
}
