//! The dialog of the user's settings. What is changed there is in force at
//! once, and the window writes it.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use cw_build::Carried;
use eframe::egui::{self, Event, Id, Key, KeyboardShortcut, Modifiers, RichText, Ui, vec2};

use super::setup::{Setup, Toolbox};
use super::{Command, keys, keys::Keys};
use crate::settings::{Editing, Settings};
use crate::layout::View;
use crate::theme;
use crate::workbench::Workbench;

/// The scales offered, in percent.
const SCALES: [u32; 7] = [75, 90, 100, 110, 125, 150, 200];

/// The width of the dialog, and of the names in it.
const WIDTH: f32 = 600.0;
const NAMES: f32 = 190.0;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    General,
    Checks,
    Languages,
    Build,
    Tools,
    Keys,
}

/// The dialog's state while it is open.
#[derive(Debug, Default)]
pub struct Preferences {
    tab: Tab,
    /// The command the next key pressed is for.
    catching: Option<Command>,
    /// What came of the last one.
    word: Option<String>,
    query: String,
    toolbox: Toolbox,
    languages: super::languages::Page,
    /// The guide that is open over this.
    setup: Option<Setup>,
    /// Whether the licence of EasyEDA is shown, to be accepted.
    licence: bool,
    /// What the project has for KiCad, read when it is first shown.
    carried: Option<Result<Carried, String>>,
    /// The system's dialog, while it asks for rules to import.
    picker: Option<Receiver<Option<PathBuf>>>,
    /// How the import went.
    imported: Option<Result<String, String>>,
}

impl Preferences {
    /// The dialog, with the checks in front.
    pub fn checks() -> Self {
        Self { tab: Tab::Checks, ..Self::default() }
    }

