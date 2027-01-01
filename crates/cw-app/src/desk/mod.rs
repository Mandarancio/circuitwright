//! The window: workspaces along the top, areas the user arranges below,
//! and a status bar.
//!
//! [`Layout`] says where everything is; this draws it and turns the mouse
//! into calls on it:
//!
//! - the gap between two areas is dragged to resize them;
//! - an area is dragged by its header onto another: to its middle to swap
//!   the two, to one of its sides to dock there;
//! - a bottom corner is dragged into its area to split it, or into the
//!   area next to it to take that one's room.
//!
//! The rest is by menu, by key or by name; see [`Command`].

mod builds;
mod chat;
mod command;
mod editor;
mod helper;
mod modes;
mod rich;
mod shelf;
mod icons;
mod keys;
mod languages;
mod preferences;
pub(crate) mod setup;
#[cfg(test)]
mod tests;
mod views;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, CursorIcon, FontId, Id, Key as EguiKey, Popup, Pos2, Rect, RichText,
    Sense, Stroke, StrokeKind, Ui, UiBuilder, ViewportCommand, pos2, vec2,
};

pub use command::Command;
use editor::Highlighter;
use helper::Helper;
use icons::Icon;
use keys::Keys;
use preferences::Preferences;
use views::{AreaState, Context};

use crate::assistant::{self, Assistant};
use crate::key::Key;
use crate::layout::{AreaId, Axis, Files, Layout, Placed, Side, View};
use crate::palette::fuzzy_score;
use crate::settings::Settings;
use crate::parts::{Import, Making, Shelf};
use crate::shell::Shell;
use crate::suggest;
use crate::theme;
use crate::workbench::{Workbench, file_name};

/// The height of an area's header.
const HEADER: f32 = 26.0;
/// The side of the corner an area is split from.
const CORNER: f32 = 14.0;
/// How far a corner is dragged before it means something.
const DRAG_START: f32 = 16.0;
/// How often the disk is looked at, in seconds.
const LOOK: f64 = 0.5;
/// How often the KiCad sheet is autosaved, in seconds.
const AUTOSAVE: f64 = 60.0;

/// Something being dragged across the areas.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drag {
    /// An area, by its header.
    Area(AreaId),
    /// An area's corner, from where it was pressed.
    Corner(AreaId, Pos2),
}

/// What letting go of a [`Drag`] here would do.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Drop {
    Swap(AreaId, AreaId),
    Dock(AreaId, AreaId, Side),
    Split(AreaId, Axis, f32),
    /// The first area takes the room of the second.
    Join(AreaId, AreaId),
}

/// Where the user is going when they are asked about unsaved changes.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Leaving {
    Quit,
    /// To another project.
    Switch,
}

/// What the palette is open to find.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum Find {
    #[default]
    Command,
    /// A file of the project.
    File,
    /// A file that was in the editor.
    Recent,
}

/// Something found with the palette.
#[derive(Debug, Clone, PartialEq)]
enum Found {
    Command(Command),
    File(PathBuf),
}

/// The palette's state while it is open.
#[derive(Debug, Default)]
struct Palette {
    find: Find,
    query: String,
    index: usize,
}

/// The window.
pub struct Desk {
    pub workbench: Workbench,
    pub layout: Layout,
    /// The KiCad sheet's editor, when the project has one.
    shell: Option<Shell>,
    files: Files,
    /// Whether language servers may run. They do not in tests.
    pub servers: bool,
    /// What waits for the user to trust the project.
    wants_trust: Option<Command>,
    /// The layout as it was last read or written.
    stored: Layout,
    settings: Settings,
    /// The settings as they were last read or written.
    kept: Settings,
    /// Whether the settings file cannot be read: it is set aside, not lost,
    /// when there is something to write.
    damaged: bool,
    /// The scale last asked of egui, and whether it is in force yet.
    zoom: (f32, bool),
    keys: Keys,
    preferences: Option<Preferences>,
    /// The guide to the tools, while it is open.
    setup: Option<setup::Setup>,
    assistant: Assistant,
    shelf: Shelf,
    /// How the dialogs of the catalogue show a part.
    look: shelf::Look,
    highlighter: Highlighter,
    helper: Helper,
    modes: modes::Modes,
    states: HashMap<AreaId, AreaState>,
    /// The chip that a program is being chosen for.
    program: Option<(cw_build::program::Chip, Receiver<Option<PathBuf>>)>,
    /// The area last clicked: what keys and commands are about.
    active: Option<AreaId>,
    drag: Option<Drag>,
    placed: Placed,
    palette: Option<Palette>,
    renaming: Option<(usize, String)>,
    new_file: Option<String>,
    /// What the user is being asked about unsaved changes for.
    asking: Option<Leaving>,
    /// What waits for an answer about the unsaved files that it would not see.
    waiting: Option<Command>,
    /// Whether another project may take this one's place. For the host.
    pub may_leave: bool,
    /// Whether the user asked for the dialog of projects. For the host.
    pub wants_projects: bool,
    /// The same, for an import from KiCad.
    pub wants_import: bool,
    /// Whether a dialog of the host is over this.
    pub covered: bool,
    /// Whether the window may close without asking.
    may_close: bool,
    /// An export under way; it ends with a word about it.
    export: Option<Receiver<String>>,
    /// Rules being read out of a file: what it is at, and the way to stop it.
    reading: Option<(Receiver<String>, Arc<AtomicBool>)>,
    looked: f64,
    autosaved: f64,
}

impl Desk {
    /// The window on a project. The user's settings are beside their layout.
    pub fn new(mut workbench: Workbench, shell: Option<Shell>, files: Files) -> Self {
        let (mut layout, problem) = Layout::load(&files, shell.is_some());
        // A KiCad project without code opens on its sheet, until the user
        // has a layout of their own for it.
        if shell.is_some() && workbench.open_file.is_none() && !files.project.exists() {
            let on_sheet = |workspace: &crate::layout::Workspace| {
                workspace.root.areas().iter().any(|area| area.1 == View::Sheet)
            };
            if let Some(index) = layout.workspaces.iter().position(on_sheet) {
                layout.active = index;
            }
        }
        show_programs(&mut layout, &workbench);
        let (settings, unread) = match Settings::load_from(&settings_file(&files)) {
            Ok(settings) => (settings.in_range(), None),
            Err(error) => (Settings::default(), Some(format!("{error}; the usual ones are used"))),
        };
        settings.use_tools();
        let damaged = unread.is_some();
        let (keys, wrong) = Keys::new(&settings.keys);
        let wrong = wrong.into_iter().map(|problem| format!("In the settings: {problem}"));
        let problems: Vec<String> = problem.into_iter().chain(unread).chain(wrong).collect();
        if !problems.is_empty() {
            workbench.message = Some(problems.join("\n"));
        }
        let mut highlighter = Highlighter::default();
        highlighter.resize(settings.code_size);
        // Keys go to what is worked on, not to the first area there is.
        let main = [View::Sheet, View::Editor];
        let areas = layout.areas();
        let active = main
            .iter()
            .find_map(|view| areas.iter().find(|area| area.1 == *view))
            .map(|area| area.0);
        Self {
            workbench,
            assistant: Assistant::new(files.user.with_file_name(assistant::FILE)),
            shelf: Shelf::default(),
            look: shelf::Look::default(),
            stored: layout.clone(),
            layout,
            shell,
            files,
            kept: settings.clone(),
            settings,
            damaged,
            zoom: (1.0, true),
            keys,
            preferences: None,
            setup: None,
            highlighter,
            helper: Helper::default(),
            modes: modes::Modes::default(),
            states: HashMap::new(),
            program: None,
            active,
            drag: None,
            placed: Placed::default(),
            palette: None,
            renaming: None,
            new_file: None,
            asking: None,
            may_leave: false,
            wants_projects: false,
            wants_import: false,
            covered: false,
            waiting: None,
            may_close: false,
            export: None,
            reading: None,
            looked: 0.0,
            autosaved: 0.0,
            servers: false,
            wants_trust: None,
        }
    }

