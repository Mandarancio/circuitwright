//! What is in an area: the controls its view has in the header, and the
//! view itself.

use std::collections::BTreeSet;

use eframe::egui::{self, Align2, Color32, FontId, Rect, RichText, Ui, pos2, vec2};
use cw_core::geometry::Point;
use cw_build::program::{Kind, Takes};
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
use crate::edit::sheet::Shown;
use crate::edit::{BoardEdit, SheetEdit};
use crate::layout::View;
use crate::nav::{Click, Nav};
use crate::parts::Shelf;
use crate::shell::Shell;
use crate::workbench::{FileEntry, Workbench, file_name};
use crate::{canvas, live, pcb, sim, theme};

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
    /// The stackup in the fields of its menu, while that is open.
    stackup: Option<cw_pcb::Stackup>,
    /// The user's own stackups, while the menu is open, and the name for one
    /// to keep.
    own_stackups: Option<Vec<cw_doc::stackups::Custom>>,
    stackup_name: String,
    /// Why the last could not be kept.
    stackup_error: Option<String>,
    layer: Layer,
    rats: bool,
    heat: bool,
    viewer: Viewer,
    look: Look,
    /// How far the schematic, the PCB and the 3D view follow what is picked.
    follows: [Follow; 3],
    pub(super) sheet_edit: SheetEdit,
    pub(super) board_edit: BoardEdit,
}

/// How much of a sheet is to be seen around a part, in millimetres each way,
/// for a capacitor to come with what it is connected to.
const SHEET_ROOM: f64 = 70.0;
/// How much of a board is.
const BOARD_ROOM: f64 = 15.0;

/// How far a view follows the parts that the user picks.
#[derive(Debug, Clone, Copy, Default)]
struct Follow {
    /// The number of the pick it went to last; see [`Workbench::aim`].
    seen: u64,
    /// Until when it keeps still, in seconds.
    still: f64,
}

impl Follow {
    /// Whether the view is to set out for the parts picked as number `aim`.
    fn sets_out(&mut self, ui: &Ui, aim: u64) -> bool {
        let wait = self.still - ui.input(|input| input.time);
        if self.seen != aim && wait > 0.0 {
            ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(wait));
            return false;
        }
        std::mem::replace(&mut self.seen, aim) != aim
    }

    /// After a click in the view itself: the second of a double click is to
    /// find the part where the first did.
    fn clicked(&mut self, ui: &Ui) {
        let twice = ui.ctx().options(|options| options.input_options.max_double_click_delay);
        self.still = ui.input(|input| input.time) + twice + 0.05;
    }
}

