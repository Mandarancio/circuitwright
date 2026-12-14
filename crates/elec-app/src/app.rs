//! The egui window: a workbench — a file tree on the left, the DSL code
//! editor in the middle, the schematic canvas below it — over the [`Shell`].
//!
//! Every keystroke that changes the buffer re-parses it: diagnostics land
//! in the gutter and the problems panel, and a clean parse lowers to the
//! schematic the canvas draws.

use eframe::egui;
use egui::{Event, Key as EguiKey, Modifiers, ViewportCommand};
use egui_extras::syntax_highlighting::{CodeTheme, SyntectSettings, highlight_with};

use elec_app::key::Key;
use elec_app::shell::Shell;
use elec_app::view;
use elec_app::workbench::Workbench;

/// The window's minimum size in logical pixels.
const INNER_SIZE: [f32; 2] = [1200.0, 800.0];

/// The `.ecl` grammar, compiled once from the bundled sublime-syntax file.
const ECL_SYNTAX: &str = include_str!("../grammars/ecl.sublime-syntax");

/// The syntax highlighter: the theme and a syntax set holding the `.ecl`
/// grammar on top of syntect's defaults.
struct Highlighter {
    theme: CodeTheme,
    settings: SyntectSettings,
}

impl Highlighter {
    fn new(ctx: &egui::Context) -> Self {
        let mut settings = SyntectSettings::default();
        // The default set cannot gain a syntax after the fact, so the
        // bundled `.ecl` grammar is compiled into a set of its own; the
        // highlighter looks the language up by name, and a broken bundle
        // degrades to no highlighting rather than panicking.
        if let Ok(grammar) = syntect::parsing::SyntaxDefinition::load_from_str(ECL_SYNTAX, true, None)
        {
            let mut builder = syntect::parsing::SyntaxSetBuilder::new();
            builder.add(grammar);
            settings.ps = builder.build();
        }
        Self {
            theme: egui_extras::syntax_highlighting::CodeTheme::from_memory(ctx, &ctx.style()),
            settings,
        }
    }

    /// The syntect language name for a file, from [`Workbench`]'s rule:
    /// `ecl` for `.ecl` files, `rust` for everything else.
    fn language_for(path: Option<&std::path::Path>) -> &'static str {
        path.map(elec_app::workbench::language_for).unwrap_or("rust")
    }
}

/// The default height of the problems panel, in points.
const PROBLEMS_HEIGHT: f32 = 120.0;

/// Shows the workbench in a window until the user quits. A pure `.ecl`
/// project has no canvas shell.
pub fn run(title: String, shell: Option<Shell>, workbench: Workbench) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size(INNER_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        &title,
        options,
        Box::new(move |_cc| {
            Ok(Box::new(App {
                shell,
                workbench,
                highlighter: None,
                last_autosave: None,
                last_saved_ratio: None,
            }))
        }),
    )
}

/// The window: the workbench's three columns and, when the project has
/// one, the shell's canvas.
struct App {
    shell: Option<Shell>,
    workbench: Workbench,
    /// The syntax highlighter, built on the first frame with the context.
    highlighter: Option<Highlighter>,
    /// Window time of the last autosave, so frames in between do nothing.
    last_autosave: Option<f64>,
    /// The last split ratio saved to the settings file, so unchanged
    /// frames do not write the file.
    last_saved_ratio: Option<f32>,
}

/// How long the window waits between two autosaves, in seconds.
const AUTOSAVE_PERIOD: f64 = 60.0;

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.autosave(ctx);
        self.keys(ctx);
        if self.highlighter.is_none() {
            self.highlighter = Some(Highlighter::new(ctx));
        }
        let hl = self.highlighter.take().unwrap();
        workbench_ui(ctx, &mut self.workbench, &hl);
        self.highlighter = Some(hl);
        // Persist the split ratio when the user drags the divider.
        if self.last_saved_ratio != Some(self.workbench.split_ratio) {
            self.last_saved_ratio = Some(self.workbench.split_ratio);
            persist_settings(&self.workbench);
        }
        // The canvas, drawn by the existing view, when there is one.
        if let Some(shell) = self.shell.as_mut() {
            view::ui(shell, ctx);
        }
    }
}

