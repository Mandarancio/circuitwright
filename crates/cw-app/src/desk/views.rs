//! What is in an area: the controls its view has in the header, and the
//! view itself.

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use cw_pcb::Layer;
use cw_view3d::{DrawMode, Viewer};

use super::chat;
use super::command::Command;
use super::editor::{self, Highlighter};
use super::helper::Helper;
use super::icons::{self, Icon};
use super::keys::Keys;
use super::modes::Modes;
use super::shelf::{self, Look};
use crate::assistant::Assistant;
use crate::layout::View;
use crate::nav::{Click, Nav};
use crate::parts::Shelf;
use crate::shell::Shell;
use crate::workbench::{FileEntry, Workbench, file_name};
use crate::{canvas, pcb, sim, theme};

/// What an area remembers of each view it has shown, so that two areas can
/// show one board from different sides.
#[derive(Debug)]
pub struct AreaState {
    schematic: Nav,
    /// The part of the circuit on the sheet; all of it when none.
    part: Option<cw_doc::Subsheet>,
    pcb: Nav,
    /// The width, the height and the corners being chosen for the board.
    size: Option<[f64; 3]>,
    layer: Layer,
    rats: bool,
    heat: bool,
    viewer: Viewer,
    look: Look,
}

impl Default for AreaState {
    fn default() -> Self {
        Self {
            schematic: Nav::default(),
            part: None,
            pcb: Nav::default(),
            size: None,
            layer: Layer::Fcu,
            rats: true,
            heat: true,
            viewer: Viewer::default(),
            look: Look::default(),
        }
    }
}

impl AreaState {
    /// Brings everything of `view` back on screen.
    pub fn fit(&mut self, view: View) {
        match view {
            View::Schematic => self.schematic.fit(),
            View::Pcb => self.pcb.fit(),
            View::View3d => self.viewer.fit(),
            View::Parts => self.look.fit(),
            _ => {}
        }
    }
}

/// What the views draw from and act on.
pub struct Context<'a> {
    pub workbench: &'a mut Workbench,
    pub shell: Option<&'a mut Shell>,
    pub highlighter: &'a Highlighter,
    pub helper: &'a mut Helper,
    pub modes: &'a mut Modes,
    pub keys: &'a Keys,
    pub assistant: &'a mut Assistant,
    pub shelf: &'a mut Shelf,
    /// What the user asked for, done once the frame is drawn.
    pub commands: &'a mut Vec<Command>,
    /// The line of a file being named, when one is.
    pub new_file: &'a mut Option<String>,
}

/// The standard views of a board, as yaw and pitch.
const SIDES: [(&str, f32, f32); 5] = [
    ("Corner", 0.4, 0.9),
    ("Top", 0.0, 1.55),
    ("Bottom", 0.0, -1.55),
    ("Front", 0.0, 0.0),
    ("Right", std::f32::consts::FRAC_PI_2, 0.0),
];