impl Default for AreaState {
    fn default() -> Self {
        Self {
            schematic: Nav::default(),
            part: None,
            pcb: Nav::default(),
            size: None,
            stackup: None,
            own_stackups: None,
            stackup_name: String::new(),
            stackup_error: None,
            layer: Layer::Fcu,
            rats: true,
            heat: true,
            viewer: Viewer::default(),
            look: Look::default(),
            follows: Default::default(),
            sheet_edit: SheetEdit::default(),
            board_edit: BoardEdit::default(),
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

#[cfg(test)]
impl AreaState {
    /// Where a place of the sheet or of the board is on the screen.
    pub fn on_screen(&self, view: View, at: [f64; 2]) -> egui::Pos2 {
        let nav = if view == View::Pcb { &self.pcb } else { &self.schematic };
        nav.to_screen(nav.seen.unwrap(), at)
    }

    /// Where a part that glows or can be pressed is on the screen, in the 3D
    /// view.
    #[cfg(test)]
    pub fn in_3d(&self, part: &str) -> Option<egui::Pos2> {
        self.viewer.place_of(part)
    }

    /// The middle and the scale of the schematic and of the PCB, and the
    /// camera's target.
    pub fn looks(&self) -> [[f64; 3]; 3] {
        let flat = |nav: &Nav| {
            let centre = nav.viewport().centre();
            [centre.x.0, centre.y.0, f64::from(nav.scale())]
        };
        let target = self.viewer.camera.target;
        [flat(&self.schematic), flat(&self.pcb), target.to_array().map(f64::from)]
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
    /// Whether the drawings move to the part that is picked.
    pub follow: bool,
    /// Whether they also zoom.
    pub zoom: bool,
    /// Whether connections without a track are errors.
    pub strict: bool,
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
            edit_toggle(ui, &mut state.sheet_edit.on, workbench.schematic.is_some() && workbench.document.is_some());
            part_menu(ui, state, workbench);
            heat_toggle(ui, state, workbench);
            fit_button(ui, view, state);
        }
        View::Pcb => {
            let of_code = workbench.pcb.file.is_none() && workbench.document.is_some();
            edit_toggle(ui, &mut state.board_edit.on, of_code && workbench.pcb.board.is_some());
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
                stackup_menu(ui, state, workbench);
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
            help(ui, workbench.view3d.error(), &mut workbench.wants_setup);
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
            if !workbench.sim.troubles.is_empty() && view == View::Tests {
                ui.colored_label(theme::WARN, "Firmware and board disagree").on_hover_text(workbench.sim.troubles.join("\n"));
            }
            if workbench.sim.ran && workbench.sim.outdated {
                ui.colored_label(theme::WARN, "Older than the code");
            }
            help(ui, workbench.sim.error.as_deref(), &mut workbench.wants_setup);
        }
        View::Live => {
            let on = workbench.live.is_on();
            if workbench.has_programs() || on {
                let (word, hint) = if on { ("Stop", "Stop the programs") } else { ("Start", "Run the programs on the circuit") };
                if ui.button(word).on_hover_text(context.keys.hint(ui.ctx(), hint, Command::RunLive)).clicked() {
                    context.commands.push(Command::RunLive);
                }
                crate::live::controls(ui, &mut workbench.live);
            }
            if workbench.live.is_building() {
                ui.spinner();
                ui.weak("Building the firmware…");
            } else if !workbench.recipes.is_empty() {
                let folders: Vec<String> = workbench.recipes.iter().map(|recipe| recipe.source.display().to_string()).collect();
                let hint = format!("Builds the firmware with CMake, by the CMakeLists.txt in {}. What runs takes up the new program", folders.join(" and "));
                if ui.button("Build").on_hover_text(context.keys.hint(ui.ctx(), &hint, Command::BuildFirmware)).clicked() {
                    context.commands.push(Command::BuildFirmware);
                }
            }
            if workbench.live.timing.runs() {
                ui.spinner();
                ui.weak("Checking the timing…");
            } else if workbench.has_designs() {
                let hint = "Finds the fastest clock of the FPGA's design and how much of the chip it takes, with Yosys and nextpnr";
                if ui.button("Timing").on_hover_text(context.keys.hint(ui.ctx(), hint, Command::CheckTiming)).clicked() {
                    context.commands.push(Command::CheckTiming);
                }
            }
            if !workbench.chips.is_empty() && workbench.kind == Kind::Mixed {
                ui.menu_button("Programs", |ui| programs(ui, workbench)).response.on_hover_text("Which chips have a program");
            }
        }
        View::Assistant => chat::controls(ui, context.assistant),
        View::Parts => shelf::controls(ui, context.shelf),
        View::Problems => {
            let hint = "Has KiCad check the design by its electrical and design rules. It needs KiCad 10";
            let running = workbench.kicad.running();
            if running.is_some() || workbench.kicad.waiting {
                ui.spinner();
                ui.weak(match running {
                    Some(seconds) => format!("KiCad is checking… {seconds} s"),
                    None => "KiCad checks once the board is routed".into(),
                });
            } else if ui.button("Check with KiCad").on_hover_text(context.keys.hint(ui.ctx(), hint, Command::CheckKicad)).clicked() {
                context.commands.push(Command::CheckKicad);
            }
            if ui.button("Settings").on_hover_text("What counts as an error, and the project's KiCad rules").clicked() {
                context.commands.push(Command::CheckSettings);
            }
            let why = workbench.kicad.said.as_ref().and_then(|said| said.as_ref().err()).cloned();
            help(ui, why.as_deref(), &mut workbench.wants_setup);
        }
        View::Sheet => {}
    }
}

/// Where a missing program stops something, the way to its guide.
fn help(ui: &mut Ui, why: Option<&str>, wanted: &mut Option<&'static str>) {
    if let Some(goal) = why.and_then(cw_core::tools::goal_of)
        && ui.button(RichText::new("Set it up…").color(theme::WARN)).on_hover_text("A program is missing for this: the guide installs it").clicked()
    {
        *wanted = Some(goal);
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

/// Chooses what the board is made of, a maker's stackup or one of its own,
/// and tells the widths that follow from it.
fn stackup_menu(ui: &mut Ui, state: &mut AreaState, workbench: &mut Workbench) {
    let Some(board) = &workbench.pcb.board else { return };
    let said = board.stackup.is_some();
    let now = board.stack();
    let copper = board.copper();
    let mut chosen = None;
    let menu = ui.menu_button("Stackup", |ui| {
        ui.set_min_width(260.0);
        let customs = state.own_stackups.get_or_insert_with(|| cw_doc::stackups::all(Some(&workbench.root)));
        let title = |name: &str| {
            let own = customs.iter().find(|own| own.name == name).and_then(|own| own.read.as_ref().ok());
            let known = || cw_pcb::stackup::known(name).map(|known| known.title.to_string());
            own.map(|own| own.0.clone()).or_else(known)
        };
        ui.weak(match &now {
            Some(now) if !said => format!("The code says none. Usual is {}", now.name),
            Some(now) => title(&now.name).unwrap_or("One of its own".into()),
            None => "The code says none".into(),
        });
        for (project, heading) in [(true, "Of this project"), (false, "Yours")] {
            let mut own = customs.iter().filter(|own| own.project == project).peekable();
            if own.peek().is_none() {
                continue;
            }
            ui.menu_button(heading, |ui| {
                for own in own {
                    let on = said && now.as_ref().is_some_and(|now| now.name == own.name);
                    match &own.read {
                        Ok((title, stackup)) => {
                            let text = format!("{title} ({} layers)", stackup.copper.len());
                            let path = own.path.display().to_string();
                            if ui.selectable_label(on, text).on_hover_text(path).clicked() {
                                chosen = Some(stackup.clone());
                                ui.close();
                            }
                        }
                        Err(why) => {
                            let bad = ui.add_enabled(false, egui::Button::new(&own.name));
                            bad.on_disabled_hover_text(format!("{}: {why}", own.path.display()));
                        }
                    }
                }
            });
        }
        for layers in [2, 4, 6] {
            ui.menu_button(format!("{layers} layers"), |ui| {
                for known in cw_pcb::STACKUPS.iter().filter(|known| known.layers() == layers) {
                    let on = said && now.as_ref().is_some_and(|now| now.name == known.name);
                    if ui.selectable_label(on, known.title).on_hover_text(known.name).clicked() {
                        chosen = Some(known.stackup());
                        ui.close();
                    }
                }
            });
        }
        if let Some(now) = &now {
            ui.separator();
            let own = state.stackup.get_or_insert_with(|| now.clone());
            sheets(ui, own, &copper);
            let other = own.copper != now.copper || own.between != now.between;
            let hint = "Write these sheets into the code";
            if ui.add_enabled(other, egui::Button::new("Use these")).on_hover_text(hint).clicked() {
                chosen = Some(cw_pcb::Stackup { name: String::new(), ..own.clone() });
                ui.close();
            }
            ui.separator();
            ui.label("Keep these under a name");
            let name = egui::TextEdit::singleline(&mut state.stackup_name).hint_text("house_4");
            ui.add(name.desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                let named = !state.stackup_name.trim().is_empty();
                let project = ui.add_enabled(named, egui::Button::new("For this project"));
                let project = project.on_hover_text("Writes a file to the project's folder `stackups`");
                let user = ui.add_enabled(named, egui::Button::new("For all projects"));
                let user = user.on_hover_text("Writes a file to your configuration, for every project");
                let folder = if project.clicked() {
                    Some(workbench.root.join(cw_lang::stackups::FOLDER))
                } else if user.clicked() {
                    cw_lang::stackups::user_folder()
                } else {
                    None
                };
                let Some(folder) = folder else { return };
                match cw_doc::stackups::save(own, &state.stackup_name, &folder) {
                    Ok(stackup) => {
                        chosen = Some(stackup);
                        state.stackup_name.clear();
                        ui.close();
                    }
                    Err(why) => state.stackup_error = Some(why),
                }
            });
            if let Some(why) = &state.stackup_error {
                ui.colored_label(theme::BAD, why);
            }
        }
        if !workbench.impedances.is_empty() {
            ui.separator();
        }
        for one in &workbench.impedances {
            let Some((layer, width, gap, _)) = one.on.first() else { continue };
            let gap = gap.map_or(String::new(), |gap| format!(", {gap:.3} mm apart"));
            let on = cw_build::edit::layer(*layer);
            ui.label(format!("{}: {} ohm", one.nets.join(", "), one.ohms));
            ui.weak(format!("{width:.3} mm wide{gap} on {on}"));
        }
    });
    menu.response.on_hover_text("What the board is made of, which gives the widths for an impedance");
    if menu.inner.is_none() {
        (state.stackup, state.own_stackups, state.stackup_error) = (None, None, None);
    }
    if let Some(stackup) = chosen {
        workbench.edit_code(|code| code.stackup(&stackup));
    }
}

/// The sheets of a stackup, with fields for their thicknesses.
fn sheets(ui: &mut Ui, stackup: &mut cw_pcb::Stackup, copper: &[Layer]) {
    egui::Grid::new("sheets").num_columns(3).show(ui, |ui| {
        for index in 0..stackup.copper.len() {
            ui.label(copper.get(index).map_or(String::new(), |layer| layer.name().to_string()));
            let mut thickness = stackup.copper[index] * 1e3;
            let field = egui::DragValue::new(&mut thickness).range(5.0..=210.0).speed(0.5).max_decimals(1);
            if ui.add(field.suffix(" um")).changed() {
                stackup.copper[index] = thickness / 1e3;
            }
            ui.end_row();
            let Some(sheet) = stackup.between.get_mut(index) else { continue };
            ui.weak(if sheet.core { "core" } else { "prepreg" });
            let field = egui::DragValue::new(&mut sheet.thickness).range(0.02..=3.2).speed(0.005).max_decimals(4);
            ui.add(field.suffix(" mm"));
            let field = egui::DragValue::new(&mut sheet.er).range(1.0..=15.0).speed(0.01).max_decimals(2);
            ui.add(field.prefix("er ")).on_hover_text("The dielectric constant");
            ui.end_row();
        }
    });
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

/// Turns the tools for changing a drawing on and off.
fn edit_toggle(ui: &mut Ui, on: &mut bool, can: bool) {
    ui.add_enabled_ui(can, |ui| {
        ui.toggle_value(on, "Edit")
            .on_hover_text("Change this with the mouse. Every change is written into the code")
    });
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
    if !context.follow {
        state.schematic.stay();
        state.pcb.stay();
        state.viewer.stay();
    }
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
        View::Schematic => schematic(ui, rect, state, context),
        View::Pcb => board(ui, rect, state, context),
        View::View3d => model(ui, rect, state, context),
        View::Sheet => match &mut context.shell {
            Some(shell) => crate::view::ui_inside(shell, ui),
            None => empty(ui, rect, "No KiCad project", "Open a .kicad_pro to edit its sheet"),
        },
        View::Files => padded(ui, |ui| files(ui, context)),
        View::Problems => padded(ui, |ui| problems(ui, context.workbench, context.strict)),
        View::Assistant => {
            chat::show(ui, context.assistant, context.workbench, context.highlighter);
        }
        View::Parts => shelf::show(ui, context.shelf, &mut state.look, context.workbench),
        View::Plots | View::Thermal | View::Tests => results(ui, rect, view, context),
        View::Live => live(ui, rect, context),
    }
}

/// The firmware as it runs.
fn live(ui: &mut Ui, rect: Rect, context: &mut Context) {
    let workbench = &mut *context.workbench;
    let told = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| workbench.live.told(ui)).inner;
    workbench.wants_setup = told.or(workbench.wants_setup);
    if workbench.live.is_on() {
        let net = workbench.selected_net.clone();
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::symmetric(8, 6));
        frame.show(ui, |ui| crate::live::show(ui, &mut workbench.live, net.as_deref(), Some(&workbench.root)));
    } else if workbench.kind == Kind::Electronics && !workbench.chips.is_empty() {
        egui::Frame::NONE.inner_margin(12.0).show(ui, |ui| {
            ui.strong("Electronics only");
            ui.label("Give a chip a program, and the project has both: the program runs on this circuit, here and in the tests.");
            ui.add_space(8.0);
            programs(ui, workbench);
        });
    } else if workbench.has_programs() {
        let hint = "Start runs the program on this circuit: its lights glow, and its buttons can be pressed";
        empty(ui, rect, "Not running", &context.keys.hint(ui.ctx(), hint, Command::RunLive));
    } else {
        let hint = "Name the program of an RP2040, an RP2350 or an ATmega in the code:  firmware U1 \"build/app.elf\"";
        empty(ui, rect, "No firmware", hint);
    }
}

/// The chips that take a program, with what can be done about it.
fn programs(ui: &mut Ui, workbench: &mut Workbench) {
    for chip in workbench.chips.clone() {
        ui.horizontal(|ui| {
            ui.monospace(&chip.name);
            ui.weak(chip.family());
            let gateware = matches!(chip.takes, Takes::Gateware { .. });
            if chip.programmed {
                let hint = "Takes it out of the code. The files stay";
                if ui.button("Remove its program").on_hover_text(hint).clicked() {
                    workbench.remove_program(&chip);
                }
            } else if chip.is_supported() {
                let (word, hint) = match gateware {
                    true => ("Add a design", "A Verilog module with a port for each net, and the file of its pins when you build"),
                    false => ("Add firmware", "A program to start from, for the Pico SDK, which knows the pins by their nets"),
                };
                if ui.button(word).on_hover_text(hint).clicked() {
                    workbench.add_program(&chip, None);
                }
                let hint = if gateware { "A Verilog or VHDL file" } else { "An ELF, HEX or UF2 file" };
                if ui.button("Use a file…").on_hover_text(hint).clicked() {
                    workbench.wants_program = Some(chip);
                }
            } else {
                ui.weak("not supported yet");
            }
        });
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

/// The part of the circuit to show for all of `parts` to be on the sheet:
/// the one that is `shown` when it has them, or else the smallest that does.
/// `None` is the whole circuit.
fn sheet_with(
    sections: &[cw_doc::Section],
    shown: Option<&cw_doc::Subsheet>,
    parts: &BTreeSet<String>,
) -> Option<cw_doc::Subsheet> {
    let shown = shown?;
    let all = |section: &&cw_doc::Section| parts.iter().all(|part| section.parts.contains(part));
    let having = || sections.iter().filter(all);
    let section = having().find(|section| section.part == *shown);
    section.or_else(|| having().min_by_key(|section| section.parts.len())).map(|s| s.part.clone())
}

fn schematic(ui: &mut Ui, rect: Rect, state: &mut AreaState, context: &mut Context) {
    let Context { workbench, commands, follow, zoom, .. } = context;
    let room = zoom.then_some(SHEET_ROOM);
    let (Some(schematic), Some(drawing)) = (&workbench.schematic, &workbench.drawing) else {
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
    let editing = state.sheet_edit.on && workbench.document.is_some();
    let glow = workbench.live.glow().filter(|_| !editing);
    // What is changed by hand is not to move away from it.
    let follow = *follow && !editing;
    let (aim, parts) = workbench.aim();
    let sent = state.follows[0].sets_out(ui, aim) && follow;
    // Parts that are no longer there are on no sheet.
    if sent && !canvas::place(schematic, drawing, parts).is_empty() {
        let part = sheet_with(&workbench.sections, state.part.as_ref(), parts);
        if part != state.part {
            state.part = part;
            state.schematic.fit();
        }
    }
    // Where a button is the mouse presses that, and does not move the sheet.
    let sheet = state.part.clone().and_then(|part| workbench.sheet(&part));
    let (on, drawn) = match (&sheet, &workbench.schematic, &workbench.drawing) {
        (Some(sheet), ..) => (&sheet.schematic, &sheet.drawing),
        (None, Some(schematic), Some(drawing)) => (schematic, &**drawing),
        _ => return,
    };
    let over = glow.as_ref().and_then(|_| workbench.live.over(ui, rect, &state.schematic, on, drawn));
    state.schematic.hands = editing || over.is_some() || workbench.live.holds();
    let pressing = glow.is_some() && workbench.live.press(ui, over);
    if let Some(sheet) = sheet {
        let rect = match editing {
            true => {
                let shown = Shown { part: state.part.as_ref(), sheet: Some(&sheet) };
                state.sheet_edit.controls(ui, rect, shown, workbench)
            }
            false => rect,
        };
        // The bar may have changed it.
        let sheet = state.part.as_ref().and_then(|part| workbench.sheet(part)).unwrap_or(sheet);
        if follow {
            let place = canvas::place(&sheet.schematic, &sheet.drawing, workbench.aim().1);
            state.schematic.follow(ui, rect, (place, sheet.drawing.bounds()), sent, room);
        }
        let scene = canvas::Scene {
            schematic: &sheet.schematic,
            drawing: &sheet.drawing,
            thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
            lit: &workbench.lit_on(&sheet),
            live: glow.as_ref(),
            clickable: !editing,
        };
        let (clicked, response) = canvas::draw(ui, rect, &scene, &mut state.schematic);
        if editing {
            let shown = Shown { part: state.part.as_ref(), sheet: Some(&sheet) };
            state.sheet_edit.act(ui, rect, &response, &state.schematic, shown, workbench);
        } else if let Some(Click { on, twice }) = clicked.filter(|_| !pressing) {
            match on.and_then(|uuid| sheet.net_of(&uuid)) {
                Some(net) => workbench.select_net(net),
                None => {
                    let on = on.and_then(|uuid| sheet.reference_of(&uuid));
                    state.follows[0].clicked(ui);
                    pick(workbench, Click { on, twice }, commands);
                }
            }
        }
        if workbench.outdated() {
            note(ui, rect, OLDER, theme::WARN);
        }
        return;
    }
    let whole = Shown { part: None, sheet: None };
    let rect = match editing {
        true => state.sheet_edit.controls(ui, rect, whole, workbench),
        false => rect,
    };
    let (Some(schematic), Some(drawing)) = (&workbench.schematic, &workbench.drawing) else { return };
    if follow {
        let place = canvas::place(schematic, drawing, workbench.aim().1);
        state.schematic.follow(ui, rect, (place, drawing.bounds()), sent, room);
    }
    let scene = canvas::Scene {
        schematic,
        drawing,
        thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
        lit: workbench.lit(),
        live: glow.as_ref(),
        clickable: !editing,
    };
    let (clicked, response) = canvas::draw(ui, rect, &scene, &mut state.schematic);
    if editing {
        state.sheet_edit.act(ui, rect, &response, &state.schematic, whole, workbench);
    } else if let Some(Click { on, twice }) = clicked.filter(|_| !pressing) {
        match on.and_then(|uuid| workbench.net_of(&uuid)) {
            Some(net) => workbench.select_net(net),
            None => {
                let on = on.and_then(|uuid| workbench.reference_of(&uuid));
                state.follows[0].clicked(ui);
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

fn board(ui: &mut Ui, rect: Rect, state: &mut AreaState, context: &mut Context) {
    let Context { workbench, commands, follow, zoom, .. } = context;
    let room = zoom.then_some(BOARD_ROOM);
    let editing = state.board_edit.on && workbench.pcb.file.is_none() && workbench.document.is_some();
    state.pcb.hands = editing;
    let follow = *follow && !editing;
    let rect = match editing {
        true => state.board_edit.controls(ui, rect, state.layer, workbench),
        false => rect,
    };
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
    // While something is dragged, the board is drawn as it will be.
    let moved = editing
        .then(|| {
            let pointer = ui.input(|input| input.pointer.latest_pos())?;
            let to = state.pcb.to_document(rect, pointer);
            state.board_edit.preview(workbench, Some([to.x.0, to.y.0]))
        })
        .flatten();
    let board = moved.as_ref().unwrap_or(board);
    let scene = pcb::Scene {
        clickable: !editing,
        board,
        layer: state.layer,
        rats: if state.rats { &workbench.pcb.rats } else { &[] },
        thermal: workbench.sim.thermal.as_ref().filter(|_| state.heat),
        lit: workbench.lit(),
        body: workbench.pcb.file.is_none(),
    };
    let (aim, parts) = workbench.aim();
    let sent = state.follows[1].sets_out(ui, aim);
    if follow {
        let places = (pcb::place(board, parts), pcb::extent(&scene));
        state.pcb.follow(ui, rect, places, sent, room);
    }
    let (clicked, response) = pcb::draw(ui, rect, &scene, &mut state.pcb);
    if editing {
        let AreaState { board_edit, pcb, layer, .. } = state;
        board_edit.act(ui, rect, &response, pcb, layer, workbench);
    } else if let Some(click) = clicked {
        state.follows[1].clicked(ui);
        pick(workbench, click, commands);
    }
    if workbench.outdated() && workbench.pcb.file.is_none() {
        note(ui, rect, OLDER, theme::WARN);
    }
}

fn model(ui: &mut Ui, rect: Rect, state: &mut AreaState, context: &mut Context) {
    let Context { workbench, commands, follow, zoom, .. } = context;
    let room = zoom.then_some(BOARD_ROOM as f32);
    let mut click = None;
    let view3d = &workbench.view3d;
    match view3d.model() {
        Some(model) => {
            state.viewer.set_model(model);
            let board = workbench.pcb.board.as_ref().filter(|_| view3d.file().is_none());
            state.viewer.point_out(workbench.lit().in_3d(board, view3d.copper()));
            let (aim, parts) = workbench.aim();
            let sent = state.follows[2].sets_out(ui, aim);
            let place = board.map(|board| pcb::place(board, parts)).filter(|place| !place.is_empty());
            if let Some(place) = place.filter(|_| *follow) {
                // The model has the board's x and y, as its x and z.
                let (low, high) = view3d.copper();
                let corner = |at: Point, y| glam::vec3(at.x.0 as f32, y, at.y.0 as f32);
                let place = (corner(place.min, low), corner(place.max, high));
                state.viewer.follow(place, sent, room);
            }
            let is_part = |name: &str| {
                board.is_some_and(|board| board.footprints.iter().any(|f| f.reference == name))
            };
            // A button is pressed there as in the schematic.
            let glow = workbench.live.glow().filter(|_| board.is_some());
            state.viewer.glow(glow.as_ref().map(live::Glow::in_3d).unwrap_or_default());
            let over = glow.as_ref().and_then(|glow| {
                let part = state.viewer.under(ui, rect, |name| glow.contacts.contains_key(name))?;
                workbench.live.contact_of(part, workbench.schematic.as_ref()?)
            });
            state.viewer.hands = over.is_some() || workbench.live.holds();
            let pressing = glow.is_some() && workbench.live.press(ui, over);
            let clicked = state.viewer.show(ui, rect, &is_part).filter(|_| !pressing);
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
        state.follows[2].clicked(ui);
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
            _ => test = sim::tests_ui(ui, &workbench.sim.outcomes, &workbench.sim.test_plots),
        }
    });
    if picked.is_some() {
        workbench.select(picked);
    }
    match test {
        Some(sim::TestClick::Code(test)) if workbench.go_to_test(test) => {
            context.commands.push(Command::Show(View::Editor));
        }
        Some(sim::TestClick::Plot(outcome)) => {
            workbench.sim.shown = Some(sim::Shown { outcome, ..Default::default() });
        }
        _ => {}
    }
}

/// The rules, and the models of chips, that someone suggests for the
/// project, for the user to decide on.
fn suggested(ui: &mut Ui, workbench: &mut Workbench) {
    let mut decided = None;
    let mut goal = None;
    for (suggestion, would) in &workbench.suggested {
        ui.horizontal_wrapped(|ui| {
            icons::dot(ui, theme::FAINT);
            ui.weak("Suggested rule");
            ui.strong(&suggestion.name).on_hover_text(RichText::new(&suggestion.text).monospace());
            match &suggestion.rule {
                Ok(rule) => ui.label(format!("warns of {}", rule.about)),
                Err(error) => ui.label(format!("cannot be read: {error}")),
            };
            if suggestion.replaces {
                ui.colored_label(theme::WARN, "replaces the rule there is");
            }
            if suggestion.rule.is_ok()
                && ui.small_button("Approve").on_hover_text("Puts it in the project's folder rules").clicked()
            {
                decided = Some((suggestion.name.clone(), true));
            }
            if ui.small_button("Reject").on_hover_text("Deletes the suggestion").clicked() {
                decided = Some((suggestion.name.clone(), false));
            }
        });
        if let Ok(rule) = &suggestion.rule {
            ui.indent(&suggestion.name, |ui| {
                if !rule.why.is_empty() {
                    ui.weak(&rule.why);
                }
                for problem in would {
                    let text = format!("Would warn: {}", problem.message);
                    if ui.selectable_label(false, RichText::new(text).weak()).clicked() {
                        goal = Some(problem.span);
                    }
                }
                if would.is_empty() {
                    ui.weak("Would warn of nothing now");
                }
            });
        }
    }
    let mut model = None;
    for draft in &workbench.models {
        ui.horizontal_wrapped(|ui| {
            icons::dot(ui, theme::FAINT);
            ui.weak("Suggested model");
            ui.strong(&draft.name);
            match &draft.model {
                Ok(known) => ui.label(&known.about),
                Err(error) => ui.label(format!("cannot be read: {error}")),
            };
            if draft.replaces {
                ui.colored_label(theme::WARN, "replaces the model there is");
            }
            let hint = "Puts it in the project's folder models, and a line `behaviour` in the code for each such chip";
            if draft.model.is_ok() && ui.small_button("Approve").on_hover_text(hint).clicked() {
                model = Some((draft.name.clone(), true));
            }
            if ui.small_button("Reject").on_hover_text("Deletes the suggestion").clicked() {
                model = Some((draft.name.clone(), false));
            }
        });
        ui.indent(("model", &draft.name), |ui| {
            for check in draft.checks() {
                ui.colored_label(theme::WARN, format!("Check {check}"));
            }
            ui.collapsing("The model, with its sources", |ui| {
                ui.add(egui::Label::new(RichText::new(&draft.text).monospace()).selectable(true));
            });
        });
    }
    if let Some((name, approve)) = model {
        workbench.decide_model(&name, approve);
    }
    if !workbench.suggested.is_empty() || !workbench.models.is_empty() {
        ui.separator();
    }
    if let Some((name, approve)) = decided {
        workbench.decide(&name, approve);
    }
    if let Some(span) = goal {
        workbench.go_to(span);
    }
}

/// How KiCad's own checks went, in a line that is in view at once.
fn kicads_word(ui: &mut Ui, workbench: &Workbench) {
    if workbench.kicad.running().is_some() || workbench.kicad.waiting {
        return;
    }
    let Some(told) = workbench.kicad.told() else {
        ui.weak("KiCad has not checked this yet");
        return;
    };
    let colour = match workbench.kicad.counts() {
        Some((0, 0)) => theme::GOOD,
        Some((0, _)) => theme::WARN,
        _ => theme::BAD,
    };
    if workbench.kicad.current(&workbench.sources) {
        ui.colored_label(colour, told);
    } else {
        ui.weak(format!("{told}. The code has changed since: check again"));
    }
}

/// What KiCad's own checks find, once they are asked for. Returns where to go.
fn kicads(ui: &mut Ui, workbench: &Workbench) -> Option<cw_lang::Span> {
    let current = workbench.kicad.current(&workbench.sources);
    let Ok(report) = workbench.kicad.said.as_ref()? else { return None };
    if !report.findings.is_empty() {
        ui.add_space(6.0);
    }
    let mut goal = None;
    for finding in &report.findings {
        ui.horizontal(|ui| {
            icons::dot(ui, if finding.severity == cw_lang::Severity::Error { theme::BAD } else { theme::WARN });
            ui.weak("KiCad");
            match finding.places.first().filter(|_| current) {
                Some(place) => {
                    let (file, line, _) = workbench.place(*place);
                    ui.monospace(RichText::new(format!("{file}:{line}")).color(theme::FAINT));
                    if ui.selectable_label(false, finding.told()).clicked() {
                        goal = Some(*place);
                    }
                }
                None => _ = ui.label(finding.told()),
            }
            ui.weak(&finding.kind).on_hover_text(format!(
                "One of KiCad's rules. If this is meant, add to the line:  # allow: {}", finding.kind
            ));
        });
    }
    goal
}

fn problems(ui: &mut Ui, workbench: &mut Workbench, strict: bool) {
    kicads_word(ui, workbench);
    ui.add_space(4.0);
    own_problems(ui, workbench, strict);
    if let Some(span) = kicads(ui, workbench) {
        workbench.go_to(span);
    }
}

fn own_problems(ui: &mut Ui, workbench: &mut Workbench, strict: bool) {
    suggested(ui, workbench);
    let (open, nets) = workbench.without_track();
    let others = workbench.code_problems();
    if others.is_empty() && workbench.diagnostics.is_empty() && workbench.pcb.violations.is_empty() && open == 0 {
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
            if let Some(rule) = &problem.rule {
                ui.weak(rule).on_hover_text(format!(
                    "A rule of the linter. If this is meant, add to the line:  # allow: {rule}"
                ));
            }
        });
    }
    let mut line = None;
    for problem in &others {
        ui.horizontal(|ui| {
            icons::dot(ui, if problem.is_error { theme::BAD } else { theme::WARN });
            if workbench.open_file.as_deref() != Some(problem.path.as_path()) {
                ui.weak(crate::workbench::file_name(&problem.path));
            }
            ui.monospace(RichText::new(format!("{}:{}", problem.line, problem.column)).color(theme::FAINT));
            // Some tell much more in the lines after.
            let first = problem.message.lines().next().unwrap_or_default();
            if ui.selectable_label(false, first).on_hover_text(&problem.message).clicked() {
                line = Some(problem);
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
    if open > 0 {
        ui.horizontal(|ui| {
            icons::dot(ui, if strict { theme::BAD } else { theme::WARN });
            ui.weak("Board");
            let what = if open == 1 { "1 connection has no track".into() } else { format!("{open} connections have no track") };
            let more = if nets.len() > 6 { format!(" and {} more", nets.len() - 6) } else { String::new() };
            ui.label(format!("{what}: {}{more}", nets[..nets.len().min(6)].join(", ")));
        });
    }
    if let Some(span) = goal {
        workbench.go_to(span);
    }
    if let Some(problem) = line {
        workbench.go_to_line(&problem.path, problem.line, problem.column);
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

#[cfg(test)]
mod tests {
    use super::*;
    use cw_doc::Subsheet;

    #[test]
    fn the_sheet_shown_changes_only_for_a_part_that_is_not_on_it() {
        let section = |part, depth, parts: &[&str]| cw_doc::Section {
            part,
            name: String::new(),
            depth,
            parts: parts.iter().map(|part| part.to_string()).collect(),
        };
        let (file, usage) = (Subsheet::File, |name: &str| Subsheet::Use(name.into()));
        let sections = [
            section(file(0), 0, &["U1", "F1_R1", "F2_R1"]),
            section(usage("F1_"), 1, &["F1_R1"]),
            section(usage("F2_"), 1, &["F2_R1"]),
            section(file(1), 0, &["J1"]),
        ];
        let with = |shown: Option<Subsheet>, parts: &[&str]| {
            let parts = parts.iter().map(|part| part.to_string()).collect();
            sheet_with(&sections, shown.as_ref(), &parts)
        };
        assert_eq!(with(None, &["F1_R1"]), None);
        assert_eq!(with(Some(file(0)), &["F1_R1"]), Some(file(0)));
        assert_eq!(with(Some(usage("F1_")), &["F2_R1"]), Some(usage("F2_")));
        assert_eq!(with(Some(usage("F1_")), &["J1"]), Some(file(1)));
        assert_eq!(with(Some(file(1)), &["J1", "U1"]), None);
    }
}