    /// Draws a frame, once [`theme::apply`] has been.
    pub fn ui(&mut self, ctx: &egui::Context) {
        self.look_around(ctx);
        self.follow_settings(ctx);
        if self.servers {
            let ctx = ctx.clone();
            self.workbench.use_servers(std::sync::Arc::new(move || ctx.request_repaint()));
        }
        // Not while the user is still writing them.
        if self.preferences.is_none() {
            self.workbench.follow_languages(&self.settings);
        }
        self.workbench.poll_servers();
        self.closing(ctx);
        let mut commands = self.keys(ctx);
        self.top_bar(ctx, &mut commands);
        self.status_bar(ctx, &mut commands);
        let ground = egui::Frame::NONE.fill(theme::GROUND);
        egui::CentralPanel::default().frame(ground).show(ctx, |ui| self.areas(ui, &mut commands));
        self.palette(ctx, &mut commands);
        self.helper.dialogs(ctx, &mut self.workbench);
        crate::sim::test_dialog(ctx, &mut self.workbench.sim);
        shelf::dialogs(ctx, &mut self.shelf, &mut self.look, &mut self.workbench, &mut self.settings);
        self.learn_from_catalogue();
        if let Some(goal) = self.workbench.wants_setup.take() {
            self.setup = Some(setup::Setup::new(Some(goal)));
        }
        if let Some(mut setup) = self.setup.take()
            && setup.ui(ctx, &mut self.settings)
        {
            if setup.wants_model {
                self.assistant.setup = true;
                self.assistant.list_models();
                self.layout.reveal(View::Assistant);
            } else {
                self.setup = Some(setup);
            }
        }
        if let Some(mut preferences) = self.preferences.take()
            && preferences.ui(ctx, &mut self.settings, &mut self.keys, &mut self.workbench, &mut commands)
        {
            self.preferences = Some(preferences);
        }
        self.question(ctx);
        self.question_before_build(ctx);
        self.question_of_trust(ctx);
        self.workbench.poll_timing();
        if self.workbench.live.poll() {
            commands.push(Command::RunLive);
        }
        for command in commands {
            self.perform(command, ctx);
        }
        show_programs(&mut self.layout, &self.workbench);
        self.keep_layout(ctx);
        theme::point_out(ctx);
    }

    /// Takes in what happened outside the window since the last frame.
    fn look_around(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|input| input.time);
        if now - self.looked >= LOOK {
            self.looked = now;
            self.workbench.check_disk();
            self.workbench.serve();
            if self.shows(View::Files) {
                self.workbench.rescan();
            }
        }
        ctx.request_repaint_after(Duration::from_secs_f64(LOOK));
        if let Some(shell) = self.shell.as_mut()
            && now - self.autosaved >= AUTOSAVE {
                self.autosaved = now;
                shell.autosave_tick(crate::autosave::now());
            }