/// The controls of `view` in its area's header.
pub fn controls(ui: &mut Ui, view: View, state: &mut AreaState, context: &mut Context) {
    let workbench = &mut *context.workbench;
    match view {
        View::Editor => {
            if let Some(path) = &workbench.open_file {
                ui.label(file_name(path));
                if workbench.dirty() {
                    icons::dot(ui, theme::ACCENT).on_hover_text(context.keys.hint(ui.ctx(), "Not saved", Command::Save));
                }
                if let Some(entry) = workbench.entry() {
                    ui.weak(format!("in {}", file_name(entry)))
                        .on_hover_text("The views show the circuit that uses this file");
                }
            }
        }
        View::Files => {
            if icons::button(ui, Icon::Add, "New file").clicked() {
                *context.new_file = Some(String::new());
            }
        }
        View::Schematic => {
            part_menu(ui, state, workbench);
            heat_toggle(ui, state, workbench);
            fit_button(ui, view, state);
        }
        View::Pcb => {
            let layers = match &workbench.pcb.board {
                Some(board) => board.copper(),
                None => Layer::stack(2),
            };
            // The board may have lost the one that was chosen.
            if !layers.contains(&state.layer) {
                state.layer = Layer::Fcu;
            }
            for layer in layers {
                if ui.selectable_label(state.layer == layer, pcb::layer_label(layer)).clicked() {
                    state.layer = layer;
                }
            }
            if workbench.pcb.file.is_none() && workbench.document.is_some() {
                shape_menu(ui, state, workbench);
                let unwritten = workbench.pcb.board.as_ref().and_then(cw_build::shape::unwritten);
                if let Some(change) = unwritten
                    && ui
                        .button("Write outline")
                        .on_hover_text(
                            "The code gives no size: this edge is drawn around the parts, and moves with them. Write it into the code.",
                        )
                        .clicked()
                {
                    workbench.shape_board(&change);
                }
            }
            ui.toggle_value(&mut state.rats, "Ratsnest")
                .on_hover_text("Show the connections not routed yet");
            if workbench.routing() {
                ui.spinner();
                ui.weak("Routing");
            } else if workbench.pcb.file.is_none()
                && workbench.pcb.board.is_some()
                && ui
                    .button("Reroute")
                    .on_hover_text("Find all tracks anew. An edit only changes those it has to.")
                    .clicked()
            {
                workbench.route_anew();
            }
            heat_toggle(ui, state, workbench);
            fit_button(ui, view, state);
            if let Some(file) = workbench.pcb.file.as_deref().map(file_name) {
                back_to_code(ui, &file, workbench);
            }
        }
        View::View3d => {
            ui.menu_button("View", |ui| {
                for (name, yaw, pitch) in SIDES {
                    if ui.button(name).clicked() {
                        state.viewer.look_from(yaw, pitch);
                        ui.close();
                    }
                }
            });
            let mut wireframe = state.viewer.mode == DrawMode::Wireframe;
            if ui.toggle_value(&mut wireframe, "Wireframe").changed() {
                state.viewer.mode =
                    if wireframe { DrawMode::Wireframe } else { DrawMode::Shaded };
            }
            fit_button(ui, view, state);
            if let Some(file) = workbench.view3d.file().map(str::to_owned)
                && ui.button("Show board").on_hover_text(format!("Close {file}")).clicked() {
                    workbench.view3d.board_changed();
                }
        }
        View::Plots | View::Thermal | View::Tests => {
            if workbench.sim.running() {
                ui.spinner();
            } else if ui.button("Run").on_hover_text(context.keys.hint(ui.ctx(), "Run simulation and tests", Command::Simulate)).clicked() {
                context.commands.push(Command::Simulate);
            }
            if workbench.sim.ran && workbench.sim.outdated {
                ui.colored_label(theme::WARN, "Older than the code");
            }
        }
        View::Assistant => chat::controls(ui, context.assistant),
        View::Parts => shelf::controls(ui, context.shelf),
        View::Problems | View::Sheet => {}
    }
}

/// Chooses the size of the board, a standard one or a case for it, and its
/// mounting holes. It writes them into the code.
fn shape_menu(ui: &mut Ui, state: &mut AreaState, workbench: &mut Workbench) {
    use cw_build::shape::Change;
    let body = workbench.pcb.board.as_ref().and_then(cw_pcb::body);
    let now = body.map(|(min, max)| [max[0] - min[0], max[1] - min[1]].map(|side| (side * 100.0).round() / 100.0));
    let mut change = None;
    let menu = ui.menu_button("Size", |ui| {
        if let Some([width, height]) = now {
            ui.weak(format!("Now {width} x {height} mm"));
        }
        for group in cw_pcb::format::Group::ALL {
            ui.menu_button(group.title(), |ui| {
                for format in cw_pcb::FORMATS.iter().filter(|format| format.group == group) {
                    let [width, height] = format.size;
                    let hint = format!("{width} x {height} mm. Held by: {}", format.mount);
                    if ui.button(format.title).on_hover_text(hint).clicked() {
                        change = Some(Change::Format(format.name.into()));
                        ui.close();
                    }
                }
            });
        }
        ui.menu_button("Mounting holes", |ui| {
            for (screw, size) in cw_pcb::format::SCREWS {
                let name = format!("{} in each corner", screw.to_uppercase());
                if ui.button(name).on_hover_text(format!("Holes of {size} mm")).clicked() {
                    change = Some(Change::Holes(Some(screw.into())));
                    ui.close();
                }
            }
            if ui.button("None in the corners").clicked() {
                change = Some(Change::Holes(None));
                ui.close();
            }
        });
        ui.separator();
        let [width, height] = now.unwrap_or([50.0, 50.0]);
        let size = state.size.get_or_insert_with(|| {
            let corner = workbench.document.as_ref().map_or(0.0, cw_build::shape::corner);
            [width, height, corner]
        });
        for (name, value) in ["Width", "Height", "Corners"].into_iter().zip(&mut *size) {
            ui.horizontal(|ui| {
                let range = if name == "Corners" { 0.0..=50.0 } else { 5.0..=600.0 };
                let field = egui::DragValue::new(value).range(range).speed(0.5).max_decimals(2);
                ui.add(field.suffix(" mm"));
                ui.label(name);
            });
        }
        if ui.button("Use this size").clicked() {
            // Where it is now, for the parts stay where they are.
            let at = match workbench.pcb.board.as_ref().and_then(cw_build::shape::unwritten) {
                Some(Change::Size { at, .. }) => at,
                _ => body.map_or([0.0; 2], |body| body.0),
            };
            change = Some(Change::Size { size: [size[0], size[1]], at, corner: size[2] });
            ui.close();
        }
    });
    menu.response.on_hover_text("The size of the board, standard ones and cases, and mounting holes");
    if menu.inner.is_none() {
        // The next time it begins with the size there is then.
        state.size = None;
    }
    if let Some(change) = change {
        workbench.shape_board(&change);
        state.pcb.fit();
    }
}

