//! The talk with the assistant: the settings of the model, the questions
//! and answers, the changes to decide on, and the line to write in.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{
    self, Color32, FontId, Id, Key, KeyboardShortcut, Margin, Modifiers, RichText, Ui, vec2,
};
use cw_ai::Kind;
use cw_core::tools;
use cw_ai::answer::thoughts;
use cw_ai::answer::{Piece, pieces};
use cw_ai::diff::{Hunk, Line, count};

use super::editor::Highlighter;
use super::icons::{self, Icon};
use super::rich;
use crate::assistant::{Assistant, Decision, Origin, Progress, Proposal};
use crate::theme;
use crate::workbench::Workbench;

/// What one can begin with.
const STARTERS: [&str; 3] = [
    "Explain this circuit",
    "Look for mistakes in this circuit",
    "Add a decoupling capacitor to the supply",
];
/// The sizes of a context to choose from, in tokens.
const CONTEXTS: [usize; 6] = [8_192, 16_384, 32_768, 65_536, 131_072, 262_144];
/// Models to begin with: the name at Ollama, the gigabytes to fetch, and the
/// memory that it wants.
const MODELS: [(&str, &str, &str); 3] = [("qwen3:4b", "2.5", "6"), ("qwen3:8b", "5.2", "10"), ("gpt-oss:20b", "14", "18")];
/// The most lines of a diff shown at first.
const DIFF_LINES: usize = 60;

/// What a button under a change asks for.
enum Wish {
    Take(usize),
    Refuse(usize),
    Undo(usize),
}

/// The controls in the area's header.
pub fn controls(ui: &mut Ui, assistant: &mut Assistant) {
    let model = &assistant.provider.model;
    let name = if model.is_empty() { "No model" } else { model.as_str() };
    let label = ui.selectable_label(assistant.setup, name);
    if label.on_hover_text("Choose the model and where it runs").clicked() {
        assistant.setup = !assistant.setup;
    }
    if !assistant.turns.is_empty()
        && ui.button("New chat").on_hover_text("Forget this talk").clicked()
    {
        assistant.clear();
        assistant.focus = true;
    }
}

/// Draws the view over all of `ui`.
pub fn show(
    ui: &mut Ui,
    assistant: &mut Assistant,
    workbench: &mut Workbench,
    highlighter: &Highlighter,
) {
    let frame = egui::Frame::NONE.inner_margin(Margin::symmetric(10, 8));
    frame.show(ui, |ui| {
        if assistant.setup {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| setup(ui, assistant, workbench));
            return;
        }
        let id = ui.id();
        egui::TopBottomPanel::bottom(id.with("ask"))
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .show_inside(ui, |ui| ask(ui, assistant, workbench));
        let mut wish = None;
        egui::ScrollArea::vertical().auto_shrink(false).stick_to_bottom(true).show(ui, |ui| {
            ui.set_max_width(ui.available_width() - 6.0);
            if assistant.turns.is_empty() {
                starters(ui, assistant, workbench);
            }
            for turn in 0..assistant.turns.len() {
                ui.push_id(turn, |ui| talk(ui, assistant, turn, workbench, highlighter, &mut wish));
            }
        });
        match wish {
            Some(Wish::Take(turn)) => assistant.take(turn, workbench),
            Some(Wish::Refuse(turn)) => assistant.refuse(turn),
            Some(Wish::Undo(turn)) => assistant.undo(turn, workbench),
            None => {}
        }
    });
}

// ----- the settings ---------------------------------------------------------