        let mut next = None;
        let shelf = self.shows(View::Parts);
        if shelf || self.shelf.making.is_some() || self.shelf.import.is_some() {
            let files = shelf::dropped_files(ctx);
            if !files.is_empty() {
                self.shelf.bring(files, &self.workbench);
            }
            if self.shelf.poll(&mut self.workbench) {
                next = Some(Duration::from_millis(40));
            }
        }
        if self.workbench.sim.poll() {
            next = Some(Duration::from_millis(30));
        }
        if let Some(chip) = self.workbench.wants_program.take().filter(|_| self.program.is_none()) {
            let (sender, chosen) = channel();
            let gateware = matches!(chip.takes, cw_build::program::Takes::Gateware { .. });
            let (name, kinds): (_, &[&str]) = match gateware {
                true => ("Verilog and VHDL", &["v", "sv", "vhd", "vhdl"]),
                false => ("Programs", &["elf", "hex", "uf2"]),
            };
            let dialog = rfd::FileDialog::new()
                .set_title(format!("The program of {}", chip.name))
                .set_directory(&self.workbench.root)
                .add_filter(name, kinds);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                // The window may be gone by then.
                let _ = sender.send(dialog.pick_file());
                ctx.request_repaint();
            });
            self.program = Some((chip, chosen));
        }
        if let Some((chip, chosen)) = &self.program {
            match chosen.try_recv() {
                Err(TryRecvError::Empty) => {}
                chosen => {
                    if let Ok(Some(file)) = chosen {
                        let chip = chip.clone();
                        self.workbench.add_program(&chip, Some(&file));
                    }
                    self.program = None;
                }
            }
        }
        if self.workbench.live.is_on() {
            next = Some(Duration::from_millis(16));
        }
        if self.workbench.poll_routing() {
            next = Some(Duration::from_millis(30));
        }
        if self.workbench.kicad.waiting && !self.workbench.routing() {
            self.check_with_kicad(ctx);
        }
        if self.workbench.kicad.poll() {
            self.workbench.message = self.workbench.kicad.told();
        }
        if self.workbench.kicad.running().is_some() {
            next = Some(Duration::from_millis(100));
        }
        if self.assistant.poll(&self.workbench) {
            next = Some(Duration::from_millis(50));
        }
        if let Some((words, _)) = &self.reading {
            match words.try_recv() {
                Ok(word) => {
                    self.workbench.message = Some(word);
                    // What it found is on disk now.
                    self.workbench.check_disk();
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => self.reading = None,
            }
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        if let Some(export) = &self.export {
            match export.try_recv() {
                Ok(message) => {
                    self.workbench.message = Some(message);
                    self.export = None;
                }
                Err(TryRecvError::Empty) => next = Some(Duration::from_millis(50)),
                Err(TryRecvError::Disconnected) => self.export = None,
            }
        }
        if self.shows(View::View3d) {
            next = [next, self.workbench.update_model()].into_iter().flatten().min();
        }
        if let Some(next) = next {
            ctx.request_repaint_after(next);
        }
    }

    /// Whether `view` is on screen.
    fn shows(&self, view: View) -> bool {
        let all = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 1000.0));
        self.layout.place(all).areas.iter().any(|area| area.1 == view)
    }

    /// Asks before unsaved changes are lost with the window.
    fn closing(&mut self, ctx: &egui::Context) {
        let wanted = ctx.input(|input| input.viewport().close_requested());
        if wanted && !self.may_close && !self.workbench.unsaved().is_empty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.asking = Some(Leaving::Quit);
        }
    }

    /// Whether the project can be left now. If not, the user is asked about
    /// the changes, and [`Desk::may_leave`] says when it can.
    pub fn leave(&mut self) -> bool {
        let free = self.workbench.unsaved().is_empty();
        if !free {
            self.asking = Some(Leaving::Switch);
        }
        free
    }

    /// Whether the user is being asked about unsaved changes.
    pub fn asking(&self) -> bool {
        self.asking.is_some()
    }

    /// Whether the KiCad sheet has the keyboard.
    fn sheet_listens(&self, ctx: &egui::Context) -> bool {
        self.shell.is_some()
            && self.active.and_then(|id| self.layout.view(id)) == Some(View::Sheet)
            && ctx.memory(|memory| memory.focused().is_none())
    }

    /// The commands whose keys were pressed. The rest of the keys go to the
    /// KiCad sheet when it is the active area.
    fn keys(&mut self, ctx: &egui::Context) -> Vec<Command> {
        let shelf = self.shelf.large || self.shelf.licence || self.shelf.making.is_some() || self.shelf.import.is_some();
        let dialog = self.palette.is_some()
            || self.preferences.is_some()
            || self.setup.is_some()
            || self.waiting.is_some()
            || self.helper.is_open()
            || self.workbench.sim.shown.is_some()
            || shelf;
        if dialog || self.asking() || self.covered {
            return Vec::new();
        }
        let sheet = self.sheet_listens(ctx);
        let pressed = self.keys.pressed(ctx, |command| !sheet || command.works_over_sheet());
        if let Some(shell) = self.shell.as_mut().filter(|_| sheet) {
            let keys: Vec<Key> =
                ctx.input(|input| input.events.iter().filter_map(translate).collect());
            for key in keys {
                if shell.key(key).is_some() && shell.wants_quit() {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        if ctx.input(|input| input.key_pressed(EguiKey::Escape)) {
            self.drag = None;
        }
        pressed
    }

    /// The area commands are about.
    fn active(&self) -> Option<AreaId> {
        self.active
            .filter(|id| self.layout.view(*id).is_some())
            .or_else(|| self.layout.areas().first().map(|area| area.0))
    }

    /// Does what a menu, a key or the palette asked for.
    pub fn perform(&mut self, command: Command, ctx: &egui::Context) {
        if !self.distrusts(command) && !self.waits(command) {
            self.go(command, ctx);
        }
    }

    fn go(&mut self, command: Command, ctx: &egui::Context) {
        let area = self.active();
        let split = |layout: &mut Layout, axis| area.and_then(|id| layout.split(id, axis, 0.5));
        if matches!(command, Command::Palette | Command::OpenFile | Command::SwitchFile) {
            // Or it would take the keys meant for the palette.
            self.helper.close_list();
        }
        match command {
            Command::Projects => self.wants_projects = true,
            Command::ImportKicad => self.wants_import = true,
            Command::NewFile => {
                self.layout.reveal(View::Files);
                self.new_file = Some(String::new());
            }
            Command::Save | Command::SaveAll => {
                let saved = if command == Command::Save {
                    self.workbench.save()
                } else {
                    self.workbench.save_all()
                };
                self.workbench.message =
                    saved.err().map(|error| format!("cannot save: {error}"));
            }
            Command::Quit => ctx.send_viewport_cmd(ViewportCommand::Close),
            Command::Simulate => {
                self.workbench.simulate(self.settings.clone());
                let results = [View::Plots, View::Thermal, View::Tests];
                if self.workbench.sim.running() && !results.iter().any(|view| self.shows(*view)) {
                    self.layout.reveal(View::Plots);
                }
            }
            Command::RunLive if self.workbench.live.is_on() => self.workbench.live.stop(),
            Command::RunLive => {
                self.workbench.run_live();
                if self.workbench.live.is_on() {
                    show_programs(&mut self.layout, &self.workbench);
                    if !self.layout.go_live() {
                        self.layout.reveal(View::Live);
                    }
                    let live = self.layout.areas().into_iter().find(|area| area.1 == View::Live);
                    self.active = live.map(|area| area.0).or(self.active);
                }
            }
            Command::BuildFirmware | Command::BuildAndRun if self.workbench.live.is_building() => {}
            // An FPGA's design is built by the run itself.
            Command::BuildAndRun if self.workbench.recipes.is_empty() => {
                if !self.workbench.live.is_on() {
                    self.go(Command::RunLive, ctx);
                }
            }
            Command::BuildFirmware if self.workbench.recipes.is_empty() => {
                self.workbench.message =
                    Some("No firmware to build: the code names none that has a CMakeLists.txt or a Cargo.toml beside it. Settings, Build can name a command".into());
            }
            Command::BuildFirmware | Command::BuildAndRun => {
                let recipes = self.workbench.recipes.clone();
                self.workbench.live.build(ctx, recipes, command == Command::BuildAndRun);
                if !self.shows(View::Live) {
                    self.layout.reveal(View::Live);
                }
            }
            Command::CheckTiming => {
                if self.workbench.check_timing(ctx) && !self.shows(View::Live) {
                    self.layout.reveal(View::Live);
                }
            }
            Command::Build => self.build(),
            Command::ExportKicad => self.export_kicad(),
            Command::ExportGerbers => self.export_gerbers(),
            Command::ExportGlb => self.export_glb(),
            Command::CheckKicad => {
                self.layout.reveal(View::Problems);
                self.check_with_kicad(ctx);
            }
            Command::Complete
            | Command::GoToDefinition
            | Command::FindUses
            | Command::Rename
            | Command::Format => self.helper.perform(command, &mut self.workbench),
            Command::Show(view) => {
                self.layout.reveal(view);
                let shown = self.layout.areas().into_iter().find(|area| area.1 == view);
                self.active = shown.map(|area| area.0).or(self.active);
                self.assistant.focus |= view == View::Assistant;
                self.shelf.focus |= view == View::Parts;
            }
            Command::NewPart => {
                self.shelf.making = Some(Making::fresh());
            }
            Command::SuggestRules => self.suggest_rules(),
            Command::DraftModel => self.draft_model(),
            Command::ImportParts => self.shelf.import = Some(Import::default()),
            Command::Fit => {
                if let Some((id, view)) = area.and_then(|id| Some((id, self.layout.view(id)?))) {
                    self.states.entry(id).or_default().fit(view);
                }
            }
            Command::SplitRight => {
                split(&mut self.layout, Axis::Columns);
            }
            Command::SplitDown => {
                split(&mut self.layout, Axis::Rows);
            }
            Command::Maximize => {
                if let Some(id) = area {
                    self.layout.toggle_maximized(id);
                }
            }
            Command::CloseArea => {
                if let Some(id) = area {
                    self.layout.close(id);
                }
            }
            Command::NextWorkspace | Command::PreviousWorkspace => {
                self.layout.step(command == Command::NextWorkspace);
            }
            Command::DuplicateWorkspace => self.layout.duplicate_workspace(self.layout.active),
            Command::KeepLayout => {
                self.workbench.message = Some(match self.layout.save(&self.files.user) {
                    Ok(()) => "This layout is now the default for new projects".into(),
                    Err(error) => format!("cannot save the layout: {error}"),
                });
            }
            Command::RestoreLayout => {
                // As a project that has no layout of its own gets it.
                let files = Files { project: self.files.user.clone(), user: self.files.user.clone() };
                let (layout, problem) = Layout::load(&files, self.shell.is_some());
                self.replace_layout(layout);
                self.workbench.message = problem;
            }
            Command::FactoryLayout => {
                self.replace_layout(Layout::factory(self.shell.is_some()));
            }
            Command::Palette => self.palette = Some(Palette::default()),
            Command::OpenFile => {
                self.workbench.rescan();
                self.palette = Some(Palette { find: Find::File, ..Palette::default() });
            }
            Command::SwitchFile => {
                // On the one before this, so that Enter goes back to it.
                let recent = self.workbench.recent_files();
                let here = recent.first().is_some_and(|f| self.workbench.open_file.as_ref() == Some(f));
                let index = usize::from(here && recent.len() > 1);
                self.palette = Some(Palette { find: Find::Recent, index, ..Palette::default() });
            }
            Command::Settings => self.preferences = Some(Preferences::default()),
            Command::SetUp => self.setup = Some(setup::Setup::new(None)),
            Command::CheckSettings => self.preferences = Some(Preferences::checks()),
        }
    }

    fn replace_layout(&mut self, layout: Layout) {
        self.layout = layout;
        // The ids start over, so what was kept by them is another area's.
        self.states.clear();
        self.active = None;
        self.renaming = None;
    }

    /// Writes the layout to the project once a change to it is complete.
    fn keep_layout(&mut self, ctx: &egui::Context) {
        if self.layout == self.stored || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        // What is maximized is not kept, so may be all that differs.
        if self.layout.to_toml() != self.stored.to_toml()
            && let Err(error) = self.layout.save(&self.files.project) {
                self.workbench.message = Some(format!("cannot save the layout: {error}"));
            }
        self.stored = self.layout.clone();
    }

    /// Applies the settings as they are now, and writes them once a change to
    /// them is complete.
    fn follow_settings(&mut self, ctx: &egui::Context) {
        let zoom = ctx.zoom_factor();
        if self.settings.scale != self.zoom.0 {
            ctx.set_zoom_factor(self.settings.scale);
            self.zoom = (self.settings.scale, false);
        } else if !self.zoom.1 {
            self.zoom.1 = zoom == self.zoom.0;
        } else if zoom != self.zoom.0 {
            // By egui's own keys, Ctrl with + and -.
            self.settings.scale = zoom;
            self.settings = std::mem::take(&mut self.settings).in_range();
            self.zoom = (zoom, true);
        }
        self.modes.set_style(self.settings.editing);
        if self.settings == self.kept || ctx.input(|input| input.pointer.any_down()) {
            return;
        }
        if self.settings.code_size != self.kept.code_size {
            self.highlighter.resize(self.settings.code_size);
        }
        let sim = &mut self.workbench.sim;
        sim.outdated |= sim.ran && self.settings.ambient_c != self.kept.ambient_c;
        let file = settings_file(&self.files);
        let aside = match std::mem::take(&mut self.damaged) {
            true => std::fs::copy(&file, file.with_extension("toml.bak")).map(|_| ()),
            false => Ok(()),
        };
        let saved = aside.map_err(|error| error.to_string());
        let saved =
            saved.and_then(|()| self.settings.save_to(&file).map_err(|error| error.to_string()));
        if let Err(error) = saved {
            self.workbench.message = Some(format!("The settings are not saved: {error}"));
        }
        self.kept = self.settings.clone();
    }

    /// Writes what `circuitwright-cli build` does, to the same place.
    fn build(&mut self) {
        self.write_files("Building…", |lowered, entry, name| {
            let dir = entry.with_file_name("build");
            let extras = cw_build::export::Extras::default();
            match cw_build::export::build(lowered, &dir, name, extras) {
                Ok(files) => format!("{} files in {}", files.len(), dir.display()),
                Err(error) => format!("Build failed: {error}"),
            }
        });
    }

    /// Writes a KiCad project to go on with, beside the code.
    fn check_with_kicad(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.workbench.check_with_kicad(move || ctx.request_repaint());
    }

    fn export_kicad(&mut self) {
        self.write_files("Exporting…", |lowered, entry, name| {
            let dir = entry.with_file_name(cw_build::kicad::FOLDER);
            let carried = cw_build::Carried::of(entry.parent().unwrap_or(Path::new(".")));
            match carried.and_then(|carried| cw_build::kicad::write(lowered, &dir, name, &carried, false)) {
                Ok(files) => format!("KiCad project: {}", files[0].display()),
                Err(error) => format!("Export failed: {error}"),
            }
        });
    }

    /// Makes files of the design on a thread, by `make`, which gets the first
    /// file and the name of the project and says how it went.
    fn write_files(
        &mut self,
        doing: &str,
        make: impl FnOnce(&cw_doc::Lowered, &Path, &str) -> String + Send + 'static,
    ) {
        let entry = self.workbench.entry().map(std::path::Path::to_path_buf);
        let entry = entry.or_else(|| self.workbench.open_file.clone());
        let (lowered, entry) = match (self.workbench.design(), entry) {
            (Ok(lowered), Some(entry)) => (lowered, entry),
            (Err(why), _) => {
                self.workbench.message = Some(why.into());
                return;
            }
            (_, None) => return,
        };
        let name = cw_build::find::name(&entry);
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let _ = sender.send(make(&lowered, &entry, &name));
        });
        self.workbench.message = Some(doing.into());
        self.export = Some(receiver);
    }

    /// The path an export of the board goes to: next to what it came from.
    fn export_path(&self, suffix: &str) -> Option<std::path::PathBuf> {
        let source = self.workbench.pcb.file.as_deref().or(self.workbench.first_file())?;
        let stem = source.file_stem()?.to_string_lossy();
        Some(source.with_file_name(format!("{stem}{suffix}")))
    }

    /// Asks for a data sheet or a design and has rules made of it, about the
    /// chip picked if one is. While it is at that, stops it.
    fn suggest_rules(&mut self) {
        if let Some((_, stop)) = &self.reading {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let Some(entry) = self.workbench.first_file().map(Path::to_path_buf) else {
            self.workbench.message = Some("Rules are for a project of code: open one first".into());
            return;
        };
        let picked = self.workbench.selected.clone();
        let dialog = rfd::FileDialog::new()
            .set_title("A data sheet, or a design that works")
            .add_filter("Data sheets and designs", &["pdf", "kicad_pro", "kicad_sch", "ecl"]);
        self.read_for_rules(move |provider, stop, tell| {
            let file = dialog.pick_file()?;
            Some(suggest::rules_from(&entry, &file, picked, provider, stop, tell))
        });
    }

    /// Asks for the data sheet of a chip and has its model drafted from it.
    /// While something is read, stops that.
    fn draft_model(&mut self) {
        if let Some((_, stop)) = &self.reading {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let Some(entry) = self.workbench.first_file().map(Path::to_path_buf) else {
            self.workbench.message = Some("Models are for a project of code: open one first".into());
            return;
        };
        let picked = self.workbench.selected.clone();
        let dialog = rfd::FileDialog::new().set_title("The data sheet of a chip on I2C or SPI").add_filter("Data sheets", &["pdf"]);
        self.read_for_rules(move |provider, stop, tell| {
            let file = dialog.pick_file()?;
            Some(suggest::model_from(&entry, &file, picked, provider, stop, tell))
        });
    }

    /// Does what the catalogue asks for: has rules made of the data sheet of
    /// a part, or stops that.
    fn learn_from_catalogue(&mut self) {
        self.shelf.learning = self.reading.is_some();
        let Some((part, source)) = self.shelf.learn.take() else { return };
        if let Some((_, stop)) = &self.reading {
            stop.store(true, Ordering::Relaxed);
            return;
        }
        let Some(entry) = self.workbench.first_file().map(Path::to_path_buf) else {
            self.workbench.message = Some("Rules are for a project of code: open one first".into());
            return;
        };
        self.read_for_rules(move |provider, stop, tell| {
            Some(suggest::rules_of(&entry, &part, &source, provider, stop, tell))
        });
    }

    /// Runs `read` on a thread of its own and shows what it says.
    fn read_for_rules(
        &mut self,
        read: impl FnOnce(&cw_ai::Provider, &AtomicBool, &dyn Fn(String)) -> Option<String> + Send + 'static,
    ) {
        let provider = self.assistant.with_key();
        let (sender, words) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        self.reading = Some((words, stop.clone()));
        std::thread::spawn(move || {
            let tell = |word| _ = sender.send(word);
            if let Some(word) = read(&provider, &stop, &tell) {
                tell(word);
            }
        });
    }

    fn export_gerbers(&mut self) {
        if self.workbench.routing() {
            self.workbench.message = Some("The board is still being routed".into());
            return;
        }
        let (Some(board), Some(dir)) = (&self.workbench.pcb.board, self.export_path("-gerbers"))
        else {
            self.workbench.message = Some("There is no board to export".into());
            return;
        };
        // A KiCad file holds more than the board model does, such as its
        // outline: it is plotted as it is.
        let file = self.workbench.pcb.file.clone();
        let edge = file.is_some() || !board.outline.is_empty();
        let text = match &file {
            Some(path) => std::fs::read_to_string(path).map_err(|error| error.to_string()),
            None => Ok(cw_pcb::write_board(board)),
        };
        let (sender, receiver) = channel();
        std::thread::spawn(move || {
            let result = text.and_then(|text| {
                cw_build::export::gerbers(&text, &dir)
            });
            let message = match result {
                Ok(files) => {
                    let caution = if edge { "" } else { " (without an edge: the code gives the board no size)" };
                    format!("{} files for the maker in {}{caution}", files.len(), dir.display())
                }
                Err(error) => format!("Gerber export failed: {error}"),
            };
            let _ = sender.send(message);
        });
        self.workbench.message = Some("Exporting Gerbers…".into());
        self.export = Some(receiver);
    }

    fn export_glb(&mut self) {
        let message = match (self.workbench.view3d.glb(), self.export_path(".glb")) {
            _ if self.workbench.view3d.updating() => "The 3D model is still being built".into(),
            (Some(glb), Some(path)) => match std::fs::write(&path, glb) {
                Ok(()) => format!("3D model saved as {}", path.display()),
                Err(error) => format!("cannot write {}: {error}", path.display()),
            },
            _ => "There is no 3D model yet; open a 3D view to build it".into(),
        };
        self.workbench.message = Some(message);
    }

    // ----- the bars -------------------------------------------------------

    fn top_bar(&mut self, ctx: &egui::Context, commands: &mut Vec<Command>) {
        let frame = egui::Frame::NONE
            .fill(theme::HEADER)
            .inner_margin(egui::Margin::symmetric(8, 4));
        egui::TopBottomPanel::top("top").frame(frame).show_separator_line(false).show(ctx, |ui| {
            ui.horizontal(|ui| {
                self.menus(ui, commands);
                ui.separator();
                self.tabs(ui, commands);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if run_button(ui, &self.keys, self.workbench.sim.running()) {
                        commands.push(Command::Simulate);
                    }
                    if live_button(ui, &self.keys, &self.workbench) {
                        commands.push(Command::RunLive);
                    }
                    if ui.button("Find a command").on_hover_text(self.keys.hint(ui.ctx(), "Any command by its name", Command::Palette)).clicked() {
                        commands.push(Command::Palette);
                    }
                });
            });
        });
    }

    fn menus(&self, ui: &mut Ui, commands: &mut Vec<Command>) {
        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        use Command::*;
        ui.menu_button("File", |ui| {
            items(ui, &self.keys, &[Projects, ImportKicad], commands);
            ui.separator();
            items(ui, &self.keys, &[NewFile, OpenFile, SwitchFile, Save, SaveAll], commands);
            ui.separator();
            items(ui, &self.keys, &[CheckKicad, CheckSettings], commands);
            ui.separator();
            items(ui, &self.keys, &[Build, ExportKicad, ExportGerbers, ExportGlb], commands);
            ui.separator();
            items(ui, &self.keys, &[Settings, SetUp], commands);
            ui.separator();
            items(ui, &self.keys, &[Quit], commands);
        });
        ui.menu_button("Code", |ui| {
            items(ui, &self.keys, &[GoToDefinition, FindUses], commands);
            ui.separator();
            items(ui, &self.keys, &[Complete, Rename, Format], commands);
        });
        ui.menu_button("Parts", |ui| {
            items(ui, &self.keys, &[Show(View::Parts)], commands);
            ui.separator();
            items(ui, &self.keys, &[NewPart, ImportParts], commands);
            ui.separator();
            items(ui, &self.keys, &[SuggestRules, DraftModel], commands);
        });
        ui.menu_button("View", |ui| {
            let views: Vec<Command> = self.views().map(Show).collect();
            items(ui, &self.keys, &views, commands);
            ui.separator();
            items(ui, &self.keys, &[Fit], commands);
        });
        ui.menu_button("Layout", |ui| {
            items(ui, &self.keys, &[SplitRight, SplitDown, Maximize, CloseArea], commands);
            ui.separator();
            items(ui, &self.keys, &[NextWorkspace, PreviousWorkspace, DuplicateWorkspace], commands);
            ui.separator();
            items(ui, &self.keys, &[KeepLayout, RestoreLayout, FactoryLayout], commands);
        });
        ui.reset_style();
    }

    /// The views this project can show.
    fn views(&self) -> impl Iterator<Item = View> + use<> {
        let kicad = self.shell.is_some();
        View::ALL.into_iter().filter(move |view| kicad || *view != View::Sheet)
    }

    /// The workspaces: a click shows one, a double click renames it, the
    /// right button has the rest.
    fn tabs(&mut self, ui: &mut Ui, commands: &mut Vec<Command>) {
        let mut remove = None;
        let mut duplicate = None;
        let mut order = None;
        let shown = self.layout.shown();
        for (at, &index) in shown.iter().enumerate() {
            if let Some((_, name)) = self.renaming.as_mut().filter(|renamed| renamed.0 == index) {
                let field = ui.add(egui::TextEdit::singleline(name).desired_width(90.0));
                if field.lost_focus() {
                    let (_, name) = self.renaming.take().expect("it is being renamed");
                    let kept = !ui.input(|input| input.key_pressed(EguiKey::Escape));
                    if kept && !name.trim().is_empty() {
                        self.layout.workspaces[index].name = name.trim().into();
                    }
                } else {
                    field.request_focus();
                }
                continue;
            }
            let name = self.layout.workspaces[index].name.clone();
            let tab = ui.selectable_label(self.layout.active == index, &name);
            if tab.clicked() {
                self.layout.active = index;
            }
            if tab.double_clicked() {
                self.renaming = Some((index, name.clone()));
            }
            tab.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    self.renaming = Some((index, name.clone()));
                }
                if ui.button("Duplicate").clicked() {
                    duplicate = Some(index);
                }
                if ui.add_enabled(at > 0, egui::Button::new("Move left")).clicked() {
                    order = Some((index, shown[at - 1]));
                }
                if ui.add_enabled(at + 1 < shown.len(), egui::Button::new("Move right")).clicked() {
                    order = Some((index, shown[at + 1]));
                }
                ui.separator();
                if ui.add_enabled(shown.len() > 1, egui::Button::new("Delete")).clicked() {
                    remove = Some(index);
                }
            });
        }
        if icons::button(ui, Icon::Add, "New workspace, starting from this one").clicked() {
            commands.push(Command::DuplicateWorkspace);
        }
        if let Some(index) = duplicate {
            self.layout.duplicate_workspace(index);
        }
        if let Some((from, to)) = order {
            self.layout.workspaces.swap(from, to);
            if self.layout.active == from {
                self.layout.active = to;
            } else if self.layout.active == to {
                self.layout.active = from;
            }
        }
        if let Some(index) = remove {
            self.layout.remove_workspace(index);
            self.renaming = None;
        }
    }

    fn status_bar(&mut self, ctx: &egui::Context, commands: &mut Vec<Command>) {
        let frame = egui::Frame::NONE
            .fill(theme::HEADER)
            .inner_margin(egui::Margin::symmetric(10, 3));
        let bar = egui::TopBottomPanel::bottom("status").frame(frame).show_separator_line(false);
        bar.show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut count =
                    self.workbench.diagnostics.len() + self.workbench.code_problems().len() + self.workbench.pcb.violations.len();
                if self.settings.strict {
                    count += self.workbench.without_track().0;
                }
                let (text, colour) = match count {
                    0 => ("No problems".to_string(), theme::GOOD),
                    1 => ("1 problem".to_string(), theme::BAD),
                    _ => (format!("{count} problems"), theme::BAD),
                };
                let label = RichText::new(text).color(colour);
                if ui.add(egui::Label::new(label).sense(Sense::click())).clicked() {
                    commands.push(Command::Show(View::Problems));
                }
                if self.workbench.document.is_some() {
                    use cw_build::program::Kind;
                    ui.separator();
                    let open = self.workbench.chips.iter().find(|chip| !chip.programmed && chip.is_supported());
                    let (text, hint) = match (self.workbench.kind, open) {
                        (Kind::Mixed, _) => ("Electronics and firmware".to_string(), "Show the programs of its chips"),
                        (_, Some(chip)) => (format!("Electronics only; {} can have a program", chip.name), "Add one"),
                        _ => ("Electronics only".to_string(), "No chip here takes a program that is known"),
                    };
                    let label = egui::Label::new(RichText::new(text).color(theme::FAINT)).sense(Sense::click());
                    if ui.add(label).on_hover_text(hint).clicked() {
                        commands.push(Command::Show(View::Live));
                    }
                }
                let (rules, models) = (self.workbench.suggested.len(), self.workbench.models.len());
                if rules + models > 0 {
                    ui.separator();
                    let text = match (rules, models) {
                        (1, 0) => "1 suggested rule".to_string(),
                        (0, 1) => "1 suggested model".to_string(),
                        (_, 0) => format!("{rules} suggested rules"),
                        (0, _) => format!("{models} suggested models"),
                        _ => format!("{} suggestions", rules + models),
                    };
                    let label = egui::Label::new(text).sense(Sense::click());
                    if ui.add(label).on_hover_text("For you to approve or reject").clicked() {
                        commands.push(Command::Show(View::Problems));
                    }
                }
                let unsaved = self.workbench.unsaved();
                if !unsaved.is_empty() {
                    ui.separator();
                    let names: Vec<String> = unsaved.iter().map(|path| file_name(path)).collect();
                    ui.label(format!("{} not saved", unsaved.len()))
                        .on_hover_text(names.join("\n"));
                }
                if let Some(lit) = self.workbench.lit().label() {
                    ui.separator();
                    ui.colored_label(theme::PICKED, lit);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.workbench.sim.running() {
                        ui.weak("Simulating…");
                    } else if self.workbench.kicad.running().is_some() {
                        ui.weak("KiCad is checking…");
                    } else if self.export.is_some()
                        || (self.shows(View::View3d)
                            && self.workbench.pcb.board.is_some()
                            && self.workbench.view3d.updating())
                    {
                        ui.weak("Updating…");
                    }
                    if let Some(message) = self.workbench.message.clone() {
                        if icons::button(ui, Icon::Close, "Dismiss").clicked() {
                            self.workbench.message = None;
                        }
                        ui.add(egui::Label::new(&message).truncate()).on_hover_text(message);
                    }
                });
            });
        });
    }

    // ----- the areas ------------------------------------------------------

    fn areas(&mut self, ui: &mut Ui, commands: &mut Vec<Command>) {
        let rect = ui.max_rect().shrink(crate::layout::GAP);
        self.placed = self.layout.place(rect);
        self.borders(ui);
        self.activate(ui);
        for (id, view, rect) in self.placed.areas.clone() {
            self.area(ui, id, view, rect, commands);
        }
        self.dragging(ui);
        if let Some(pick) = shelf::dropping(ui, &self.placed.areas) {
            self.shelf.put(pick, &mut self.workbench);
        }
        // Forget the areas that are gone, in every workspace.
        if self.states.len() > 64 {
            let alive: std::collections::HashSet<AreaId> = self
                .layout
                .workspaces
                .iter()
                .flat_map(|workspace| workspace.root.areas())
                .map(|area| area.0)
                .collect();
            self.states.retain(|id, _| alive.contains(id));
        }
    }

    /// Makes the area under a press the active one.
    fn activate(&mut self, ui: &Ui) {
        let pressed = ui.input(|input| {
            input.pointer.any_pressed().then(|| input.pointer.interact_pos()).flatten()
        });
        let Some(at) = pressed else {
            return;
        };
        // Not through a menu or a dialog.
        if ui.ctx().layer_id_at(at) != Some(ui.layer_id()) {
            return;
        }
        if let Some(area) = self.placed.areas.iter().find(|area| area.2.contains(at)) {
            self.active = Some(area.0);
        }
    }

    fn borders(&mut self, ui: &Ui) {
        for (index, border) in self.placed.borders.clone().into_iter().enumerate() {
            let grip = border.rect.expand(2.0);
            let id = ui.id().with(("border", self.layout.active, index));
            let response = ui.interact(grip, id, Sense::click_and_drag());
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(match border.axis {
                    Axis::Columns => CursorIcon::ResizeHorizontal,
                    Axis::Rows => CursorIcon::ResizeVertical,
                });
                ui.painter().rect_filled(border.rect, 2.0, theme::ACCENT);
            }
            if response.double_clicked() {
                self.layout.even_out(&border);
            } else if let Some(at) = response.interact_pointer_pos().filter(|_| response.dragged())
            {
                self.layout.drag_border(&border, at);
                // This frame already, or the border trails the pointer.
                let window = ui.max_rect().shrink(crate::layout::GAP);
                self.placed = self.layout.place(window);
            }
        }
    }

    fn area(
        &mut self,
        ui: &mut Ui,
        id: AreaId,
        view: View,
        rect: Rect,
        commands: &mut Vec<Command>,
    ) {
        let active = self.active() == Some(id);
        let (header, body) = rect.split_top_bottom_at_y(rect.top() + HEADER);
        ui.painter().rect_filled(rect, 5.0, theme::PANEL);
        let rounding = egui::CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 };
        ui.painter().rect_filled(header, rounding, theme::HEADER);

        // Under the header's buttons, so that they come first.
        let grip = ui.interact(header, Id::new(("header", id.0)), Sense::click_and_drag());
        if grip.drag_started() {
            self.drag = Some(Drag::Area(id));
        }
        if grip.double_clicked() {
            self.layout.toggle_maximized(id);
        }
        grip.context_menu(|ui| self.area_menu(ui, id));

        let inside = header.shrink2(vec2(5.0, 0.0));
        let buttons = if rect.width() > 260.0 { 4 } else { 1 };
        let right = Rect::from_min_max(
            pos2(inside.right() - 23.0 * buttons as f32, inside.top()),
            inside.max,
        );
        let mut bar = child(ui, (id.0, "buttons"), right, egui::Layout::right_to_left(egui::Align::Center));
        bar.spacing_mut().item_spacing.x = 3.0;
        let hint = |text: &str, command| self.keys.hint(ui.ctx(), text, command);
        if icons::button(&mut bar, Icon::Close, &hint("Close area", Command::CloseArea)).clicked() {
            self.layout.close(id);
        }
        if buttons > 1 {
            let maximized = self.layout.workspace().maximized == Some(id);
            let (icon, word) = if maximized {
                (Icon::Restore, "Restore")
            } else {
                (Icon::Maximize, "Maximize")
            };
            if icons::button(&mut bar, icon, &hint(word, Command::Maximize)).clicked() {
                self.layout.toggle_maximized(id);
            }
            if icons::button(&mut bar, Icon::SplitDown, &hint("Split down", Command::SplitDown)).clicked() {
                self.layout.split(id, Axis::Rows, 0.5);
            }
            if icons::button(&mut bar, Icon::SplitRight, &hint("Split right", Command::SplitRight)).clicked() {
                self.layout.split(id, Axis::Columns, 0.5);
            }
        }

        let left = Rect::from_min_max(inside.min, pos2(right.left() - 4.0, inside.bottom()));
        let mut bar = child(ui, (id.0, "bar"), left, egui::Layout::left_to_right(egui::Align::Center));
        self.view_menu(&mut bar, id, view, active);
        let mut context = Context {
            workbench: &mut self.workbench,
            shell: self.shell.as_mut(),
            highlighter: &self.highlighter,
            helper: &mut self.helper,
            modes: &mut self.modes,
            keys: &self.keys,
            assistant: &mut self.assistant,
            shelf: &mut self.shelf,
            follow: self.settings.follow,
            zoom: self.settings.follow_zoom,
            strict: self.settings.strict,
            commands,
            new_file: &mut self.new_file,
        };
        let state = self.states.entry(id).or_default();
        views::controls(&mut bar, view, state, &mut context);

        let body = body.shrink2(vec2(1.0, 0.0)).with_max_y(body.bottom() - 2.0);
        if body.height() > 4.0 && body.width() > 4.0 {
            let mut inner = child(ui, (id.0, view), body, egui::Layout::top_down(egui::Align::Min));
            views::body(&mut inner, view, state, &mut context);
        }
        if active {
            let edge = Stroke::new(1.0_f32, theme::ACCENT.gamma_multiply(0.7));
            ui.painter().rect_stroke(rect, 5.0, edge, StrokeKind::Inside);
        }
        self.corners(ui, id, rect);
    }

    /// The area's view, and the menu to choose another.
    fn view_menu(&mut self, ui: &mut Ui, id: AreaId, view: View, active: bool) {
        let font = FontId::proportional(13.0);
        let colour = if active { Color32::WHITE } else { theme::TEXT };
        let name = ui.painter().layout_no_wrap(view.name().into(), font, colour);
        let size = vec2(name.size().x + 40.0, 20.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if response.hovered() {
            let fill = ui.visuals().widgets.hovered.bg_fill;
            ui.painter().rect_filled(rect, 4.0, fill);
        }
        let tint = if active { theme::ACCENT } else { theme::FAINT };
        let middle = rect.center().y;
        let icon = Icon::View(view);
        icons::paint(ui.painter(), pos2(rect.left() + 12.0, middle), 12.0, icon, tint);
        let at = pos2(rect.left() + 24.0, middle - name.size().y / 2.0);
        ui.painter().galley(at, name, colour);
        let tip = pos2(rect.right() - 8.0, middle);
        let arrow = [vec2(-3.0, -1.5), vec2(0.0, 1.5), vec2(3.0, -1.5)].map(|by| tip + by);
        let stroke = Stroke::new(1.2_f32, theme::FAINT);
        ui.painter().add(egui::Shape::line(arrow.to_vec(), stroke));
        let response = response.on_hover_text("Choose what this area shows");
        Popup::menu(&response).show(|ui| {
            for other in self.views() {
                if view_item(ui, other, other == view).clicked() {
                    self.layout.set_view(id, other);
                }
            }
        });
    }

    fn area_menu(&mut self, ui: &mut Ui, id: AreaId) {
        if ui.button("Split right").clicked() {
            self.layout.split(id, Axis::Columns, 0.5);
        }
        if ui.button("Split down").clicked() {
            self.layout.split(id, Axis::Rows, 0.5);
        }
        if ui.button("Maximize or restore").clicked() {
            self.layout.toggle_maximized(id);
        }
        ui.separator();
        if ui.button("Close").clicked() {
            self.layout.close(id);
        }
    }

    /// The bottom corners an area is split and joined from.
    fn corners(&mut self, ui: &Ui, id: AreaId, rect: Rect) {
        for (name, corner, inward) in [
            ("left", rect.left_bottom(), vec2(1.0, -1.0)),
            ("right", rect.right_bottom(), vec2(-1.0, -1.0)),
        ] {
            let grip = Rect::from_two_pos(corner, corner + inward * CORNER);
            let response = ui.interact(grip, Id::new(("corner", id.0, name)), Sense::drag());
            if response.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                let tip = |x: f32, y: f32| corner + vec2(x * inward.x, y * inward.y) * CORNER;
                let points = vec![tip(0.0, 0.0), tip(1.0, 0.0), tip(0.0, 1.0)];
                let shape = egui::Shape::convex_polygon(points, theme::ACCENT, Stroke::NONE);
                ui.painter().add(shape);
                response.clone().on_hover_text("Drag to split this area or to join it with its neighbour");
            }
            if response.drag_started() {
                let from = ui.input(|input| input.pointer.press_origin()).unwrap_or(corner);
                self.drag = Some(Drag::Corner(id, from));
            }
        }
    }

    /// What letting go at `at` would do, and the part of the window it
    /// would do it to.
    fn drop_at(&self, drag: Drag, at: Pos2) -> Option<(Drop, Rect)> {
        let (target, _, rect) = *self.placed.areas.iter().find(|area| area.2.contains(at))?;
        match drag {
            Drag::Area(id) if id == target => None,
            Drag::Area(id) => {
                let part = (at - rect.min) / rect.size();
                let middle = rect.center();
                let (side, zone) = [
                    (Side::Left, part.x, rect.with_max_x(middle.x)),
                    (Side::Right, 1.0 - part.x, rect.with_min_x(middle.x)),
                    (Side::Top, part.y, rect.with_max_y(middle.y)),
                    (Side::Bottom, 1.0 - part.y, rect.with_min_y(middle.y)),
                ]
                .into_iter()
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|side| side.1 < 0.28)
                .map(|side| (side.0, side.2))
                .unzip();
                Some(match (side, zone) {
                    (Some(side), Some(zone)) => (Drop::Dock(id, target, side), zone),
                    _ => (Drop::Swap(id, target), rect),
                })
            }
            Drag::Corner(id, from) if id == target => {
                let moved = at - from;
                if moved.length() < DRAG_START {
                    return None;
                }
                Some(if moved.x.abs() > moved.y.abs() {
                    let ratio = (at.x - rect.left()) / rect.width();
                    (Drop::Split(id, Axis::Columns, ratio), rect.with_min_x(at.x))
                } else {
                    let ratio = (at.y - rect.top()) / rect.height();
                    (Drop::Split(id, Axis::Rows, ratio), rect.with_min_y(at.y))
                })
            }
            Drag::Corner(id, _) => {
                self.layout.can_join(id, target).then_some((Drop::Join(id, target), rect))
            }
        }
    }

    /// Shows what the drag under way would do, and does it at its end.
    fn dragging(&mut self, ui: &Ui) {
        let Some(drag) = self.drag else {
            return;
        };
        let (at, released) =
            ui.input(|input| (input.pointer.latest_pos(), !input.pointer.any_down()));
        let drop = at.and_then(|at| self.drop_at(drag, at));
        if released {
            self.drag = None;
            match drop.map(|drop| drop.0) {
                Some(Drop::Swap(a, b)) => self.layout.swap(a, b),
                Some(Drop::Dock(id, target, side)) => {
                    self.layout.dock(id, target, side);
                }
                Some(Drop::Split(id, axis, ratio)) => {
                    self.layout.split(id, axis, ratio);
                }
                Some(Drop::Join(_, gone)) => {
                    self.layout.close(gone);
                }
                None => {}
            }
            return;
        }
        ui.ctx().set_cursor_icon(match drag {
            Drag::Area(_) => CursorIcon::Grabbing,
            Drag::Corner(..) => CursorIcon::Crosshair,
        });
        if let Some((drop, zone)) = drop {
            let what = match drop {
                Drop::Swap(..) => "Swap",
                Drop::Dock(..) => "Move here",
                Drop::Split(..) => "Split",
                Drop::Join(..) => "Join",
            };
            let painter = ui.ctx().layer_painter(egui::LayerId::new(
                egui::Order::Foreground,
                Id::new("drop"),
            ));
            painter.rect_filled(zone, 5.0, theme::ACCENT.gamma_multiply(0.28));
            painter.rect_stroke(zone, 5.0, Stroke::new(2.0_f32, theme::ACCENT), StrokeKind::Inside);
            let font = FontId::proportional(16.0);
            painter.text(zone.center(), Align2::CENTER_CENTER, what, font, Color32::WHITE);
        }
    }

    // ----- over the window ------------------------------------------------

    /// The palette: a command by a few letters of its name.
    fn palette(&mut self, ctx: &egui::Context, commands: &mut Vec<Command>) {
        let Some(mut palette) = self.palette.take() else {
            return;
        };
        let found = self.found(&palette);
        let mut step = 0;
        let (mut chosen, mut open) = (None, true);
        ctx.input_mut(|input| {
            step += input.count_and_consume_key(egui::Modifiers::NONE, EguiKey::ArrowDown) as isize;
            step -= input.count_and_consume_key(egui::Modifiers::NONE, EguiKey::ArrowUp) as isize;
            if input.consume_key(egui::Modifiers::NONE, EguiKey::Enter) {
                chosen = Some(palette.index);
            }
            open = !input.consume_key(egui::Modifiers::NONE, EguiKey::Escape);
        });
        if !found.is_empty() {
            let count = found.len() as isize;
            palette.index = (palette.index as isize + step).rem_euclid(count) as usize;
        }
        let window = egui::Modal::new(Id::new("palette")).area(
            egui::Modal::default_area(Id::new("palette"))
                .anchor(Align2::CENTER_TOP, vec2(0.0, 70.0)),
        );
        let shown = window.show(ctx, |ui| {
            ui.set_width(420.0);
            let field = egui::TextEdit::singleline(&mut palette.query)
                .hint_text(match palette.find {
                    Find::Command => "Find a command",
                    Find::File => "Open a file",
                    Find::Recent => "Switch to a recent file",
                })
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            field.request_focus();
            if field.changed() {
                palette.index = 0;
            }
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (index, found) in found.iter().enumerate() {
                    let row = match found {
                        Found::Command(command) => {
                            item(ui, &self.keys, *command, index == palette.index)
                        }
                        Found::File(path) => self.file_item(ui, path, index == palette.index),
                    };
                    if row.clicked() {
                        chosen = Some(index);
                    }
                    if index == palette.index && step != 0 {
                        row.scroll_to_me(None);
                    }
                }
                if found.is_empty() {
                    ui.weak(match palette.find {
                        Find::Command => "No command by that name",
                        Find::File | Find::Recent => "No file by that name",
                    });
                }
            });
        });
        match chosen.and_then(|index| found.get(index)) {
            Some(Found::Command(command)) => commands.push(*command),
            Some(Found::File(path)) => {
                let sheet = self.shell.is_some();
                views::open_file(&mut self.workbench, path.clone(), sheet, commands);
            }
            None if open && !shown.should_close() => self.palette = Some(palette),
            // Back to where the user was writing.
            None => {
                if self.active().and_then(|id| self.layout.view(id)) == Some(View::Editor) {
                    self.helper.focus_editor();
                }
            }
        }
    }

    /// What the palette lists, the best first.
    fn found(&self, palette: &Palette) -> Vec<Found> {
        let score = |text: &str| fuzzy_score(&palette.query, text);
        let mut found: Vec<((i64, usize), Found)> = match palette.find {
            Find::Command => Command::all()
                .into_iter()
                .filter(|command| *command != Command::Show(View::Sheet) || self.shell.is_some())
                .filter_map(|command| Some(((-score(&command.label())?, 0), Found::Command(command))))
                .collect(),
            Find::File | Find::Recent => {
                let files = match palette.find {
                    Find::File => self.workbench.all_files(),
                    _ => self.workbench.recent_files(),
                };
                let ranked = files.into_iter().filter_map(|path| {
                    let shown = self.within(&path);
                    // By its name alone too, or the letters are found in the
                    // folder's: `main.c` in `firmware/main.c`.
                    let score = score(&shown.to_string_lossy())?.max(score(&file_name(&path)).unwrap_or(i64::MIN));
                    // Of two as good, not the one deep in a folder.
                    let depth = if palette.query.is_empty() { 0 } else { shown.components().count() };
                    Some(((-score, depth), Found::File(path)))
                });
                ranked.collect()
            }
        };
        // Equal ones stay in the list's own order.
        found.sort_by_key(|(rank, _)| *rank);
        found.into_iter().map(|(_, found)| found).collect()
    }

    /// A path as from the project's folder.
    fn within<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.workbench.root).unwrap_or(path)
    }

    /// A file in a list, with its folder.
    fn file_item(&self, ui: &mut Ui, path: &Path, picked: bool) -> egui::Response {
        let folder = self.within(path).parent().map(|folder| folder.to_string_lossy().into_owned());
        let mut notes: Vec<String> = folder.filter(|f| !f.is_empty()).into_iter().collect();
        if self.workbench.is_dirty(path) {
            notes.push("not saved".into());
        }
        let mut button = egui::Button::selectable(picked, file_name(path))
            .min_size(vec2(ui.available_width().max(220.0), 22.0));
        if !notes.is_empty() {
            button = button.shortcut_text(notes.join(", "));
        }
        ui.add(button)
    }

    /// The question before unsaved changes are dropped.
    /// The unsaved files that a command would not see, for it takes them from
    /// the disk.
    fn unseen(&self, command: Command) -> Vec<PathBuf> {
        let workbench = &self.workbench;
        match command {
            Command::RunLive if workbench.live.is_on() => Vec::new(),
            Command::Simulate | Command::RunLive => workbench.unsaved_designs(),
            Command::CheckTiming => workbench.unsaved_designs(),
            Command::BuildFirmware => workbench.unsaved_sources(),
            Command::BuildAndRun => {
                let mut all = workbench.unsaved_sources();
                let designs = workbench.unsaved_designs();
                all.extend(designs.into_iter().filter(|path| !workbench.recipes.iter().any(|recipe| path.starts_with(&recipe.source))));
                all
            }
            _ => Vec::new(),
        }
    }

    /// Whether a command has to wait for an answer about unsaved files. Saves
    /// them when the user has said so for good.
    fn waits(&mut self, command: Command) -> bool {
        let unseen = self.unseen(command);
        if unseen.is_empty() {
            return false;
        }
        if self.settings.save_before_build {
            return !self.saved(&unseen);
        }
        self.waiting = Some(command);
        true
    }

    fn saved(&mut self, files: &[PathBuf]) -> bool {
        let saved = self.workbench.save_files(files);
        if let Err(error) = &saved {
            self.workbench.message = Some(format!("cannot save: {error}"));
        }
        saved.is_ok()
    }

    /// Asks about the unsaved files that a build or a run would not see.
    fn question_before_build(&mut self, ctx: &egui::Context) {
        let Some(command) = self.waiting else { return };
        let files = self.unseen(command);
        let (save, old) = match command {
            Command::Simulate => ("Save and test", "Test the saved version"),
            Command::RunLive => ("Save and run", "Run the saved version"),
            _ => ("Save and build", "Build the saved version"),
        };
        let mut go = files.is_empty();
        let modal = egui::Modal::new(Id::new("unsaved sources")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("Save before this?");
            ui.add_space(4.0);
            ui.label("It reads these files from the disk, where your changes are not yet:");
            ui.add_space(4.0);
            for path in &files {
                ui.strong(file_name(path)).on_hover_text(path.display().to_string());
            }
            ui.add_space(8.0);
            ui.checkbox(&mut self.settings.save_before_build, "Always save before building")
                .on_hover_text("Also before a run or the tests. Settings, General has it too");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let enter = ui.input(|input| input.key_pressed(EguiKey::Enter));
                let button = egui::Button::new(RichText::new(save).color(Color32::WHITE)).fill(theme::ACCENT.gamma_multiply(0.8));
                if ui.add(button).clicked() || enter {
                    go = self.saved(&files);
                    self.waiting = None;
                }
                if ui.button(old).clicked() {
                    go = true;
                    self.waiting = None;
                }
                if ui.button("Cancel").clicked() {
                    self.waiting = None;
                }
            });
        });
        if modal.should_close() {
            self.waiting = None;
        }
        if go {
            self.waiting = None;
            self.go(command, ctx);
        }
    }

    /// The commands of this project may run.
    pub fn trust(&mut self) {
        self.settings.trust(&self.workbench.root);
    }

    /// Whether a command has to wait, for it runs what the project brings
    /// along and the user has not said yet that it may.
    fn distrusts(&mut self, command: Command) -> bool {
        let runs = matches!(command, Command::BuildFirmware | Command::BuildAndRun) && !self.workbench.recipes.is_empty();
        if !runs || self.settings.trusts(&self.workbench.root) {
            return false;
        }
        self.wants_trust = Some(command);
        true
    }

    /// Asks whether the commands of this project may run.
    fn question_of_trust(&mut self, ctx: &egui::Context) {
        let server = self.workbench.code.wants_trust;
        if self.wants_trust.is_none() && !server {
            return;
        }
        let (mut yes, mut no) = (false, false);
        let modal = egui::Modal::new(Id::new("trust")).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.heading("Do you trust this project?");
            ui.add_space(4.0);
            ui.label(match server {
                true => "This language server runs build scripts of the project, with all that you may do on this computer.",
                false => "Building runs the commands in its files, such as CMakeLists.txt, with all that you may do on this computer.",
            });
            ui.add_space(4.0);
            ui.label("Say yes for your own projects, and for those of people that you trust. You are asked once for each.");
            ui.add_space(4.0);
            ui.monospace(self.workbench.root.display().to_string());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let word = if server { "Trust it" } else { "Trust it and build" };
                let button = egui::Button::new(RichText::new(word).color(Color32::WHITE)).fill(theme::ACCENT.gamma_multiply(0.8));
                yes = ui.add(button).clicked();
                no = ui.button("Cancel").clicked();
            });
        });
        if !(yes || no || modal.should_close()) {
            return;
        }
        self.workbench.code.wants_trust = false;
        let command = self.wants_trust.take();
        if yes {
            self.settings.trust(&self.workbench.root);
            if let Some(command) = command {
                self.perform(command, ctx);
            }
        }
    }

    fn question(&mut self, ctx: &egui::Context) {
        let Some(leaving) = self.asking else { return };
        let (save, discard) = match leaving {
            Leaving::Quit => ("Save and quit", "Quit without saving"),
            Leaving::Switch => ("Save and open", "Open without saving"),
        };
        let mut go = false;
        let modal = egui::Modal::new(Id::new("unsaved")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading("Save your changes?");
            ui.add_space(4.0);
            for path in self.workbench.unsaved() {
                ui.label(file_name(&path));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button(save).clicked() {
                    match self.workbench.save_all() {
                        Ok(()) => go = true,
                        Err(error) => {
                            self.workbench.message = Some(format!("cannot save: {error}"));
                        }
                    }
                    self.asking = None;
                }
                if ui.button(discard).clicked() {
                    go = true;
                    self.asking = None;
                }
                if ui.button("Cancel").clicked() {
                    self.asking = None;
                }
            });
        });
        if modal.should_close() {
            self.asking = None;
        }
        match leaving {
            Leaving::Quit => self.may_close |= go,
            Leaving::Switch => self.may_leave |= go,
        }
        if self.may_close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// Where the user's settings are: beside their layout.