impl App {
    /// Autosaves the shell every [`AUTOSAVE_PERIOD`] of window time, a
    /// save at most, the last one remembered so frames in between do
    /// nothing. A pure project has nothing to autosave.
    fn autosave(&mut self, ctx: &egui::Context) {
        let Some(shell) = self.shell.as_mut() else {
            return;
        };
        let time = ctx.input(|i| i.time);
        if self
            .last_autosave
            .is_none_or(|last| time - last >= AUTOSAVE_PERIOD)
        {
            shell.autosave_tick(elec_app::autosave::now());
            self.last_autosave = Some(time);
        }
    }

    /// Feeds every key press of this frame to the shell.
    fn keys(&mut self, ctx: &egui::Context) {
        let Some(shell) = self.shell.as_mut() else {
            return;
        };
        let events: Vec<Event> = ctx.input(|i| i.events.clone());
        let quit = events.iter().any(|event| {
            translate(event).is_some_and(|key| {
                let action = shell.key(key);
                action.is_some() && shell.wants_quit()
            })
        });
        if quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// Writes the workbench's split ratio to the settings file. A failure is
/// reported on stderr and otherwise ignored: the application keeps running.
fn persist_settings(workbench: &Workbench) {
    // Keep the rest of the settings (the ngspice path, for one) as they
    // are: only the split ratio is the workbench's to write.
    let mut settings = elec_app::settings::Settings::load().unwrap_or_default();
    settings.split_ratio = workbench.split_ratio;
    let path = elec_app::settings::Settings::default_path();
    if let Err(error) = settings.save_to(&path) {
        eprintln!("elec-agent: {error}");
    }
}

/// Draws the three columns: the file tree, the code editor and its
/// problems panel, and the AI chat placeholder.
fn workbench_ui(
    ctx: &egui::Context,
    workbench: &mut Workbench,
    highlighter: &Highlighter,
) {
    // Left: the file tree.
    egui::SidePanel::left("file_tree")
        .resizable(true)
        .default_width(220.0)
        .show(ctx, |ui| {
            file_tree(ui, workbench);
        });

    // Right: the AI chat placeholder.
    if workbench.chat_open {
        egui::SidePanel::right("chat")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                chat(ui, workbench);
            });
    }

    // Bottom: the problems panel.
    if !workbench.diagnostics.is_empty() {
        egui::TopBottomPanel::bottom("problems")
            .resizable(true)
            .default_height(PROBLEMS_HEIGHT)
            .show(ctx, |ui| {
                problems(ui, workbench);
            });
    }

    // Top: the tab bar.
    egui::TopBottomPanel::top("tabs").show(ctx, |ui| {
        tabs(ui, workbench);
    });