fn setup(ui: &mut Ui, assistant: &mut Assistant, workbench: &mut Workbench) {
    ui.heading("The model to talk to");
    ui.add_space(2.0);
    ui.label(
        "The assistant explains the circuit and proposes changes to the code, which you take or \
         not. The model runs on this computer with Ollama, or on a server that speaks OpenAI's \
         protocol, such as LM Studio, llama.cpp or a service on the internet.",
    );
    ui.add_space(8.0);
    if let Some(error) = &assistant.error {
        ui.colored_label(theme::BAD, error);
        ui.add_space(4.0);
    }

    let width = (ui.available_width() - 110.0).clamp(120.0, 420.0);
    egui::Grid::new("model").num_columns(2).spacing(vec2(10.0, 8.0)).show(ui, |ui| {
        ui.label("Server");
        ui.horizontal(|ui| {
            for (kind, name) in [(Kind::Ollama, "Ollama"), (Kind::OpenAi, "OpenAI-compatible")] {
                let chosen = assistant.provider.kind == kind;
                if ui.selectable_label(chosen, name).clicked() && !chosen {
                    assistant.set_kind(kind);
                }
            }
        });
        ui.end_row();

        ui.label("Address");
        ui.add(egui::TextEdit::singleline(&mut assistant.provider.url).desired_width(width));
        ui.end_row();

        ui.label("Key");
        let key = egui::TextEdit::singleline(&mut assistant.provider.key);
        ui.add(key.password(true).hint_text("if the server wants one").desired_width(width))
            .on_hover_text("Kept in a file that only you can read. Or set CIRCUITWRIGHT_AI_KEY.");
        ui.end_row();

        ui.label("Model");
        ui.horizontal(|ui| {
            let model = egui::TextEdit::singleline(&mut assistant.provider.model);
            ui.add(model.hint_text("its name").desired_width(width - 90.0));
            if assistant.listing() {
                ui.spinner();
            } else if ui.button("Find models").clicked() {
                assistant.list_models();
            }
        });
        ui.end_row();

        ui.label("Context");
        ui.horizontal(|ui| {
            let context = &mut assistant.provider.context;
            egui::ComboBox::from_id_salt("context")
                .selected_text(format!("{} tokens", *context))
                .show_ui(ui, |ui| {
                    for size in CONTEXTS {
                        ui.selectable_value(context, size, format!("{size} tokens"));
                    }
                });
            ui.weak("for the code, the talk and the answer");
        });
        ui.end_row();

        ui.label("Web");
        ui.checkbox(&mut assistant.provider.web, "May search it and fetch data sheets").on_hover_text(
            "Its words go to DuckDuckGo, or the part's name to LCSC. Data sheets are kept in the \
             project's folder datasheets. It fetches only what you, the project or a result named.",
        );
        ui.end_row();
    });

    let mut looks_again = false;
    match &assistant.models {
        Some(Ok(models)) if models.is_empty() => {
            ui.add_space(4.0);
            ui.colored_label(theme::WARN, "The server is there, but has no models yet.");
        }
        Some(Ok(models)) => {
            ui.add_space(4.0);
            ui.weak("On the server:");
            ui.horizontal_wrapped(|ui| {
                for model in models {
                    ui.selectable_value(&mut assistant.provider.model, model.clone(), model);
                }
            });
        }
        Some(Err(error)) => {
            ui.add_space(4.0);
            ui.colored_label(theme::BAD, error);
            if assistant.provider.kind == Kind::Ollama && assistant.provider.is_local() {
                ui.horizontal(|ui| {
                    if tools::place(tools::OLLAMA).is_none() {
                        ui.weak("Ollama is not found here.");
                        if ui.button("Set it up…").clicked() {
                            workbench.wants_setup = Some("assistant");
                        }
                    } else {
                        ui.weak("Ollama is there, but does not run.");
                        let start = ui.button("Start it").on_hover_text("Runs `ollama serve` until you log out");
                        if start.clicked() {
                            let mut serve = tools::command(tools::OLLAMA);
                            let quiet = || std::process::Stdio::null();
                            match serve.arg("serve").stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn() {
                                Ok(_) => looks_again = true,
                                Err(why) => assistant.error = Some(format!("Ollama does not start: {why}")),
                            }
                        }
                    }
                });
            }
        }
        None => {}
    }
    if looks_again {
        // The listing waits for it.
        assistant.list_models_soon();
    }
    if assistant.provider.kind == Kind::Ollama && assistant.provider.is_local() && matches!(assistant.models, Some(Ok(_))) {
        fetch(ui, assistant);
    }

    ui.add_space(8.0);
    if !assistant.provider.is_local() {
        let host = assistant.provider.host();
        ui.colored_label(theme::WARN, format!("Your code and questions are sent to {host}."));
        if !assistant.provider.url.trim().starts_with("https://") {
            ui.colored_label(theme::WARN, "The way there is not encrypted, nor is the key.");
        }
        ui.add_space(4.0);
    }
    let ready = !assistant.provider.model.trim().is_empty();
    if ui.add_enabled(ready, egui::Button::new("Done").min_size(vec2(84.0, 26.0))).clicked() {
        assistant.setup = false;
        assistant.focus = true;
    }
    if assistant.trying() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.weak("Asking it something small. The first answer takes longest, for the model is loaded…");
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    } else if ready && ui.button("Try it").on_hover_text("Asks the model one small question, without your code").clicked() {
        assistant.attempt();
    }
    match &assistant.tried {
        Some(Ok(answer)) => {
            ui.colored_label(theme::GOOD, "It answers:");
            ui.label(answer);
        }
        Some(Err(why)) => _ = ui.colored_label(theme::BAD, why),
        None => {}
    }
    // Once a field is finished, not at every key.
    if !ui.ctx().wants_keyboard_input() {
        assistant.keep_settings();
    }
}