fn settings_file(files: &Files) -> std::path::PathBuf {
    files.user.with_file_name("settings.toml")
}

/// A part of the window with a `Ui` of its own, that nothing leaves.
fn child(ui: &mut Ui, id: impl std::hash::Hash, rect: Rect, layout: egui::Layout) -> Ui {
    let builder = UiBuilder::new().id_salt(id).max_rect(rect).layout(layout);
    let mut child = ui.new_child(builder);
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child
}

fn items(ui: &mut Ui, keys: &Keys, commands: &[Command], chosen: &mut Vec<Command>) {
    for command in commands {
        if item(ui, keys, *command, false).clicked() {
            chosen.push(*command);
        }
    }
}

/// A command in a list, with its key.
fn item(ui: &mut Ui, keys: &Keys, command: Command, picked: bool) -> egui::Response {
    let mut button = egui::Button::selectable(picked, command.label())
        .min_size(vec2(ui.available_width().max(220.0), 22.0));
    if let Some(key) = keys.of(command) {
        button = button.shortcut_text(keys::shown(ui.ctx(), &key));
    }
    ui.add(button)
}

fn view_item(ui: &mut Ui, view: View, picked: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(150.0, 22.0), Sense::click());
    if response.hovered() || picked {
        let fill =
            if picked { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.hovered.bg_fill };
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let middle = rect.center().y;
    let icon = Icon::View(view);
    icons::paint(ui.painter(), pos2(rect.left() + 14.0, middle), 12.0, icon, theme::TEXT);
    let at = pos2(rect.left() + 28.0, middle);
    let font = FontId::proportional(13.0);
    ui.painter().text(at, Align2::LEFT_CENTER, view.name(), font, theme::TEXT);
    response
}