    // Bottom: the simulation plot, once a run has been asked for.
    if workbench.sim.plot.is_some() {
        egui::TopBottomPanel::bottom("plot")
            .resizable(true)
            .default_height(240.0)
            .show(ctx, |ui| {
                if let Some(plot) = &mut workbench.sim.plot {
                    ui.horizontal(|ui| {
                        ui.strong("Simulation");
                        ui.separator();
                        ui.label(elec_app::sim::status_line(plot));
                        if !workbench.sim.thermal_status.ngspice.is_empty() {
                            ui.separator();
                            ui.label(format!("ngspice: {}", workbench.sim.thermal_status.ngspice));
                        }
                    });
                    ui.separator();
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        elec_app::sim::plot_ui(ui, plot);
                    });
                }
            });
    }

    // Bottom: the thermal table, once a run has been asked for.
    if workbench.sim.thermal_shown {
        egui::TopBottomPanel::bottom("thermal")
            .resizable(true)
            .default_height(180.0)
            .show(ctx, |ui| {
                if let Some(error) = &workbench.sim.thermal_status.error {
                    ui.colored_label(egui::Color32::RED, format!("ngspice error: {error}"));
                }
                egui::ScrollArea::vertical().show(ui, |ui| {
                    elec_app::sim::thermal_ui(ui, workbench.sim.thermal.as_ref());
                });
            });
    }

    // Bottom: the test results, once a test run has been asked for.
    if workbench.sim.tests_shown {
        egui::TopBottomPanel::bottom("tests")
            .resizable(true)
            .default_height(160.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    elec_app::sim::tests_ui(ui, &workbench.sim.test_outcomes);
                });
            });
    }

    // Middle: the code editor on top, canvas below, with an explicit
    // drag handle between them. egui's own panel resize state would
    // override the ratio every frame, so the ratio is the single source
    // of truth and the handle drives it.
    egui::CentralPanel::default().show(ctx, |ui| {
        let total = ui.available_height();
        let editor_height = total * workbench.split_ratio;
        let width = ui.min_rect().width();

        // The editor pane, sized by the ratio.
        let editor_rect =
            egui::Rect::from_min_size(ui.min_rect().min, egui::vec2(width, editor_height));
        let mut editor_ui = ui.new_child(egui::UiBuilder::new().max_rect(editor_rect));
        code_editor(&mut editor_ui, workbench, highlighter);

        // The drag handle: a thin bar the user can drag to resize.
        let handle_rect = egui::Rect::from_min_size(
            ui.min_rect().min + egui::vec2(0.0, editor_height),
            egui::vec2(width, 6.0),
        );
        let handle_response =
            ui.interact(handle_rect, ui.id().with("split_handle"), egui::Sense::drag());
        if handle_response.dragged() {
            if let Some(pointer) = handle_response.interact_pointer_pos() {
                let ratio = ((pointer.y - ui.min_rect().min.y) / total).clamp(0.0, 1.0);
                workbench.set_split_ratio(ratio);
            }
        }

        // The rest is the canvas: the lowered schematic, fitted to it.
        let view_rect = egui::Rect::from_min_size(
            ui.min_rect().min + egui::vec2(0.0, editor_height + 6.0),
            egui::vec2(width, (total - editor_height - 6.0).max(0.0)),
        );
        let mut view_ui = ui.new_child(egui::UiBuilder::new().max_rect(view_rect));
        if workbench.pcb_view_open {
            if let Some(board) = workbench.pcb.board.clone() {
                let rats = workbench.pcb.rats.clone();
                let thermal = workbench.sim.thermal.as_ref();
                elec_app::pcb::pcb(
                    &mut view_ui,
                    view_rect,
                    &board,
                    &mut workbench.pcb.viewport,
                    workbench.pcb.layer,
                    Some(&rats),
                    thermal,
                    &mut workbench.pcb.refit,
                );
                if let Some(status) = &workbench.pcb.status {
                    view_ui.colored_label(egui::Color32::GRAY, status);
                }
            } else if let Some(error) = &workbench.pcb.load_error {
                view_ui.colored_label(egui::Color32::RED, error);
            } else {
                view_ui.label("No board loaded. Open a .kicad_pcb file.");
            }
        } else if let Some(schematic) = &workbench.schematic {
            let mut clicks: Vec<uuid::Uuid> = Vec::new();
            let thermal = workbench.sim.thermal.as_ref();
            elec_app::canvas::schematic(
                &mut view_ui,
                view_rect,
                schematic,
                &mut clicks,
                thermal,
            );
            // A canvas click on a symbol jumps the editor to the line that
            // defines it: the write-back half of the split.
            if let Some(uuid) = clicks.first() {
                if let Some(line) = workbench.line_of_symbol(uuid) {
                    workbench.cursor_line = line;
                    workbench.scroll_to_line(line);
                }
            }
        }
    });
}

/// The file tree on the left.
fn file_tree(ui: &mut egui::Ui, workbench: &mut Workbench) {
    ui.heading("Files");
    ui.separator();
    // Collect the tree entries to avoid borrow conflicts.
    let entries: Vec<elec_app::workbench::FileEntry> = workbench.tree.clone();
    for entry in &entries {
        tree_entry(ui, entry, workbench);
    }
}