/// The way to a model of Ollama's library.
fn fetch(ui: &mut Ui, assistant: &mut Assistant) {
    ui.add_space(8.0);
    if let Some(fetching) = &assistant.fetching {
        let mut stop = false;
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(format!("Fetching {}", fetching.model));
            stop = ui.button("Stop").on_hover_text("The next time goes on from here").clicked();
        });
        match fetching.part {
            Some(part) => _ = ui.add(egui::ProgressBar::new(part as f32).show_percentage().desired_width(320.0)),
            None => _ = ui.weak(&fetching.told),
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        if stop {
            assistant.fetching = None;
        }
        return;
    }
    ui.weak("Fetch a model, by what the computer has room for:");
    let mut wanted = None;
    ui.horizontal_wrapped(|ui| {
        for (name, size, needs) in MODELS {
            let hint = format!("{size} GB to fetch. Wants about {needs} GB of memory, best that of a graphics card");
            if ui.button(format!("{name}  {size} GB")).on_hover_text(hint).clicked() {
                wanted = Some(name);
            }
        }
        ui.hyperlink_to("Others", "https://ollama.com/library");
    });
    if let Some(name) = wanted {
        assistant.fetch(name);
    }
}

// ----- writing --------------------------------------------------------------

fn ask(ui: &mut Ui, assistant: &mut Assistant, workbench: &Workbench) {
    ui.add_space(6.0);
    let busy = assistant.busy();
    let mut send = false;
    ui.horizontal(|ui| {
        let newline = KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter);
        let lines = assistant.input.lines().count().clamp(2, 8);
        let field = egui::TextEdit::multiline(&mut assistant.input)
            .id(ui.id().with("input"))
            .hint_text("Ask about the circuit, or for a change")
            .return_key(newline)
            .desired_rows(lines)
            .margin(vec2(8.0, 6.0))
            .desired_width(ui.available_width() - 80.0);
        let field = ui.add(field);
        if std::mem::take(&mut assistant.focus) {
            field.request_focus();
        }
        let enter = |input: &egui::InputState| {
            input.key_pressed(Key::Enter) && !input.modifiers.shift
        };
        send = field.has_focus() && ui.input(enter);
        let size = vec2(56.0, 28.0);
        if busy {
            if ui.add(egui::Button::new("Stop").min_size(size)).clicked() {
                assistant.stop();
            }
        } else {
            let label = RichText::new("Send").color(Color32::WHITE);
            let button = egui::Button::new(label).fill(theme::ACCENT.gamma_multiply(0.8));
            let ready = !assistant.input.trim().is_empty();
            send |= ui.add_enabled(ready, button.min_size(size)).clicked();
        }
    });
    let provider = &assistant.provider;
    let place = if provider.is_local() {
        "Runs on this computer".to_owned()
    } else {
        format!("The code and the talk are sent to {}", provider.host())
    };
    ui.label(RichText::new(format!("{place}. Shift+Enter for a new line")).small().weak());
    if send {
        assistant.send(workbench);
    }
}