    /// Draws the dialog. Returns whether it stays open.
    pub fn ui(
        &mut self,
        ctx: &egui::Context,
        settings: &mut Settings,
        keys: &mut Keys,
        workbench: &mut Workbench,
        commands: &mut Vec<Command>,
    ) -> bool {
        self.catch(ctx, settings, keys);
        self.poll(ctx, workbench);
        let height = (ctx.screen_rect().height() - 170.0).clamp(160.0, 520.0);
        let mut open = true;
        let modal = egui::Modal::new(Id::new("settings")).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.horizontal(|ui| {
                ui.heading("Settings");
                ui.add_space(12.0);
                for (tab, name) in [(Tab::General, "General"), (Tab::Checks, "Checks"), (Tab::Languages, "Languages"), (Tab::Build, "Build"), (Tab::Tools, "Tools"), (Tab::Keys, "Keys")] {
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        (self.tab, self.catching, self.word) = (tab, None, None);
                    }
                }
            });
            ui.add_space(10.0);
            // As high for each of them, so that the dialog stays where it is.
            let down = egui::Layout::top_down(egui::Align::Min);
            ui.allocate_ui_with_layout(vec2(WIDTH, height), down, |ui| {
                ui.set_min_size(vec2(WIDTH, height));
                ui.set_max_height(height);
                let scroll = |id: &str| egui::ScrollArea::vertical().id_salt(id.to_string()).auto_shrink(false);
                match self.tab {
                    Tab::General => {
                        scroll("general").show(ui, |ui| self.licence |= general(ui, settings));
                    }
                    Tab::Checks => {
                        scroll("checks").show(ui, |ui| open = !self.checks_tab(ui, settings, workbench, commands));
                    }
                    Tab::Languages => {
                        if scroll("languages").show(ui, |ui| self.languages.ui(ui, settings)).inner {
                            self.setup = Some(Setup::new(Some("languages")));
                        }
                    }
                    Tab::Build => {
                        scroll("build").show(ui, |ui| super::builds::ui(ui, settings, workbench));
                    }
                    Tab::Tools => {
                        let wanted = scroll("tools").show(ui, |ui| self.toolbox.tab(ui, settings)).inner;
                        self.setup = wanted.map(|goal| Setup::new(Some(goal.id))).or(self.setup.take());
                    }
                    Tab::Keys => self.keys(ui, settings, keys),
                }
            });
            ui.add_space(10.0);
            let left = egui::Layout::right_to_left(egui::Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 24.0), left, |ui| {
                open &= !ui.button("Close").clicked();
            });
        });
        if let Some(mut setup) = self.setup.take() {
            // Over the settings, which stay and look anew after it.
            match setup.ui(ctx, settings) {
                true => self.setup = Some(setup),
                false => (self.toolbox, self.languages) = Default::default(),
            }
            return true;
        }
        if self.licence {
            // Over the settings, which stay.
            if let Some(accepted) = super::shelf::licence(ctx) {
                self.licence = false;
                settings.easyeda |= accepted;
            }
            return true;
        }
        // Not while the system's dialog is over it.
        open && (self.picker.is_some() || !modal.should_close())
    }

    /// What counts as an error, and what the project has for KiCad. Returns
    /// whether the dialog is to close, for a file that it opens.
    fn checks_tab(
        &mut self,
        ui: &mut Ui,
        settings: &mut Settings,
        workbench: &mut Workbench,
        commands: &mut Vec<Command>,
    ) -> bool {
        ui.strong("Strict check");
        ui.weak("For all your projects");
        ui.add_space(6.0);
        ui.checkbox(&mut settings.strict, "Connections without a track are errors");
        ui.weak("If not, they are only warnings in the list of problems. The command line does not go by this: use  circuitwright-cli check --strict");
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);
        ui.strong("KiCad's rules");
        let Some(entry) = workbench.first_file().map(Path::to_path_buf) else {
            ui.weak("Open a project of code to see its rules.");
            return false;
        };
        let folder = entry.parent().unwrap_or(Path::new(".")).to_path_buf();
        ui.weak(format!("For this project, {}", cw_build::find::name(&entry)));
        ui.add_space(6.0);
        let carried = self.carried.get_or_insert_with(|| Carried::of(&folder)).clone();
        let mut open = None;
        match &carried {
            Err(why) => {
                ui.colored_label(theme::BAD, why);
                if ui.button("Open kicad.toml").clicked() {
                    open = Some(cw_build::carried::SETTINGS);
                }
            }
            Ok(carried) => {
                let settings = &carried.settings;
                let severities = settings.board.len() + settings.schematic.len();
                let excluded = settings.excluded.len();
                let rows = [
                    ("Design rules", cw_build::carried::RULES, carried.rules.is_some(), format!("{}", carried.count())),
                    (
                        "Severities and exclusions",
                        cw_build::carried::SETTINGS,
                        severities + excluded > 0,
                        format!("{severities} and {excluded}"),
                    ),
                ];
                for (name, file, there, count) in rows {
                    ui.horizontal(|ui| {
                        ui.set_min_height(26.0);
                        let named = egui::Layout::left_to_right(egui::Align::Center);
                        ui.allocate_ui_with_layout(vec2(NAMES, 22.0), named, |ui| {
                            ui.set_min_width(NAMES);
                            ui.label(name);
                        });
                        if there {
                            ui.label(count);
                            if ui.button(format!("Open {file}")).clicked() {
                                open = Some(file);
                            }
                        } else {
                            ui.weak("None");
                        }
                    });
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let has = carried.as_ref().is_ok_and(|carried| *carried != Carried::default());
            let name = if has { "Replace with rules from KiCad…" } else { "Import rules from KiCad…" };
            let ready = self.picker.is_none() && carried.is_ok();
            if ui.add_enabled(ready, egui::Button::new(name)).clicked() {
                self.pick(ui.ctx());
            }
            if self.picker.is_some() {
                ui.spinner();
            }
        });
        match &self.imported {
            Some(Ok(told)) => _ = ui.colored_label(theme::GOOD, told),
            Some(Err(why)) => _ = ui.colored_label(theme::BAD, why),
            None => {}
        }
        ui.add_space(4.0);
        ui.weak(
            "Choose a .kicad_pro, for its design rules and severities, or a .kicad_dru, for the rules alone. \
             They are copied into this project; the KiCad project stays as it is. \
             The exclusions stay as they are here.",
        );
        ui.add_space(4.0);
        ui.weak(
            "The autorouter goes by the rules on clearance and track width, and a warning lists those \
             it does not understand. \u{201c}Check with KiCad\u{201d} goes by all of them.",
        );
        ui.add_space(8.0);
        ui.weak("To import a whole KiCad project instead, with its rules, choose File > Import a KiCad project.");
        if let Some(file) = open {
            workbench.open_path(folder.join(file));
            commands.push(Command::Show(View::Editor));
        }
        open.is_some()
    }

    /// Asks for the file to import with the system's own dialog.
    fn pick(&mut self, ctx: &egui::Context) {
        let dialog = rfd::FileDialog::new()
            .set_title("The KiCad project or the rules to import")
            .add_filter("KiCad projects and design rules", &["kicad_pro", "kicad_dru"]);
        let (sender, receiver) = channel();
        (self.picker, self.imported) = (Some(receiver), None);
        let ctx = ctx.clone();
        let ask = move || {
            let _ = sender.send(dialog.pick_file());
            ctx.request_repaint();
        };
        // macOS shows dialogs on the main thread only.
        if cfg!(target_os = "macos") {
            ask();
        } else {
            std::thread::spawn(ask);
        }
    }

    fn poll(&mut self, ctx: &egui::Context, workbench: &mut Workbench) {
        let Some(picker) = &self.picker else { return };
        let picked = match picker.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        self.picker = None;
        if let Some(from) = picked {
            self.import(&from, workbench);
        }
    }

    /// Takes the rules in `from` into the project.
    pub(super) fn import(&mut self, from: &Path, workbench: &mut Workbench) {
        let Some(folder) = workbench.first_file().and_then(Path::parent).map(Path::to_path_buf) else { return };
        let done = Carried::import(from, &folder);
        if done.is_ok() {
            // What KiCad said was by the rules before.
            workbench.kicad = Default::default();
            workbench.check_disk();
            workbench.refresh();
        }
        (self.imported, self.carried) = (Some(done), None);
    }

    /// Gives the key that is pressed to the command it is awaited for.
    fn catch(&mut self, ctx: &egui::Context, settings: &mut Settings, keys: &mut Keys) {
        let Some(command) = self.catching else { return };
        let caught = ctx.input_mut(|input| {
            let mut caught = None;
            input.events.retain(|event| match event {
                Event::Key { key, pressed: true, modifiers, .. } => {
                    caught = caught.or(Some((*key, *modifiers)));
                    false
                }
                Event::Key { .. } | Event::Text(_) => false,
                _ => true,
            });
            caught
        });
        let Some((key, held)) = caught else { return };
        let mut modifiers = Modifiers::NONE;
        if held.command || held.ctrl {
            modifiers = modifiers.plus(Modifiers::COMMAND);
        }
        modifiers.alt = held.alt;
        modifiers.shift = held.shift;
        let key = match key {
            Key::Escape if modifiers.is_none() => {
                self.catching = None;
                return;
            }
            Key::Backspace | Key::Delete if modifiers.is_none() => None,
            _ => Some(KeyboardShortcut::new(modifiers, key)),
        };
        if let Some((key, why)) = key.and_then(|key| Some((key, keys::refusal(&key)?))) {
            self.word = Some(format!("Not {}: {why}", keys::shown(ctx, &key)));
            return;
        }
        self.catching = None;
        let loser = keys.set(command, key);
        self.word = loser.map(|loser| format!("{} has no key now", loser.label()));
        settings.keys = keys.changes();
    }

    fn keys(&mut self, ui: &mut Ui, settings: &mut Settings, keys: &mut Keys) {
        ui.horizontal(|ui| {
            let field = egui::TextEdit::singleline(&mut self.query).hint_text("Filter");
            ui.add(field.desired_width(200.0));
            let changed = !settings.keys.is_empty();
            if ui.add_enabled(changed, egui::Button::new("All back to the usual")).clicked() {
                settings.keys.clear();
                *keys = Keys::new(&settings.keys).0;
                (self.catching, self.word) = (None, None);
            }
        });
        ui.add_space(4.0);
        let help = match (&self.word, self.catching) {
            (Some(word), _) => RichText::new(word).color(theme::PICKED),
            (None, Some(_)) => {
                RichText::new("Press the new key; Backspace for none, Escape to leave it").weak()
            }
            (None, None) => RichText::new("Click a key to change it").weak(),
        };
        ui.label(help);
        ui.add_space(4.0);
        let query = self.query.trim().to_lowercase();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for command in Command::keyed() {
                let label = command.label();
                if !label.to_lowercase().contains(&query) {
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.set_min_height(24.0);
                    ui.label(&label);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        let caught = self.catching == Some(command);
                        let text = match keys.of(command) {
                            _ if caught => "Press a key…".into(),
                            Some(key) => keys::shown(ui.ctx(), &key),
                            None => "—".into(),
                        };
                        let button = egui::Button::selectable(caught, text).frame(true);
                        if ui.add(button.min_size(vec2(130.0, 22.0))).clicked() {
                            self.catching = (!caught).then_some(command);
                            self.word = None;
                            // No field is to have what is pressed.
                            ui.memory_mut(|memory| memory.stop_text_input());
                        }
                        let usual = keys.of(command) == command.shortcut();
                        if !usual && ui.small_button("Usual").clicked() {
                            let loser = keys.set(command, command.shortcut());
                            self.word =
                                loser.map(|loser| format!("{} has no key now", loser.label()));
                            settings.keys = keys.changes();
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.weak("The keys of the KiCad sheet are in keymap.toml, beside the settings.");
        });
    }
}