/// One entry of the file tree, recursively.
fn tree_entry(ui: &mut egui::Ui, entry: &elec_app::workbench::FileEntry, workbench: &mut Workbench) {
    let name = entry.path.file_name().unwrap_or_default().to_string_lossy();
    if entry.is_dir {
        ui.collapsing(name.as_ref(), |ui| {
            for child in &entry.children {
                tree_entry(ui, child, workbench);
            }
        });
    } else {
        let is_open = workbench.open_file.as_deref() == Some(entry.path.as_path());
        let text = if is_open {
            egui::RichText::new(name.as_ref()).strong()
        } else {
            egui::RichText::new(name.as_ref())
        };
        if ui.selectable_label(is_open, text).clicked() {
            workbench.open_path(entry.path.clone());
        }
    }
}

/// The tab bar on top: the open file's name, plus the actions.
fn tabs(ui: &mut egui::Ui, workbench: &mut Workbench) {
    if let Some(path) = &workbench.open_file {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        ui.strong(format!("{name}.ecl"));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Save").clicked() {
                let _ = workbench.save();
            }
            if ui.button("Chat").clicked() {
                workbench.chat_open = !workbench.chat_open;
            }
            if ui.button("Sim").clicked() {
                run_sim(workbench);
            }
            if ui.button("Thermal").clicked() {
                workbench.sim.thermal_shown = !workbench.sim.thermal_shown;
            }
            if ui.button("Tests").clicked() {
                run_tests(workbench);
            }
            if ui.button("PCB").clicked() {
                workbench.pcb_view_open = !workbench.pcb_view_open;
            }
            if workbench.pcb_view_open && ui.button("Gerbers").clicked() {
                export_gerbers(workbench);
            }
        });
    } else {
        ui.strong("No file open");
    }
}

/// Runs the document's simulate analyses through ngspice and stores the
/// plot and the thermal estimate. The ngspice path comes from the settings
/// file; a missing binary shows up as a plot error instead of a crash.
fn run_sim(workbench: &mut Workbench) {
    let analyses = workbench.sim_analyses();
    if analyses.is_empty() {
        return;
    }
    let exe = elec_app::settings::Settings::load()
        .map(|s| s.ngspice_path)
        .unwrap_or_else(|_| "ngspice-47".into());
    let plot = elec_app::sim::run(workbench.schematic.as_ref(), &analyses, &exe);
    let stdout = plot.result.stdout.clone();
    let plot_error = plot.result.error.clone();
    workbench.sim.plot = Some(plot);
    // The thermal estimate reuses the same op run: the emitter already
    // saves every node, so the op point is parsed from the plot run's
    // stdout rather than a second ngspice invocation. A schematic-less
    // or failed run leaves the thermal table empty.
    let report = workbench
        .schematic
        .as_ref()
        .map(|s| {
            let point = elec_thermal::parse_op(&stdout);
            elec_thermal::report(s, &point, elec_thermal::AMBIENT_C)
        });
    workbench.sim.thermal = report;
    workbench.sim.thermal_status = elec_app::sim::ThermalStatus {
        ngspice: exe,
        error: plot_error,
        stdout,
    };
}

