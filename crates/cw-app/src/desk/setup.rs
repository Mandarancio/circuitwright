//! The other programs that ours calls: the list of them in the settings, and
//! the guides that lead to those that are missing.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use cw_core::tools::{self, GOALS, Goal, Standing, Tool};
use eframe::egui::{self, Color32, Id, RichText, Ui, vec2};

use crate::settings::Settings;
use crate::theme;

const WIDTH: f32 = 560.0;
const HEIGHT: f32 = 330.0;
/// How often a guide looks whether a missing tool has come, in seconds.
const AGAIN: f64 = 2.0;

/// How it stands with the tools, found out on a thread.
#[derive(Debug, Default)]
pub struct Toolbox {
    found: BTreeMap<&'static str, Standing>,
    looking: Option<Receiver<(&'static str, Standing)>>,
    /// The system's dialog, while it asks where a tool is.
    picker: Option<(&'static str, Receiver<Option<PathBuf>>)>,
}

impl Toolbox {
    /// Looks for some tools anew. What was known stays until then.
    fn look(&mut self, ctx: &egui::Context, ids: Vec<&'static str>) {
        let (sender, receiver) = channel();
        self.looking = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            for tool in ids.into_iter().filter_map(tools::tool) {
                // The dialog may be closed by now.
                if sender.send((tool.id, tools::look(tool))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
    }

    /// Takes in what has been found, and what the user has picked.
    fn poll(&mut self, ctx: &egui::Context, settings: &mut Settings) {
        if self.found.is_empty() && self.looking.is_none() {
            settings.use_tools();
            self.look(ctx, tools::TOOLS.iter().map(|tool| tool.id).collect());
        }
        while let Some(looking) = &self.looking {
            match looking.try_recv() {
                Ok((id, standing)) => _ = self.found.insert(id, standing),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.looking = None,
            }
        }
        let Some((id, picker)) = &self.picker else { return };
        let picked = match picker.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        let id = *id;
        self.picker = None;
        if let Some(place) = picked {
            self.put(ctx, settings, id, &place.display().to_string());
        }
    }

    /// Says where a tool is, and looks whether it is there.
    fn put(&mut self, ctx: &egui::Context, settings: &mut Settings, id: &'static str, place: &str) {
        settings.place_tool(id, place);
        settings.use_tools();
        self.look(ctx, vec![id]);
    }

    fn is_there(&self, id: &str) -> bool {
        self.found.get(id).is_some_and(Standing::is_there)
    }

    /// Asks where a tool is with the system's own dialog.
    fn pick(&mut self, ctx: &egui::Context, tool: &'static Tool) {
        let dialog = rfd::FileDialog::new().set_title(format!("Where {} is", tool.name));
        let (sender, receiver) = channel();
        self.picker = Some((tool.id, receiver));
        let ctx = ctx.clone();
        let ask = move || {
            let _ = sender.send(if tool.is_folder { dialog.pick_folder() } else { dialog.pick_file() });
            ctx.request_repaint();
        };
        // macOS shows dialogs on the main thread only.
        if cfg!(target_os = "macos") {
            ask();
        } else {
            std::thread::spawn(ask);
        }
    }

    /// How a tool stands, in a word with its colour, and more about it.
    fn told(&self, id: &str) -> (String, Color32, String) {
        match self.found.get(id) {
            None => ("Looking…".into(), theme::FAINT, String::new()),
            Some(Standing::There { place, version }) => {
                let version = version.as_ref().map_or("Found".into(), |version| format!("Version {version}"));
                (version, theme::GOOD, place.display().to_string())
            }
            Some(Standing::Unfit { place, why }) => ("Does not do".into(), theme::WARN, format!("{}: {why}", place.display())),
            Some(Standing::Missing) => ("Not found".into(), theme::WARN, String::new()),
            Some(Standing::Astray(place)) => ("Not there".into(), theme::BAD, format!("The settings say {place}")),
        }
    }

    /// The buttons that say where a tool is.
    fn choose(&mut self, ui: &mut Ui, settings: &mut Settings, tool: &'static Tool) {
        let ready = self.picker.is_none();
        let hint = if tool.is_folder { "The folder that it is in" } else { "The program itself" };
        if ui.add_enabled(ready, egui::Button::new("Choose…")).on_hover_text(hint).clicked() {
            self.pick(ui.ctx(), tool);
        }
        if settings.tool_place(tool.id).is_some()
            && ui.button("Find it").on_hover_text("Where the system has it, not where the settings say").clicked()
        {
            self.put(ui.ctx(), settings, tool.id, "");
        }
    }

    /// The tab of the settings. Returns the guide that the user wants.
    pub fn tab(&mut self, ui: &mut Ui, settings: &mut Settings) -> Option<&'static Goal> {
        self.poll(ui.ctx(), settings);
        let mut wanted = None;
        ui.horizontal(|ui| {
            ui.weak("Other programs, each needed only for what it is listed under. A guide leads to what is missing.");
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(self.looking.is_none(), egui::Button::new("Look again")).clicked() {
                settings.use_tools();
                self.look(ui.ctx(), tools::TOOLS.iter().map(|tool| tool.id).collect());
            }
            if self.looking.is_some() {
                ui.spinner();
            }
        });
        for goal in &GOALS {
            ui.add_space(10.0);
            ui.separator();
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.strong(goal.name);
                ui.weak(goal.about);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    if ui.button("Guide…").on_hover_text(format!("Set up {}, step by step", goal.name)).clicked() {
                        wanted = Some(goal);
                    }
                });
            });
            for tool in goal.tools.iter().filter_map(|id| tools::tool(id)) {
                let (word, colour, more) = self.told(tool.id);
                ui.horizontal(|ui| {
                    ui.set_min_height(26.0);
                    ui.allocate_ui_with_layout(vec2(150.0, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(150.0);
                        ui.label(tool.name).on_hover_text(tool.purpose);
                    });
                    ui.allocate_ui_with_layout(vec2(110.0, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_width(110.0);
                        ui.colored_label(colour, word);
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        ui.scope(|ui| self.choose(ui, settings, tool));
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(egui::Label::new(RichText::new(&more).weak()).truncate()).on_hover_text(&more);
                        });
                    });
                });
            }
        }
        wanted
    }
}