/// Chooses what of the circuit the sheet shows: all of it, what a file
/// places, or a circuit in use.
fn part_menu(ui: &mut Ui, state: &mut AreaState, workbench: &Workbench) {
    let sections = &workbench.sections;
    let shown = state.part.as_ref().and_then(|part| sections.iter().position(|s| s.part == *part));
    // A single file without circuits has nothing to choose from.
    if sections.len() < 2 {
        state.part = None;
        return;
    }
    const WHOLE: &str = "Whole circuit";
    let mut wanted = shown;
    // Up to what the part is in.
    if let Some(at) = shown
        && ui.button("Up").on_hover_text("Show what this is a part of").clicked()
    {
        wanted = (0..at).rev().find(|above| sections[*above].depth < sections[at].depth);
    }
    let name = shown.map_or(WHOLE.into(), |at| workbench.section_name(&sections[at]));
    egui::ComboBox::from_id_salt(ui.id().with("part of the circuit"))
        .selected_text(name)
        .height(480.0)
        .show_ui(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            ui.selectable_value(&mut wanted, None, WHOLE);
            for (at, section) in sections.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(14.0 * section.depth as f32);
                    ui.selectable_value(&mut wanted, Some(at), workbench.section_name(section));
                    let count = section.parts.len();
                    ui.weak(if count == 1 { "1 part".into() } else { format!("{count} parts") });
                });
            }
        });
    let part = wanted.map(|at| sections[at].part.clone());
    if part != state.part {
        state.part = part;
        state.schematic.fit();
    }
}

fn fit_button(ui: &mut Ui, view: View, state: &mut AreaState) {
    if ui.button("Fit").on_hover_text("Show everything (double click beside the parts)").clicked() {
        state.fit(view);
    }
}

fn heat_toggle(ui: &mut Ui, state: &mut AreaState, workbench: &Workbench) {
    if workbench.sim.thermal.is_some() {
        ui.toggle_value(&mut state.heat, "Heat")
            .on_hover_text("Tint the parts by their temperature");
    }
}

fn back_to_code(ui: &mut Ui, file: &str, workbench: &mut Workbench) {
    ui.separator();
    ui.label(file);
    if icons::button(ui, Icon::Close, "Close this file and show the board of the code").clicked() {
        workbench.close_board_file();
    }
}

/// Draws `view` over all of `ui`.
pub fn body(ui: &mut Ui, view: View, state: &mut AreaState, context: &mut Context) {
    let rect = ui.max_rect();
    match view {
        View::Editor if context.workbench.open_file.is_none() => {
            ui.painter().rect_filled(rect, 0.0, theme::CANVAS);
            empty(ui, rect, "No file open", &context.keys.hint(ui.ctx(), "Open one from Files, or make a new one", Command::NewFile));
        }
        View::Editor => {
            let Context { workbench, highlighter, helper, modes, commands, .. } = context;
            editor::show(ui, workbench, highlighter, helper, modes, commands)
        },
        View::Schematic => schematic(ui, rect, state, context.workbench, context.commands),
        View::Pcb => board(ui, rect, state, context.workbench, context.commands),
        View::View3d => model(ui, rect, state, context.workbench, context.commands),
        View::Sheet => match &mut context.shell {
            Some(shell) => crate::view::ui_inside(shell, ui),
            None => empty(ui, rect, "No KiCad project", "Open a .kicad_pro to edit its sheet"),
        },
        View::Files => padded(ui, |ui| files(ui, context)),
        View::Problems => padded(ui, |ui| problems(ui, context.workbench)),
        View::Assistant => {
            chat::show(ui, context.assistant, context.workbench, context.highlighter);
        }
        View::Parts => shelf::show(ui, context.shelf, &mut state.look, context.workbench),
        View::Plots | View::Thermal | View::Tests => results(ui, rect, view, context),
    }
}