/// Runs every `test` block in the project. The checks that need a
/// simulation result reuse the last op run (the thermal estimate parses
/// the same stdout); a fresh `op` run is done only when none exists yet.
/// The verdicts land in [`SimState::test_outcomes`] for the Tests panel.
fn run_tests(workbench: &mut Workbench) {
    let lowered = match workbench.document.as_ref().and_then(|d| elec_doc::lower(d).ok()) {
        Some(l) => l,
        None => return,
    };
    if lowered.tests.is_empty() {
        workbench.sim.test_outcomes = Vec::new();
        return;
    }
    // Reuse the last op run's stdout when it came from a real run.
    let op = if workbench.sim.thermal_status.stdout.contains("No. of DUT")
        || workbench.sim.thermal_status.stdout.contains("v(")
    {
        let point = elec_thermal::parse_op(&workbench.sim.thermal_status.stdout);
        if point.voltages.is_empty() && point.currents.is_empty() {
            None
        } else {
            Some(point)
        }
    } else {
        None
    };
    let op = op.or_else(|| {
        let exe = elec_app::settings::Settings::load()
            .map(|s| s.ngspice_path)
            .unwrap_or_else(|_| "ngspice-47".into());
        elec_app::sim::run_op(workbench.schematic.as_ref(), &exe).0
    });
    workbench.sim.test_outcomes = elec_doc::tests::run(&lowered, op.as_ref());
    workbench.sim.tests_shown = true;
}

/// Exports the loaded board as Gerbers next to the open file, in a
/// `<stem>-gerbers` directory: the board text comes from the lowering
/// (`elec_pcb::write_board`), the plot comes from `kicad-cli`.
fn export_gerbers(workbench: &mut Workbench) {
    let Some(board) = &workbench.pcb.board else {
        return;
    };
    let Some(open_file) = &workbench.open_file else {
        return;
    };
    let stem = open_file.file_stem().unwrap_or_default().to_string_lossy();
    let dir = open_file.parent().unwrap_or(std::path::Path::new(".")).join(format!("{stem}-gerbers"));
    let text = elec_pcb::write_board(board);
    match elec_kicad::gerber::export_gerbers(&text, &dir) {
        Ok(files) => {
            let names: Vec<String> = files
                .iter()
                .map(|p| p.file_name().unwrap_or_default().to_string_lossy().to_string())
                .collect();
            workbench.pcb.status = Some(format!(
                "Gerbers exported to {}: {}",
                dir.display(),
                names.join(", ")
            ));
        }
        Err(error) => {
            workbench.pcb.status = Some(format!("Gerber export failed: {error}"));
        }
    }
}

/// The code editor: a [`egui::TextEdit::multiline`] with syntax
/// highlighting.
fn code_editor(
    ui: &mut egui::Ui,
    workbench: &mut Workbench,
    highlighter: &Highlighter,
) {
    // Clone the buffer for the layouter so we can take &mut later.
    let code_for_layout = workbench.buffer.clone();
    // The syntax follows the open file: the bundled `.ecl` grammar for DSL
    // files, Rust for everything else.
    let language = Highlighter::language_for(workbench.open_file.as_deref());
    // Build the highlighted job before the closure, so the closure only
    // captures the job (not ui or any borrow of it).
    let job = highlight_with(
        ui.ctx(),
        &ui.style(),
        &highlighter.theme,
        &code_for_layout,
        language,
        &highlighter.settings,
    );
    let mut layouter = move |_ui: &egui::Ui, _buffer: &dyn egui::TextBuffer, _row_height: f32| {
        _ui.fonts(|f| f.layout_job(job.clone()))
    };

    let id = egui::Id::new("elecagent_code_editor");
    // A canvas click asks the editor to move the cursor to a line. The
    // request was queued after the editor ran in the previous frame, so
    // apply it to the stored state the editor reads at the start of this
    // frame.
    if let Some(line) = workbench.take_scroll_line() {
        let mut state = egui::widgets::text_edit::TextEditState::load(ui.ctx(), id)
            .unwrap_or_default();
        let offset = workbench.line_map.offset_of_line(line);
        let char_index = egui::text_selection::text_cursor_state::char_index_from_byte_index(
            &workbench.buffer,
            offset,
        );
        let cursor = egui::text::CCursor::new(char_index);
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(cursor)));
        state.store(ui.ctx(), id);
    }
    let resp = egui::TextEdit::multiline(&mut workbench.buffer)
        .id(id)
        .font(egui::TextStyle::Monospace)
        .layouter(&mut layouter)
        .desired_width(f32::INFINITY)
        .lock_focus(true)
        .margin(egui::Margin::symmetric(6, 4))
        .show(ui);

    if resp.response.changed() {
        workbench.refresh();
    }
}
/// The problems panel at the bottom: each diagnostic with its message.
fn problems(ui: &mut egui::Ui, workbench: &Workbench) {
    ui.heading("Problems");
    ui.separator();
    egui::ScrollArea::vertical().show(ui, |ui| {
        for diag in workbench.sorted_diagnostics() {
            let severity = match diag.severity {
                elec_lang::Severity::Error => "error",
                elec_lang::Severity::Warning => "warning",
            };
            let (line, col) = line_col(&workbench.buffer, diag.span.start);
            ui.colored_label(
                severity_colour(diag.severity),
                format!("{severity}[{line}:{col}]: {}", diag.message),
            );
        }
    });
}