fn starters(ui: &mut Ui, assistant: &mut Assistant, workbench: &Workbench) {
    ui.add_space(12.0);
    ui.label("Ask about the circuit in the editor, or say what to change. To begin with:");
    ui.add_space(4.0);
    for starter in STARTERS {
        if ui.button(starter).clicked() {
            assistant.input = starter.into();
            assistant.send(workbench);
        }
    }
}

// ----- the talk -------------------------------------------------------------

fn talk(
    ui: &mut Ui,
    assistant: &mut Assistant,
    index: usize,
    workbench: &Workbench,
    highlighter: &Highlighter,
    wish: &mut Option<Wish>,
) {
    let can_undo = assistant.can_undo(index, workbench);
    let turn = &mut assistant.turns[index];
    ui.add_space(6.0);
    match &turn.origin {
        Origin::Repair => {
            ui.collapsing(RichText::new("The change did not work: asked for a better one").weak(), |ui| {
                ui.weak(&turn.question);
            });
        }
        Origin::Tools(used) => {
            for (number, used) in used.iter().enumerate() {
                let title = RichText::new(&used.what).weak();
                egui::CollapsingHeader::new(title).id_salt(("used", number)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&used.result).small()).selectable(true).wrap());
                });
            }
        }
        Origin::User => {
        let frame = egui::Frame::NONE.fill(theme::HEADER).corner_radius(6);
        frame.inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(egui::Label::new(&turn.question).selectable(true).wrap());
        });
        }
    }
    ui.add_space(4.0);
    // Some servers send it apart, others in the answer.
    let reasoned = if turn.thoughts.is_empty() { thoughts(&turn.answer) } else { turn.thoughts.trim() };
    if !reasoned.is_empty() {
        let title = RichText::new("Reasoning").weak();
        egui::CollapsingHeader::new(title).id_salt("reasoning").show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(reasoned).weak()).selectable(true).wrap());
        });
    }

    let writing = turn.progress == Progress::Writing;
    let parts = pieces(&turn.answer);
    let nothing = parts.is_empty();
    for (number, piece) in parts.into_iter().enumerate() {
        if number > 0 {
            ui.add_space(8.0);
        }
        match piece {
            Piece::Text(text) => rich::show(ui, &text, highlighter),
            // Told by the change below.
            Piece::Code { file: Some(_), closed: true, .. } if turn.proposal.is_some() => {}
            Piece::Code { file: Some(file), text, closed: false } if writing => {
                ui.weak(format!("Writing {file}: {} lines", text.lines().count()));
            }
            // What came of it is below.
            Piece::Call { .. } => {}
            Piece::Code { text, .. } => {
                ui.push_id(number, |ui| rich::code(ui, &text, "ecl", highlighter));
            }
        }
    }
    match &turn.progress {
        Progress::Writing => {
            ui.horizontal(|ui| {
                ui.spinner();
                if nothing && !reasoned.is_empty() {
                    ui.weak("Reasoning");
                } else if nothing {
                    ui.weak("Thinking. The first answer takes longer: the model has to be loaded");
                }
            });
        }
        Progress::Using(what) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(what);
            });
        }
        Progress::Broken(why) => _ = ui.colored_label(theme::WARN, *why),
        Progress::Failed(error) => _ = ui.colored_label(theme::BAD, error),
        Progress::Done if nothing => _ = ui.weak("The model said nothing"),
        Progress::Done => {}
    }
    if let Some(proposal) = &mut turn.proposal {
        self::proposal(ui, proposal, index, can_undo, workbench, wish);
    }
    ui.add_space(6.0);
}