/// Runs `add` in a scrolling body with room around it.
fn padded(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6));
    frame.show(ui, |ui| egui::ScrollArea::both().auto_shrink(false).show(ui, add));
}

/// What an area says when it has nothing to show, and what to do about it.
fn empty(ui: &Ui, rect: Rect, title: &str, hint: &str) {
    let painter = ui.painter().with_clip_rect(rect);
    let centre = rect.center();
    let title_font = FontId::proportional(16.0);
    painter.text(centre - vec2(0.0, 4.0), Align2::CENTER_BOTTOM, title, title_font, theme::TEXT);
    let hint = painter.layout(
        hint.into(),
        FontId::proportional(13.0),
        theme::FAINT,
        (rect.width() - 24.0).max(60.0),
    );
    painter.galley(centre + vec2(-hint.size().x / 2.0, 4.0), hint, theme::FAINT);
}

/// A word over a drawing, in its corner.
fn note(ui: &Ui, rect: Rect, text: &str, colour: Color32) {
    let painter = ui.painter().with_clip_rect(rect);
    let galley = painter.layout(
        text.into(),
        FontId::proportional(12.0),
        colour,
        (rect.width() - 36.0).max(40.0),
    );
    let at = rect.min + vec2(18.0, 12.0);
    let plate = Rect::from_min_size(at, galley.size()).expand2(vec2(8.0, 4.0));
    painter.rect_filled(plate, 4.0, theme::HEADER.gamma_multiply(0.92));
    painter.galley(at, galley, colour);
}

const OLDER: &str = "Showing the last version without problems";

fn schematic(
    ui: &mut Ui,
    rect: Rect,
    state: &mut AreaState,
    workbench: &mut Workbench,
    commands: &mut Vec<Command>,
) {
    let (Some(schematic), Some(_)) = (&workbench.schematic, &workbench.drawing) else {
        ui.painter().rect_filled(rect, 0.0, theme::CANVAS);
        if workbench.outdated() {
            empty(ui, rect, "Nothing to draw yet", "Fix the problems in the code");
        } else {
            empty(ui, rect, "No schematic", "Open an .ecl file from Files");
        }
        return;
    };
    if schematic.items.is_empty() {
        ui.painter().rect_filled(rect, 0.0, theme::CANVAS);
        empty(ui, rect, "An empty circuit", "Add a part in the code, such as  R1 = res \"10k\"");
        return;
    }
    if let Some(sheet) = state.part.clone().and_then(|part| workbench.sheet(&part)) {
        let scene = canvas::Scene {
            schematic: &sheet.schematic,
            drawing: &sheet.drawing,
            thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
            lit: &workbench.lit_on(&sheet),
            clickable: true,
        };
        if let Some(Click { on, twice }) = canvas::show(ui, rect, &scene, &mut state.schematic) {
            match on.and_then(|uuid| sheet.net_of(&uuid)) {
                Some(net) => workbench.select_net(net),
                None => {
                    let on = on.and_then(|uuid| sheet.reference_of(&uuid));
                    pick(workbench, Click { on, twice }, commands);
                }
            }
        }
        if workbench.outdated() {
            note(ui, rect, OLDER, theme::WARN);
        }
        return;
    }
    let (Some(schematic), Some(drawing)) = (&workbench.schematic, &workbench.drawing) else { return };
    let scene = canvas::Scene {
        schematic,
        drawing,
        thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
        lit: workbench.lit(),
        clickable: true,
    };
    let clicked = canvas::show(ui, rect, &scene, &mut state.schematic);
    if let Some(Click { on, twice }) = clicked {
        match on.and_then(|uuid| workbench.net_of(&uuid)) {
            Some(net) => workbench.select_net(net),
            None => {
                let on = on.and_then(|uuid| workbench.reference_of(&uuid));
                pick(workbench, Click { on, twice }, commands);
            }
        }
    }
    if workbench.outdated() {
        note(ui, rect, OLDER, theme::WARN);
    }
}