/// The colour of a severity.
fn severity_colour(severity: elec_lang::Severity) -> egui::Color32 {
    match severity {
        elec_lang::Severity::Error => egui::Color32::from_rgb(244, 71, 71),
        elec_lang::Severity::Warning => egui::Color32::from_rgb(229, 192, 123),
    }
}

/// The AI chat placeholder on the right.
fn chat(ui: &mut egui::Ui, workbench: &mut Workbench) {
    ui.heading("AI Chat");
    ui.separator();
    ui.label("AI chat coming in R5. This is a placeholder panel.");
    if ui.button("Close").clicked() {
        workbench.chat_open = false;
    }
}

/// Converts a byte offset to (line, column), 1-based.
fn line_col(text: &str, offset: usize) -> (usize, usize) {
    let mut line = 1;
    let mut col = 1;
    for (i, ch) in text.char_indices() {
        if i >= offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            col = 1;
        } else {
            col += 1;
        }
    }
    (line, col)
}

/// The shell key of a window event, if it is one the shell knows.
fn translate(event: &Event) -> Option<Key> {
    match event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            let key = *key;
            match key {
                EguiKey::Enter | EguiKey::Tab if *modifiers == Modifiers::NONE => Some(Key::Enter),
                EguiKey::Escape => Some(Key::Escape),
                EguiKey::Backspace => Some(Key::Backspace),
                EguiKey::ArrowUp => Some(Key::ArrowUp),
                EguiKey::ArrowDown => Some(Key::ArrowDown),
                _ if modifiers.ctrl && !modifiers.alt => {
                    let name = format!("{key:?}");
                    let letter = name.chars().next()?;
                    if letter.is_ascii_alphabetic() && name.len() == 1 {
                        Some(Key::Ctrl(letter.to_ascii_lowercase()))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        Event::Text(text) => Key::from_text(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_col_counts_lines_and_columns() {
        let text = "abc\ndefg\nh";
        assert_eq!(line_col(text, 0), (1, 1));
        assert_eq!(line_col(text, 2), (1, 3));
        assert_eq!(line_col(text, 4), (2, 1));
        assert_eq!(line_col(text, 6), (2, 3));
        assert_eq!(line_col(text, 9), (3, 1));
    }

    /// The split handle's drag math: the ratio is the pointer's
    /// offset within the central panel, clamped to the unit
    /// interval. The panel offset (tab bar) shifts the handle's y,
    /// so the exact ratio depends on the layout — but the pointer
    /// position maps monotonically onto it.
    #[test]
    fn the_split_handle_drag_math_maps_pointer_to_ratio() {
        let total: f32 = 745.0; // central-panel height in the test layout
        let min_y: f32 = 47.0; // tab-bar offset
        // Drag to y=600: (600 - 47) / 745.
        let ratio = ((600.0 - min_y) / total).clamp(0.0, 1.0);
        assert!((ratio - 0.7423).abs() < 1e-3);
        // Above the panel top clamps to 0; past the bottom clamps to 1.
        assert_eq!(((0.0 - min_y) / total).clamp(0.0, 1.0), 0.0);
        assert_eq!(((1000.0 - min_y) / total).clamp(0.0, 1.0), 1.0);
    }

}