fn run_button(ui: &mut Ui, keys: &Keys, running: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(64.0, 20.0), Sense::click());
    let fill = if response.hovered() { theme::ACCENT } else { theme::ACCENT.gamma_multiply(0.8) };
    ui.painter().rect_filled(rect, 4.0, if running { theme::GRID } else { fill });
    let (text, icon) = (pos2(rect.left() + 26.0, rect.center().y), rect.left_center() + vec2(14.0, 0.0));
    if running {
        egui::Spinner::new().paint_at(ui, Rect::from_center_size(icon, vec2(12.0, 12.0)));
    } else {
        icons::paint(ui.painter(), icon, 10.0, Icon::Run, Color32::WHITE);
    }
    let font = FontId::proportional(13.0);
    ui.painter().text(text, Align2::LEFT_CENTER, "Run", font, Color32::WHITE);
    let hint = keys.hint(ui.ctx(), "Run simulation and tests", Command::Simulate);
    response.on_hover_text(hint).clicked() && !running
}

/// Shows the workspaces for programs when the project has one. Code that cannot
/// be read says nothing about that, so they stay as they are.
fn show_programs(layout: &mut Layout, workbench: &Workbench) {
    let has = workbench.has_programs() || workbench.live.is_on() || workbench.kind == cw_build::program::Kind::Mixed;
    if has || workbench.document.is_some() || workbench.open_file.is_none() {
        layout.show_programs(has);
    }
}

