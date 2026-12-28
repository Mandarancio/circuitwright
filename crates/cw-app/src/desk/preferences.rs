//! The dialog of the user's settings. What is changed there is in force at
//! once, and the window writes it.

use eframe::egui::{self, Event, Id, Key, KeyboardShortcut, Modifiers, RichText, Ui, vec2};

use super::{Command, keys, keys::Keys};
use crate::settings::{Editing, Settings};
use crate::theme;

/// The scales offered, in percent.
const SCALES: [u32; 7] = [75, 90, 100, 110, 125, 150, 200];

#[derive(Debug, Default, Clone, Copy, PartialEq)]
enum Tab {
    #[default]
    General,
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
    /// Whether the licence of EasyEDA is shown, to be accepted.
    licence: bool,
}

impl Preferences {
    /// Draws the dialog. Returns whether it stays open.
    pub fn ui(&mut self, ctx: &egui::Context, settings: &mut Settings, keys: &mut Keys) -> bool {
        self.catch(ctx, settings, keys);
        let mut open = true;
        let modal = egui::Modal::new(Id::new("settings")).show(ctx, |ui| {
            ui.set_width(560.0);
            ui.horizontal(|ui| {
                ui.heading("Settings");
                ui.add_space(12.0);
                for (tab, name) in [(Tab::General, "General"), (Tab::Keys, "Keys")] {
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        (self.tab, self.catching, self.word) = (tab, None, None);
                    }
                }
            });
            ui.add_space(10.0);
            ui.allocate_ui(vec2(560.0, 380.0), |ui| {
                ui.set_min_height(380.0);
                match self.tab {
                    Tab::General => self.licence |= general(ui, settings),
                    Tab::Keys => self.keys(ui, settings, keys),
                }
            });
            ui.add_space(8.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                open = !ui.button("Close").clicked();
            });
        });
        if self.licence {
            // Over the settings, which stay.
            if let Some(accepted) = super::shelf::licence(ctx) {
                self.licence = false;
                settings.easyeda |= accepted;
            }
            return true;
        }
        open && !modal.should_close()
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
        egui::ScrollArea::vertical().max_height(285.0).auto_shrink(false).show(ui, |ui| {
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
            let width = 190.0;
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
            ui.add_space(198.0);
            ui.weak(hint);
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
    row(ui, "Simulator", "The ngspice program: its name, or the path to it", &mut |ui| {
        ui.add(egui::TextEdit::singleline(&mut settings.ngspice_path).desired_width(300.0));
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
    ui.weak("The model of the assistant is chosen in its own view.");
    ui.add_space(4.0);
    ui.weak("circuitwright-cli sim and circuitwright-cli test on the command line use these as well.");
    licence
}