fn proposal(
    ui: &mut Ui,
    proposal: &mut Proposal,
    turn: usize,
    can_undo: bool,
    workbench: &Workbench,
    wish: &mut Option<Wish>,
) {
    let open = proposal.decision == Decision::Open;
    if proposal.decision == Decision::Replaced {
        ui.weak("This change was replaced by a later one");
        return;
    }
    let edge = if open { theme::ACCENT.gamma_multiply(0.6) } else { theme::GRID };
    let frame = egui::Frame::NONE.fill(theme::CANVAS).corner_radius(6);
    frame.stroke((1.0, edge)).inner_margin(Margin::same(8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        for (number, change) in proposal.changes.iter_mut().enumerate() {
            // Once it is taken there is no difference left to show.
            if !open {
                ui.monospace(&change.name);
                continue;
            }
            let outdated = change.outdated(workbench);
            let new = change.is_new();
            let name = change.name.clone();
            let hunks = change.hunks(workbench);
            let (more, less) = count(hunks);
            ui.horizontal(|ui| {
                ui.monospace(RichText::new(name).color(Color32::WHITE));
                if new {
                    ui.weak("new file");
                }
                ui.monospace(RichText::new(format!("+{more}")).color(theme::GOOD));
                ui.monospace(RichText::new(format!("−{less}")).color(theme::BAD));
            });
            if outdated {
                ui.colored_label(
                    theme::WARN,
                    "You have edited this file since. The change takes those edits back, as shown.",
                );
            }
            ui.push_id(number, |ui| difference(ui, hunks));
            ui.add_space(4.0);
        }
        if open && !proposal.problems.is_empty() {
            ui.colored_label(theme::BAD, "The project would have problems with it:");
            for problem in proposal.problems.iter().take(6) {
                ui.label(problem);
            }
            ui.add_space(4.0);
        }
        ui.horizontal(|ui| match &proposal.decision {
            Decision::Open => {
                if !proposal.changes.is_empty() {
                    let sound = proposal.problems.is_empty();
                    let label = if sound { "Accept" } else { "Accept anyway" };
                    let mut button = egui::Button::new(RichText::new(label).color(Color32::WHITE));
                    if sound {
                        button = button.fill(theme::ACCENT.gamma_multiply(0.8));
                    }
                    let hint = "Puts it in the editor; nothing is saved yet";
                    if ui.add(button).on_hover_text(hint).clicked() {
                        *wish = Some(Wish::Take(turn));
                    }
                }
                if ui.button("Reject").clicked() {
                    *wish = Some(Wish::Refuse(turn));
                }
            }
            Decision::Taken(_) => {
                let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), egui::Sense::hover());
                let tick = Icon::View(crate::layout::View::Tests);
                icons::paint(ui.painter(), rect.center(), 11.0, tick, theme::GOOD);
                ui.label("Accepted");
                if can_undo && ui.button("Undo").clicked() {
                    *wish = Some(Wish::Undo(turn));
                }
            }
            _ => _ = ui.weak("Rejected"),
        });
    });
}

/// The changed lines in their colours, all of them only when asked.
fn difference(ui: &mut Ui, hunks: &[Hunk]) {
    let total: usize = hunks.iter().map(|hunk| hunk.lines.len()).sum();
    let all_id: Id = ui.id().with("all");
    let mut all = ui.data(|data| data.get_temp(all_id).unwrap_or(false));
    let mut left = if all { usize::MAX } else { DIFF_LINES };
    let mut job = LayoutJob::default();
    let font = FontId::monospace(12.0);
    let mut line = |text: String, colour: Color32, background: Color32| {
        let format = TextFormat { font_id: font.clone(), color: colour, background, ..Default::default() };
        job.append(&text, 0.0, format);
    };
    for (index, hunk) in hunks.iter().enumerate() {
        if left == 0 {
            break;
        }
        if index > 0 || hunk.first_line > 1 {
            line(format!("line {}\n", hunk.first_line), theme::FAINT, Color32::TRANSPARENT);
        }
        for changed in hunk.lines.iter().take(left) {
            match changed {
                Line::Same(text) => line(format!("  {text}\n"), theme::FAINT, Color32::TRANSPARENT),
                Line::Gone(text) => {
                    line(format!("- {text}\n"), theme::BAD, theme::BAD.gamma_multiply(0.12));
                }
                Line::New(text) => {
                    line(format!("+ {text}\n"), theme::GOOD, theme::GOOD.gamma_multiply(0.12));
                }
            }
        }
        left = left.saturating_sub(hunk.lines.len());
    }
    job.wrap.max_width = f32::INFINITY;
    egui::ScrollArea::horizontal().show(ui, |ui| {
        ui.add(egui::Label::new(job).selectable(true).extend());
    });
    if !all && total > DIFF_LINES && ui.button(format!("Show all {total} lines")).clicked() {
        all = true;
        ui.data_mut(|data| data.insert_temp(all_id, all));
    }
}