/// A guide: what is wanted, a step for each tool, and what to do then.
#[derive(Debug, Default)]
pub struct Setup {
    goal: Option<&'static Goal>,
    /// The tool that is shown, or the end when there is no such.
    step: Option<usize>,
    looked: f64,
    /// Whether the command was copied, for this step.
    copied: bool,
    toolbox: Toolbox,
}

impl Setup {
    /// The guide to a goal, or one that asks for it first.
    pub fn new(goal: Option<&str>) -> Self {
        Self { goal: goal.and_then(|id| GOALS.iter().find(|goal| goal.id == id)), ..Self::default() }
    }

    /// Draws the dialog. Returns whether it stays open.
    pub fn ui(&mut self, ctx: &egui::Context, settings: &mut Settings) -> bool {
        self.toolbox.poll(ctx, settings);
        let mut open = true;
        let modal = egui::Modal::new(Id::new("setup")).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.heading(self.goal.map_or("Set up tools".into(), |goal| format!("Set up: {}", goal.name)));
            ui.add_space(8.0);
            ui.allocate_ui_with_layout(vec2(WIDTH, HEIGHT), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_min_size(vec2(WIDTH, HEIGHT));
                match self.goal {
                    None => self.goals(ui),
                    Some(goal) => self.guide(ui, settings, goal),
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| open = self.buttons(ui));
        });
        open && (self.toolbox.picker.is_some() || !modal.should_close())
    }

    /// The first question: what for.
    fn goals(&mut self, ui: &mut Ui) {
        ui.label("What do you want to do? Circuits, schematics and boards need nothing else.");
        ui.add_space(8.0);
        for goal in &GOALS {
            let missing = goal.tools.iter().filter(|id| !self.toolbox.is_there(id)).count();
            let known = goal.tools.iter().all(|id| self.toolbox.found.contains_key(id));
            ui.horizontal(|ui| {
                ui.set_min_height(38.0);
                if ui.add(egui::Button::new(goal.name).min_size(vec2(140.0, 28.0))).clicked() {
                    (self.goal, self.step) = (Some(goal), None);
                }
                ui.label(goal.about);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match (known, missing) {
                    (false, _) => _ = ui.weak("Looking…"),
                    (true, 0) => _ = ui.colored_label(theme::GOOD, "Ready"),
                    (true, missing) => _ = ui.colored_label(theme::WARN, format!("{missing} to set up")),
                });
            });
        }
    }

    fn guide(&mut self, ui: &mut Ui, settings: &mut Settings, goal: &'static Goal) {
        if self.step.is_none() {
            if goal.tools.iter().any(|id| !self.toolbox.found.contains_key(id)) {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Looking for what is there already…");
                });
                return;
            }
            // Right to the first that is missing.
            self.step = Some(goal.tools.iter().position(|id| !self.toolbox.is_there(id)).unwrap_or(goal.tools.len()));
        }
        let step = self.step.unwrap_or_default();
        ui.horizontal(|ui| {
            for (index, tool) in goal.tools.iter().filter_map(|id| tools::tool(id)).enumerate() {
                let colour = if self.toolbox.is_there(tool.id) { theme::GOOD } else { theme::WARN };
                let text = RichText::new(format!("{}  {}", index + 1, tool.name)).color(colour);
                if ui.selectable_label(step == index, text).clicked() {
                    self.go(index);
                }
            }
        });
        ui.separator();
        ui.add_space(8.0);
        match goal.tools.get(step).and_then(|id| tools::tool(id)) {
            Some(tool) => self.tool(ui, settings, tool),
            None => self.end(ui, goal),
        }
    }

    fn go(&mut self, step: usize) {
        (self.step, self.copied) = (Some(step), false);
    }

    /// One tool: whether it is there, and how to get it.
    fn tool(&mut self, ui: &mut Ui, settings: &mut Settings, tool: &'static Tool) {
        ui.label(tool.purpose);
        ui.add_space(8.0);
        let (word, colour, more) = self.toolbox.told(tool.id);
        ui.horizontal(|ui| {
            ui.colored_label(colour, RichText::new(word).strong());
            ui.add(egui::Label::new(RichText::new(more).weak()).wrap());
        });
        ui.add_space(12.0);
        if self.toolbox.is_there(tool.id) {
            ui.label("Nothing to do here. To use another one, say where it is:");
            ui.horizontal(|ui| self.toolbox.choose(ui, settings, tool));
            return;
        }
        // It may be there at any moment, without a click.
        let now = ui.input(|input| input.time);
        if self.toolbox.looking.is_none() && now - self.looked > AGAIN {
            self.looked = now;
            self.toolbox.look(ui.ctx(), vec![tool.id]);
        }
        ui.ctx().request_repaint_after(Duration::from_secs_f64(AGAIN));
        match tools::install(tool) {
            Some(command) => {
                ui.label("Install it with this command in a terminal:");
                ui.add_space(4.0);
                egui::Frame::NONE.fill(theme::CANVAS).inner_margin(8.0).show(ui, |ui| {
                    ui.set_width(WIDTH - 16.0);
                    ui.add(egui::Label::new(RichText::new(&command).monospace()).wrap().selectable(true));
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(command);
                        self.copied = true;
                    }
                    if self.copied {
                        ui.weak("Copied");
                    }
                    ui.hyperlink_to("Its page", tool.site);
                });
            }
            None => {
                ui.label("Get it from its page, and install it as that says:");
                ui.hyperlink(tool.site);
            }
        }
        ui.add_space(12.0);
        ui.label("If you have it already, say where it is:");
        ui.horizontal(|ui| self.toolbox.choose(ui, settings, tool));
        ui.add_space(12.0);
        ui.weak("This page notices by itself when it is there.");
    }

    fn end(&self, ui: &mut Ui, goal: &Goal) {
        let missing: Vec<&str> = goal
            .tools
            .iter()
            .filter(|id| !self.toolbox.is_there(id))
            .filter_map(|id| Some(tools::tool(id)?.name))
            .collect();
        if missing.is_empty() {
            ui.colored_label(theme::GOOD, RichText::new("All is there").strong());
            ui.add_space(8.0);
            ui.label(goal.then);
        } else {
            ui.colored_label(theme::WARN, RichText::new(format!("Still missing: {}", missing.join(", "))).strong());
            ui.add_space(8.0);
            ui.label("Come back at any time, from Settings, Tools. All else works without.");
        }
    }

    /// The way through the steps. Returns whether the dialog stays open.
    fn buttons(&mut self, ui: &mut Ui) -> bool {
        let mut open = true;
        let count = self.goal.map_or(0, |goal| goal.tools.len());
        let step = self.step;
        if self.goal.is_some() && ui.button("Back").clicked() {
            match step {
                Some(step) if step > 0 => self.go(step - 1),
                _ => (self.goal, self.step) = (None, None),
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match step.filter(|step| *step < count) {
            Some(step) => {
                let there = self.goal.is_some_and(|goal| self.toolbox.is_there(goal.tools[step]));
                if ui.button(if there { "Next" } else { "Skip" }).clicked() {
                    self.go(step + 1);
                }
                open = !ui.button("Close").clicked();
            }
            None => open = !ui.button("Close").clicked(),
        });
        open
    }
}