/// Starts and stops the firmware, for a project that has some, and tells how
/// fast it runs.
fn live_button(ui: &mut Ui, keys: &Keys, workbench: &Workbench) -> bool {
    let on = workbench.live.is_on();
    if !on && !workbench.has_programs() {
        return false;
    }
    let (word, hint) = if on { ("Stop live", "Stop the firmware") } else { ("Live", "Run the firmware on the circuit") };
    let clicked = ui.add(egui::Button::new(word).selected(on)).on_hover_text(keys.hint(ui.ctx(), hint, Command::RunLive)).clicked();
    if let Some(pace) = workbench.live.pace() {
        ui.weak(pace);
    }
    clicked
}

/// The shell key of a window event, if it is one the shell knows.
fn translate(event: &egui::Event) -> Option<Key> {
    match event {
        egui::Event::Key { key, pressed: true, modifiers, .. } => match key {
            EguiKey::Enter | EguiKey::Tab if modifiers.is_none() => Some(Key::Enter),
            EguiKey::Escape => Some(Key::Escape),
            EguiKey::Backspace => Some(Key::Backspace),
            EguiKey::ArrowUp => Some(Key::ArrowUp),
            EguiKey::ArrowDown => Some(Key::ArrowDown),
            _ if modifiers.ctrl && !modifiers.alt => {
                let name = key.name();
                let letter = name.chars().next()?;
                (letter.is_ascii_alphabetic() && name.len() == 1)
                    .then(|| Key::Ctrl(letter.to_ascii_lowercase()))
            }
            _ => None,
        },
        egui::Event::Text(text) => Key::from_text(text),
        _ => None,
    }
}