/// A click on a part shows its code, a double click goes there to write.
fn pick(workbench: &mut Workbench, click: Click<String>, commands: &mut Vec<Command>) {
    match click.on {
        Some(part) if click.twice => {
            if workbench.edit(&part) {
                commands.push(Command::Show(View::Editor));
            }
        }
        on => workbench.select(on),
    }
}

fn board(
    ui: &mut Ui,
    rect: Rect,
    state: &mut AreaState,
    workbench: &mut Workbench,
    commands: &mut Vec<Command>,
) {
    let Some(board) = &workbench.pcb.board else {
        ui.painter().rect_filled(rect, 0.0, theme::CANVAS);
        match &workbench.pcb.load_error {
            Some(error) => empty(ui, rect, "The board did not load", error),
            None => empty(
                ui,
                rect,
                "No board",
                "Add a board block to the code, or open a .kicad_pcb from Files",
            ),
        }
        return;
    };
    let scene = pcb::Scene {
        clickable: true,
        board,
        layer: state.layer,
        rats: if state.rats { &workbench.pcb.rats } else { &[] },
        thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
        lit: workbench.lit(),
        body: workbench.pcb.file.is_none(),
    };
    if let Some(click) = pcb::show(ui, rect, &scene, &mut state.pcb) {
        pick(workbench, click, commands);
    }
    if workbench.outdated() && workbench.pcb.file.is_none() {
        note(ui, rect, OLDER, theme::WARN);
    }
}

fn model(
    ui: &mut Ui,
    rect: Rect,
    state: &mut AreaState,
    workbench: &mut Workbench,
    commands: &mut Vec<Command>,
) {
    let mut click = None;
    let view3d = &workbench.view3d;
    match view3d.model() {
        Some(model) => {
            state.viewer.set_model(model);
            let board = workbench.pcb.board.as_ref().filter(|_| view3d.file().is_none());
            state.viewer.point_out(workbench.lit().in_3d(board, view3d.copper()));
            let is_part = |name: &str| {
                board.is_some_and(|board| board.footprints.iter().any(|f| f.reference == name))
            };
            let clicked = state.viewer.show(ui, rect, &is_part);
            let ours = board.is_some();
            if let Some(error) = view3d.error() {
                note(ui, rect, error, theme::BAD);
            }
            click = clicked.filter(|_| ours);
        }
        None => {
            ui.painter().rect_filled(rect, 0.0, theme::CANVAS);
            match view3d.error() {
                _ if view3d.updating() && workbench.pcb.board.is_some() => {
                    empty(ui, rect, "Building the 3D model", "This takes a second or two, and longer for detailed parts");
                }
                Some(error) => empty(ui, rect, "No 3D model", error),
                None => empty(ui, rect, "No board", "The 3D model follows the board"),
            }
        }
    }
    if view3d.updating() && workbench.pcb.board.is_some() {
        let size = vec2(16.0, 16.0);
        let at = Rect::from_min_size(pos2(rect.right() - 26.0, rect.top() + 10.0), size);
        egui::Spinner::new().size(16.0).paint_at(ui, at);
    }
    if let Some((on, twice)) = click {
        pick(workbench, Click { on, twice }, commands);
    }
}

fn results(ui: &mut Ui, rect: Rect, view: View, context: &mut Context) {
    let workbench = &mut *context.workbench;
    if !workbench.sim.ran {
        let title = if workbench.sim.running() { "Running" } else { "Not run yet" };
        let hint = "Press Run to run the simulation and the tests";
        let hint = context.keys.hint(ui.ctx(), hint, Command::Simulate);
        empty(ui, rect, title, &hint);
        return;
    }
    let mut picked = None;
    let mut test = None;
    padded(ui, |ui| {
        if let Some(error) = &workbench.sim.error {
            ui.colored_label(theme::BAD, error);
            ui.add_space(4.0);
        }
        if !workbench.sim.skipped.is_empty() {
            let parts = workbench.sim.skipped.join(", ");
            ui.colored_label(theme::WARN, format!("Left out, having no model: {parts}"));
            ui.add_space(4.0);
        }
        match view {
            View::Plots => match &workbench.sim.plot {
                Some(plot) if !plot.series.is_empty() => {
                    sim::plot_ui(ui, plot, &mut workbench.sim.cursor);
                }
                Some(_) => {}
                None => {
                    ui.weak("The code has no simulate block, so there is nothing to plot.");
                }
            },
            View::Thermal => {
                if let Some(report) = &workbench.sim.thermal {
                    picked = sim::thermal_ui(ui, report, workbench.selected.as_deref());
                }
            }
            _ if workbench.sim.outcomes.is_empty() => {
                ui.weak("The code has no test blocks.");
            }
            _ => test = sim::tests_ui(ui, &workbench.sim.outcomes),
        }
    });
    if picked.is_some() {
        workbench.select(picked);
    }
    if test.is_some_and(|test| workbench.go_to_test(test)) {
        context.commands.push(Command::Show(View::Editor));
    }
}

