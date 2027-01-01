//! The page of the settings for languages, and the note above the code that
//! tells what its language server lacks.

use cw_build::settings::Language as Choice;
use cw_core::tools;
use eframe::egui::{self, RichText, Ui, vec2};

use crate::settings::Settings;
use crate::theme;
use crate::workbench::Workbench;
use crate::workbench::code::{Help, usual};

/// The state of the page.
#[derive(Debug, Default)]
pub struct Page {
    /// The name of a language to add.
    name: String,
    /// What each server's place is, asked for once: the page is drawn often.
    found: std::collections::HashMap<String, bool>,
}

const NAMES: f32 = 110.0;

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// A field of a text that is empty for the usual. Returns whether it changed.
pub fn field(ui: &mut Ui, name: &str, text: &mut String, usual: &str, hint: &str) -> bool {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(vec2(NAMES, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(NAMES);
            ui.label(name);
        });
        let edit = egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace).hint_text(usual).desired_width(ui.available_width() - 8.0);
        ui.add(edit).on_hover_text(hint).changed()
    })
    .inner
}

impl Page {
    /// Draws it. Returns whether the guide to the servers is wanted.
    pub fn ui(&mut self, ui: &mut Ui, settings: &mut Settings) -> bool {
        let mut guide = false;
        ui.weak("The editor asks these programs for completion, errors, definitions and new names. An empty field is the usual.");
        ui.add_space(8.0);
        let known = cw_code::LANGUAGES.iter().filter(|language| language.id != "ecl").map(|language| (language.id.to_string(), Some(language)));
        let added = settings.languages.keys().filter(|id| !cw_code::LANGUAGES.iter().any(|language| language.id == **id));
        let all: Vec<(String, Option<&cw_code::Language>)> = known.chain(added.map(|id| (id.clone(), None))).collect();
        for (id, language) in all {
            let was = settings.languages.get(&id).cloned().unwrap_or_default();
            let mut choice = was.clone();
            let usual = usual(&id);
            let name = language.map_or(id.as_str(), |language| language.name);
            let (told, colour) = match (choice.server.as_deref().map(str::trim), usual) {
                (Some(""), _) => ("no server".to_string(), theme::FAINT),
                (None, None) => ("colours only".to_string(), theme::FAINT),
                (Some(named), _) => match *self.found.entry(named.to_string()).or_insert_with(|| tools::find(named).is_some()) {
                    true => (named.to_string(), theme::GOOD),
                    false => (format!("{named} is not found"), theme::WARN),
                },
                (None, Some((tool, _))) => match *self.found.entry(tool.id.to_string()).or_insert_with(|| tools::place(tool.id).is_some()) {
                    true => (tool.name.to_string(), theme::GOOD),
                    false => (format!("{} is not installed", tool.name), theme::WARN),
                },
            };
            let mut gone = false;
            let title = RichText::new(name).strong();
            let state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), ui.id().with(&id), false);
            let header = state.show_header(ui, |ui| {
                ui.label(title);
                ui.label(RichText::new(told).color(colour));
            });
            header.body(|ui| {
                let mut serves = choice.server.as_deref().is_none_or(|server| !server.trim().is_empty());
                if (usual.is_some() || !serves) && ui.checkbox(&mut serves, "Use a language server").changed() {
                    choice.server = if serves { None } else { Some(String::new()) };
                }
                if serves {
                    let mut server = choice.server.clone().unwrap_or_default();
                    let hint = "A program on the path, or where it is. It must speak the Language Server Protocol";
                    if field(ui, "Server", &mut server, usual.map_or("none", |(tool, _)| tool.program), hint) {
                        choice.server = Some(server).filter(|server| !server.trim().is_empty());
                    }
                    let mut args = choice.args.as_ref().map_or(String::new(), |args| args.join(" "));
                    let before = args.clone();
                    let plain = usual.filter(|_| choice.server.is_none()).map_or(String::new(), |(_, args)| args.join(" "));
                    let hint = "What it needs of the project, such as the commands of the build, is added to these";
                    if field(ui, "Arguments", &mut args, &plain, hint) {
                        // The space that is just typed is kept until a word follows.
                        let mut list = words(&args);
                        if args.ends_with(' ') && !before.ends_with(' ') {
                            list.push(String::new());
                        }
                        choice.args = Some(list).filter(|list| !list.is_empty());
                    }
                }
                let mut files = choice.files.as_ref().map_or(String::new(), |files| files.join(" "));
                let plain = language.map_or(String::new(), |language| language.endings.join(" "));
                if field(ui, "File types", &mut files, &plain, "The endings of its files, with spaces between") {
                    let mut list = words(&files);
                    if files.ends_with(' ') {
                        list.push(String::new());
                    }
                    choice.files = Some(list).filter(|list| !list.is_empty());
                }
                let mut formatter = choice.formatter.clone().unwrap_or_default();
                let hint = "A command that reads the code and writes it in order, such as  clang-format --assume-filename={file}";
                if field(ui, "Formatter", &mut formatter, if usual.is_some() { "the server" } else { "none" }, hint) {
                    choice.formatter = Some(formatter).filter(|line| !line.is_empty());
                }
                if language.is_none() {
                    let mut comment = choice.comment.clone().unwrap_or_default();
                    if field(ui, "Comment", &mut comment, "#", "What begins a comment up to the end of the line") {
                        choice.comment = Some(comment).filter(|comment| !comment.trim().is_empty());
                    }
                }
                ui.horizontal(|ui| {
                    if language.is_some() && ui.add_enabled(choice != Choice::default(), egui::Button::new("As usual")).clicked() {
                        choice = Choice::default();
                    }
                    gone = language.is_none() && ui.button("Remove").clicked();
                });
                ui.add_space(4.0);
            });
            if gone || language.is_some() && choice == Choice::default() {
                settings.languages.remove(&id);
            } else if choice != was {
                settings.languages.insert(id, choice);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.name).hint_text("zig").desired_width(140.0);
            let entered = ui.add(edit).lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
            let id = self.name.trim().to_lowercase();
            let sound = !id.is_empty() && id.chars().all(|c| c.is_alphanumeric() || "-_+#".contains(c)) && cw_code::Language::named(&id).is_none();
            let sound = sound && !settings.languages.contains_key(&id);
            if (ui.add_enabled(sound, egui::Button::new("Add a language")).clicked() || entered) && sound {
                settings.languages.insert(id.clone(), Choice { files: Some(vec![id]), ..Choice::default() });
                self.name.clear();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                guide = ui.button("Install servers").on_hover_text("The guide to clangd, rust-analyzer, Verible and the one for VHDL").clicked();
                if ui.button("Look again").clicked() {
                    self.found.clear();
                }
            });
        });
        if !settings.trusted.is_empty() {
            ui.add_space(14.0);
            ui.label(RichText::new("Projects whose commands may run").strong());
            ui.weak("Builds of their firmware, and servers that run parts of them, do not ask.");
            let mut gone = None;
            for (index, folder) in settings.trusted.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("Forget").clicked() {
                        gone = Some(index);
                    }
                    ui.monospace(folder.display().to_string());
                });
            }
            if let Some(index) = gone {
                settings.trusted.remove(index);
            }
        }
        guide
    }
}

/// The line above the code, when there is something to do for its language.
pub fn note(ui: &mut Ui, workbench: &mut Workbench) {
    let Some((text, help)) = workbench.help_note() else { return };
    let help = help.clone();
    let frame = egui::Frame::NONE.fill(theme::GROUND).inner_margin(egui::Margin::symmetric(10, 4));
    egui::TopBottomPanel::top(ui.id().with("language")).frame(frame).show_separator_line(false).show_inside(ui, |ui| {
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("Not now").clicked() {
                    workbench.hush();
                }
                match &help {
                    Help::Missing(_) => {
                        if ui.small_button("Set up").clicked() {
                            workbench.wants_setup = Some("languages");
                        }
                    }
                    Help::Untrusted(_) => {
                        if ui.small_button("Allow for this project").clicked() {
                            workbench.code.wants_trust = true;
                        }
                    }
                    Help::Server(_, None) => {
                        if ui.small_button("Start it again").clicked() {
                            workbench.restart_server();
                        }
                    }
                    Help::Server(..) | Help::Astray(_) | Help::None => {}
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(text).small().color(theme::FAINT)).truncate());
                });
            });
        });
    });
}