/// Returns whether the licence of EasyEDA is to be shown.
fn general(ui: &mut Ui, settings: &mut Settings) -> bool {
    let mut licence = false;
    let row = |ui: &mut Ui, name: &str, hint: &str, control: &mut dyn FnMut(&mut Ui)| {
        ui.horizontal(|ui| {
            ui.set_min_height(26.0);
            let width = NAMES;
            ui.allocate_ui_with_layout(
                vec2(width, 22.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.set_min_width(width);
                    ui.label(name);
                },
            );
            control(ui);
        });
        ui.horizontal(|ui| {
            ui.add_space(NAMES + 8.0);
            ui.add(egui::Label::new(RichText::new(hint).weak()).wrap());
        });
        ui.add_space(8.0);
    };
    row(ui, "Size of the window's contents", "Also Ctrl with + and -", &mut |ui| {
        let percent = |scale: f32| (scale * 100.0).round() as u32;
        let now = format!("{} %", percent(settings.scale));
        egui::ComboBox::from_id_salt("scale").selected_text(now).show_ui(ui, |ui| {
            for scale in SCALES {
                let picked = percent(settings.scale) == scale;
                if ui.selectable_label(picked, format!("{scale} %")).clicked() {
                    settings.scale = scale as f32 / 100.0;
                }
            }
        });
    });
    row(ui, "Size of the code", "", &mut |ui| {
        ui.add(egui::Slider::new(&mut settings.code_size, 8.0..=32.0).step_by(0.5).suffix(" pt"));
    });
    row(ui, "Editing", "The code editor works like this one; Vim and Helix have modes", &mut |ui| {
        for (editing, name) in Editing::ALL {
            ui.selectable_value(&mut settings.editing, editing, name);
        }
    });
    let hint = "The schematic, the PCB and the 3D view move to the part picked in one of them or in the code";
    row(ui, "Follow", hint, &mut |ui| {
        ui.checkbox(&mut settings.follow, "Move to the part picked");
        ui.add_enabled(settings.follow, egui::Checkbox::new(&mut settings.follow_zoom, "Zoom as well"));
    });
    row(ui, "Unsaved files", "Firmware and designs of FPGAs are built from the disk. If not, you are asked each time", &mut |ui| {
        ui.checkbox(&mut settings.save_before_build, "Always save before building");
    });
    row(ui, "Temperature around the board", "Where the thermal estimate starts from", &mut |ui| {
        let range = -55.0..=150.0;
        ui.add(egui::DragValue::new(&mut settings.ambient_c).range(range).suffix(" °C").speed(0.5));
    });
    row(ui, "EasyEDA's library", "Fetch symbols, footprints and 3D models for parts on sale", &mut |ui| {
        // Only turned on by accepting the licence.
        let mut on = settings.easyeda;
        if ui.checkbox(&mut on, "I accept its licence").changed() {
            licence = on;
            settings.easyeda &= on;
        }
        licence |= ui.link("Read it").clicked();
    });
    ui.weak("The simulator and the other programs have a tab of their own; the model of the assistant is chosen in its own view.");
    ui.add_space(4.0);
    ui.weak("circuitwright-cli sim and circuitwright-cli test on the command line use these as well.");
    licence
}