fn problems(ui: &mut Ui, workbench: &mut Workbench) {
    if workbench.diagnostics.is_empty() && workbench.pcb.violations.is_empty() {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
            let icon = Icon::View(View::Tests);
            icons::paint(ui.painter(), rect.center(), 11.0, icon, theme::GOOD);
            ui.weak("No problems");
        });
        return;
    }
    let mut goal = None;
    for problem in workbench.sorted_diagnostics() {
        let colour = match problem.severity {
            cw_lang::Severity::Error => theme::BAD,
            cw_lang::Severity::Warning => theme::WARN,
        };
        let (file, line, column) = workbench.place(problem.span);
        ui.horizontal(|ui| {
            icons::dot(ui, colour);
            if !workbench.is_here(problem.span) {
                ui.weak(file);
            }
            ui.monospace(RichText::new(format!("{line}:{column}")).color(theme::FAINT));
            if ui.selectable_label(false, &problem.message).clicked() {
                goal = Some(problem.span);
            }
        });
    }
    for violation in &workbench.pcb.violations {
        ui.horizontal(|ui| {
            icons::dot(ui, theme::WARN);
            ui.weak("Board");
            ui.label(violation);
        });
    }
    if let Some(span) = goal {
        workbench.go_to(span);
    }
}

fn files(ui: &mut Ui, context: &mut Context) {
    if let Some(name) = context.new_file {
        let field = egui::TextEdit::singleline(name).hint_text("name.ecl");
        let response = ui.add(field.desired_width(160.0));
        if response.lost_focus() {
            let name = context.new_file.take().unwrap_or_default();
            if ui.input(|input| input.key_pressed(egui::Key::Enter)) && !name.is_empty() {
                context.workbench.create_file(&name);
            }
        } else {
            response.request_focus();
        }
    }
    let tree = std::mem::take(&mut context.workbench.tree);
    let mut open = None;
    for entry in &tree {
        file_entry(ui, entry, context.workbench, &mut open);
    }
    if tree.is_empty() {
        ui.weak("No files yet");
    }
    // Opening may read the tree again, which then is the one to keep.
    context.workbench.tree = tree;
    if let Some(path) = open {
        open_file(context.workbench, path, context.shell.is_some(), context.commands);
    }
}

/// Opens a file in the view that is for it. `sheet` tells whether there is
/// an editor for the project's KiCad sheet.
pub fn open_file(
    workbench: &mut Workbench,
    path: std::path::PathBuf,
    sheet: bool,
    commands: &mut Vec<Command>,
) {
    let view = match path.extension().and_then(|e| e.to_str()) {
        Some("kicad_pcb") => View::Pcb,
        Some("glb") => View::View3d,
        _ => View::Editor,
    };
    // The project's own sheet has an editor better than its text.
    let is_sheet = path.extension().is_some_and(|extension| extension == "kicad_sch")
        && path.with_extension("kicad_pro").exists();
    if is_sheet && sheet {
        commands.push(Command::Show(View::Sheet));
    } else {
        workbench.resume(path);
        commands.push(Command::Show(view));
    }
}

fn file_entry(
    ui: &mut Ui,
    entry: &FileEntry,
    workbench: &Workbench,
    open: &mut Option<std::path::PathBuf>,
) {
    let name = file_name(&entry.path);
    if entry.is_dir {
        ui.collapsing(name, |ui| {
            for child in &entry.children {
                file_entry(ui, child, workbench, open);
            }
        });
        return;
    }
    let shown = [&workbench.open_file, &workbench.pcb.file]
        .into_iter()
        .any(|file| file.as_ref() == Some(&entry.path));
    ui.horizontal(|ui| {
        if ui.selectable_label(shown, name).clicked() {
            *open = Some(entry.path.clone());
        }
        if workbench.is_dirty(&entry.path) {
            icons::dot(ui, theme::ACCENT).on_hover_text("Not saved");
        }
    });
}
