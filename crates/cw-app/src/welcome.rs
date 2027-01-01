//! The welcome dialog: the latest projects, and the way to others and to a
//! new one. It is what the window opens on when no project is named, and
//! comes up over one by [`Command::Projects`](crate::desk::Command).

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, RichText, Sense, Ui, pos2, vec2,
};

use cw_build::import::Imported;
use cw_build::program::Kind;

use crate::theme;

const WIDTH: f32 = 610.0;
/// The height of a project in the list.
const ROW: f32 = 44.0;

/// What the user wants.
#[derive(Debug, Clone, PartialEq)]
pub enum Choice {
    /// The project in a folder, or that of a file.
    Open(PathBuf),
    /// A new project: a folder `name` in `parent`.
    Create { parent: PathBuf, name: String, kind: Kind },
    /// The project made of one of KiCad, and what there is to tell of it.
    Imported { entry: PathBuf, told: String },
    /// This one off the list.
    Forget(PathBuf),
    /// The guides to the other programs.
    SetUp,
    /// Back to the project that is open.
    Close,
}

/// What a folder is being looked for.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Purpose {
    Open,
    Location,
    /// Not a folder, but the project to import.
    KiCad,
}

/// The form for a new project.
#[derive(Debug)]
struct Form {
    /// The KiCad project to make it of.
    from: Option<PathBuf>,
    name: String,
    location: String,
    kind: Kind,
}

/// The dialog.
#[derive(Debug, Default)]
pub struct Welcome {
    /// The projects to choose from, and whether each is still there.
    projects: Vec<(PathBuf, bool)>,
    /// A project in the folder the application was started in, which goes
    /// first.
    here: Option<PathBuf>,
    home: Option<PathBuf>,
    /// The row the keys are on.
    row: usize,
    form: Option<Form>,
    /// The system's dialog, while it is open.
    picker: Option<(Purpose, Receiver<Option<PathBuf>>)>,
    /// The import that is at work.
    import: Option<Receiver<Result<Imported, String>>>,
    /// Whether it is here for an import alone.
    only_import: bool,
    /// Why the last choice did not work.
    pub error: Option<String>,
}

impl Welcome {
    pub fn new(recent: Vec<PathBuf>, here: Option<PathBuf>) -> Self {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
        let mut welcome = Self { here, home: home.map(PathBuf::from), ..Self::default() };
        welcome.list(recent);
        welcome
    }

    /// Shows other projects.
    pub fn list(&mut self, recent: Vec<PathBuf>) {
        let others = recent.into_iter().filter(|path| Some(path) != self.here.as_ref());
        let all = self.here.iter().cloned().chain(others);
        self.projects = all.map(|path| (path.clone(), path.exists())).collect();
        self.row = self.row.min(self.projects.len().saturating_sub(1));
    }

    /// Draws the dialog. `over` says whether there is a project under it to
    /// go back to.
    pub fn ui(&mut self, ctx: &egui::Context, over: bool) -> Option<Choice> {
        let mut choice = self.poll(ctx);
        let frame = egui::Frame::popup(&ctx.style()).inner_margin(20.0);
        let modal = egui::Modal::new(Id::new("welcome")).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            let title = match &self.form {
                Some(Form { from: Some(_), .. }) => "Import from KiCad",
                Some(_) => "New project",
                None => "Circuitwright",
            };
            ui.label(RichText::new(title).size(22.0).color(Color32::WHITE));
            if self.form.is_none() {
                ui.weak("Circuits as code, with schematic, board and simulation beside it");
            }
            ui.add_space(12.0);
            if let Some(error) = &self.error {
                ui.colored_label(theme::BAD, error);
                ui.add_space(6.0);
            }
            // The system's dialog goes first.
            ui.add_enabled_ui(self.picker.is_none() && self.import.is_none(), |ui| {
                let new = match self.form.is_some() {
                    true => self.new_project(ui),
                    false => self.choose(ui, over),
                };
                choice = choice.take().or(new);
            });
        });
        if modal.should_close() && self.picker.is_none() && self.import.is_none() {
            if self.only_import && over {
                return Some(Choice::Close);
            }
            if self.form.take().is_some() {
                self.error = None;
            } else if over {
                return Some(Choice::Close);
            }
        }
        if choice.is_some() {
            self.error = None;
        }
        choice
    }

    /// The list and the ways out of it.
    fn choose(&mut self, ui: &mut Ui, over: bool) -> Option<Choice> {
        let mut choice = None;
        if self.projects.is_empty() {
            ui.label("No projects yet. A new one starts with a small circuit to change.");
            ui.add_space(6.0);
            ui.label("Simulation, KiCad's parts, firmware and FPGA designs need other programs. Set up tools… finds and installs them, now or later.");
        } else {
            ui.label(RichText::new("Latest projects").strong());
            ui.add_space(2.0);
            let (up, down, enter) = ui.input(|input| {
                let pressed = |key| input.key_pressed(key);
                (pressed(Key::ArrowUp), pressed(Key::ArrowDown), pressed(Key::Enter))
            });
            let last = self.projects.len() - 1;
            self.row = (self.row + usize::from(down)).min(last).saturating_sub(usize::from(up));
            egui::ScrollArea::vertical().max_height(6.5 * ROW).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for (row, (path, there)) in self.projects.iter().enumerate() {
                    let picked = row == self.row;
                    let place = self.place(path);
                    let done = project(ui, path, &place, *there, picked, self.here.as_ref() == Some(path));
                    if up || down {
                        done.0.scroll_to_me_if(picked);
                    }
                    if done.1 {
                        choice = Some(Choice::Forget(path.clone()));
                    } else if *there && (done.0.clicked() || picked && enter && !typing(ui)) {
                        choice = Some(Choice::Open(path.clone()));
                    }
                }
            });
        }
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if primary(ui, true, "New project").clicked() {
                self.error = None;
                self.form = Some(Form { from: None, name: String::new(), location: self.usual_location(), kind: Kind::Electronics });
            }
            if ui.add(large("Open folder…")).clicked() {
                self.pick(ui.ctx(), Purpose::Open, None);
            }
            let import = ui.add(large("Import from KiCad…"));
            if import.on_hover_text("Makes a project of code of a KiCad project, which stays as it is").clicked() {
                self.pick(ui.ctx(), Purpose::KiCad, None);
            }
            let tools = ui.add(large("Set up tools…"));
            if tools.on_hover_text("Guides to the simulator, KiCad, and what firmware and FPGAs need").clicked() {
                choice = Some(Choice::SetUp);
            }
            if over {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(large("Cancel")).clicked() {
                        choice = Some(Choice::Close);
                    }
                });
            }
        });
        choice
    }

    fn new_project(&mut self, ui: &mut Ui) -> Option<Choice> {
        let mut browse = false;
        let mut back = false;
        let mut choice = None;
        let mut import = None;
        let working = self.import.is_some();
        if let Some(form) = &mut self.form {
            if let Some(from) = &form.from {
                ui.weak(format!("From {}, which stays as it is", from.display()));
                ui.add_space(6.0);
            }
            ui.label("Name");
            let name = egui::TextEdit::singleline(&mut form.name)
                .id(Id::new("new project name"))
                .hint_text("blinker")
                .margin(vec2(8.0, 6.0))
                .desired_width(f32::INFINITY);
            let name = ui.add(name);
            if form.name.is_empty() && ui.memory(|memory| memory.focused().is_none()) {
                name.request_focus();
            }
            ui.add_space(6.0);
            ui.label("Location");
            ui.horizontal(|ui| {
                let location = egui::TextEdit::singleline(&mut form.location)
                    .margin(vec2(8.0, 6.0))
                    .desired_width(WIDTH - 106.0);
                ui.add(location);
                browse = ui.add(large("Browse…")).clicked();
            });
            if form.from.is_none() {
                ui.add_space(6.0);
                ui.label("Begins with");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut form.kind, Kind::Electronics, "Electronics only")
                        .on_hover_text("A small circuit with a simulation, a test and a board");
                    ui.radio_value(&mut form.kind, Kind::Mixed, "Electronics and firmware")
                        .on_hover_text("A lamp on a Raspberry Pi Pico, with its program and tests of both");
                });
                ui.weak("Either can become the other later");
            }
            let name = form.name.trim().to_string();
            let parent = expand(form.location.trim(), self.home.as_deref());
            let problem = problem(&name, &parent);
            ui.add_space(6.0);
            match &problem {
                Some(problem) if !name.is_empty() => _ = ui.colored_label(theme::WARN, problem),
                Some(_) => _ = ui.weak(" "),
                None => {
                    let made = parent.join(&name).join("main.ecl");
                    ui.weak(format!("Creates {}", made.display()));
                }
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let enter = ui.input(|input| input.key_pressed(Key::Enter));
                let action = if form.from.is_some() { "Import" } else { "Create project" };
                let create = primary(ui, problem.is_none(), action).clicked();
                if problem.is_none() && !working && (create || enter) {
                    match &form.from {
                        Some(from) => import = Some((from.clone(), parent.join(&name))),
                        None => choice = Some(Choice::Create { parent, name, kind: form.kind }),
                    }
                }
                back = ui.add(large("Back")).clicked();
                if working {
                    ui.spinner();
                    ui.weak("Importing…");
                }
            });
        }
        if let Some((from, folder)) = import {
            self.start_import(ui.ctx(), from, folder);
        }
        if back {
            self.form = None;
            self.error = None;
            self.only_import = false;
        }
        if browse {
            let from = self.form.as_ref().map(|form| expand(&form.location, self.home.as_deref()));
            self.pick(ui.ctx(), Purpose::Location, from);
        }
        choice
    }

    /// Where new projects go: next to the latest, or else at home.
    fn usual_location(&self) -> String {
        let latest = self.projects.iter().find(|project| project.1);
        let folder = latest.and_then(|(path, _)| Some(folder(path).parent()?.to_path_buf()));
        let folder = folder.or(self.home.clone()).unwrap_or_default();
        folder.display().to_string()
    }

    /// Where a project is, for people.
    fn place(&self, path: &Path) -> String {
        let folder = folder(path);
        let at_home = self.home.as_ref().and_then(|home| folder.strip_prefix(home).ok());
        match at_home {
            Some(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
            _ => folder.display().to_string(),
        }
    }

    // ----- the import -----------------------------------------------------

    /// Goes right to asking for a KiCad project.
    pub fn import_kicad(&mut self, ctx: &egui::Context) {
        self.only_import = true;
        self.pick(ctx, Purpose::KiCad, None);
    }

    pub(crate) fn start_import(&mut self, ctx: &egui::Context, from: PathBuf, folder: PathBuf) {
        self.error = None;
        let (sender, receiver) = channel();
        self.import = Some(receiver);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(cw_build::import::import(&from, &folder));
            ctx.request_repaint();
        });
    }

    /// The project, once it is there.
    fn poll_import(&mut self, ctx: &egui::Context) -> Option<Choice> {
        let done = match self.import.as_ref()?.try_recv() {
            Ok(done) => done,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return None;
            }
            Err(TryRecvError::Disconnected) => Err("The import broke off".into()),
        };
        self.import = None;
        match done {
            Ok(made) => return Some(Choice::Imported { told: made.told(), entry: made.entry }),
            Err(error) => self.error = Some(error),
        }
        None
    }

    // ----- the system's dialog --------------------------------------------

    /// Asks for a folder, or a KiCad project, with the system's own dialog.
    fn pick(&mut self, ctx: &egui::Context, purpose: Purpose, from: Option<PathBuf>) {
        self.error = None;
        let title = match purpose {
            Purpose::Open => "Open a project",
            Purpose::Location => "Where to put the project",
            Purpose::KiCad => "The KiCad project to import",
        };
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(from) = from.filter(|from| from.is_dir()) {
            dialog = dialog.set_directory(from);
        }
        let (sender, receiver) = channel();
        self.picker = Some((purpose, receiver));
        let ctx = ctx.clone();
        let ask = move || {
            let picked = match purpose {
                Purpose::KiCad => dialog.add_filter("KiCad projects", &["kicad_pro", "kicad_sch"]).pick_file(),
                Purpose::Open | Purpose::Location => dialog.pick_folder(),
            };
            let _ = sender.send(picked);
            ctx.request_repaint();
        };
        // macOS shows dialogs on the main thread only.
        if cfg!(target_os = "macos") {
            ask();
        } else {
            std::thread::spawn(ask);
        }
    }

    fn poll(&mut self, ctx: &egui::Context) -> Option<Choice> {
        if let Some(choice) = self.poll_import(ctx) {
            return Some(choice);
        }
        let (purpose, receiver) = self.picker.as_ref()?;
        let picked = match receiver.try_recv() {
            Ok(picked) => picked,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return None;
            }
            Err(TryRecvError::Disconnected) => None,
        };
        let purpose = *purpose;
        self.picker = None;
        // Not wanted after all: back to where it was asked for.
        if picked.is_none() && self.only_import && self.form.is_none() {
            return Some(Choice::Close);
        }
        self.picked(purpose, picked?)
    }

    /// As if the system's dialog had given this KiCad project.
    #[cfg(test)]
    pub(crate) fn found(&mut self, project: PathBuf) {
        self.picked(Purpose::KiCad, project);
    }

    fn picked(&mut self, purpose: Purpose, folder: PathBuf) -> Option<Choice> {
        match purpose {
            Purpose::KiCad => {
                let name = cw_build::import::name(&folder).unwrap_or_default();
                self.form = Some(Form { from: Some(folder), name, location: self.usual_location(), kind: Kind::Electronics });
            }
            Purpose::Open => return Some(Choice::Open(folder)),
            Purpose::Location => {
                if let Some(form) = &mut self.form {
                    form.location = folder.display().to_string();
                }
            }
        }
        None
    }
}

/// The folder of a project named by its folder or by a file in it.
fn folder(path: &Path) -> &Path {
    match path.extension().is_some_and(|e| e == "ecl" || e == "kicad_pro") {
        true => path.parent().unwrap_or(path),
        false => path,
    }
}

/// What a project is called: as its folder, and its file where that says
/// more.
fn title(path: &Path) -> String {
    let name = |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned());
    let folder = name(folder(path)).unwrap_or_else(|| path.display().to_string());
    match (path.file_stem(), name(path)) {
        (Some(stem), Some(file)) if stem != "main" && *stem != *folder && file != folder => {
            format!("{folder} — {file}")
        }
        _ => folder,
    }
}

/// `~` as people write it.
fn expand(text: &str, home: Option<&Path>) -> PathBuf {
    match (text.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            home.join(rest.trim_start_matches('/'))
        }
        _ => PathBuf::from(text),
    }
}

/// Why there can be no new project `name` in `parent`.
fn problem(name: &str, parent: &Path) -> Option<String> {
    if name.is_empty() {
        return Some("A project needs a name".into());
    }
    if name.starts_with('.') || name.contains(['/', '\\', ':']) {
        return Some("The name is that of a folder: without / \\ : and no dot first".into());
    }
    if !parent.is_absolute() {
        return Some("The location has to be a whole path, as /home/me/circuits".into());
    }
    let folder = parent.join(name);
    let taken = match std::fs::read_dir(&folder) {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => folder.exists(),
    };
    taken.then(|| format!("There is a `{name}` there already"))
}

fn typing(ui: &Ui) -> bool {
    ui.memory(|memory| memory.focused().is_some())
}

fn large(text: &str) -> egui::Button<'_> {
    egui::Button::new(text).min_size(vec2(84.0, 28.0))
}

fn primary(ui: &mut Ui, enabled: bool, text: &str) -> egui::Response {
    let button = egui::Button::new(RichText::new(text).color(Color32::WHITE));
    let button = button.fill(theme::ACCENT.gamma_multiply(0.8)).min_size(vec2(110.0, 28.0));
    ui.add_enabled(enabled, button)
}

/// A project in the list. Returns its response, and whether it is to go.
fn project(
    ui: &mut Ui,
    path: &Path,
    place: &str,
    there: bool,
    picked: bool,
    here: bool,
) -> (egui::Response, bool) {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let cross = egui::Rect::from_center_size(rect.right_center() - vec2(20.0, 0.0), vec2(22.0, 22.0));
    // The one the application was started in is not from the list.
    let forget = (!here).then(|| ui.interact(cross, response.id.with("forget"), Sense::click()));
    let hovered = response.hovered() || forget.as_ref().is_some_and(|forget| forget.hovered());
    if hovered || picked {
        let widgets = &ui.visuals().widgets;
        let fill = if hovered { widgets.inactive.bg_fill } else { widgets.noninteractive.bg_fill };
        ui.painter().rect_filled(rect, 4.0, fill);
    }
    let line = |text: String, size: f32, colour: Color32, y: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text, FontId::proportional(size), colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 56.0);
        let galley = ui.fonts(|fonts| fonts.layout_job(job));
        let top = rect.top() + y - galley.size().y / 2.0;
        ui.painter().galley(pos2(rect.left() + 10.0, top), galley, colour);
    };
    line(title(path), 14.5, if there { Color32::WHITE } else { theme::FAINT }, 14.0);
    let note = match (there, here) {
        (false, _) => format!("{place} — not there any more"),
        (_, true) => format!("{place} — this folder"),
        _ => place.to_string(),
    };
    line(note, 12.0, theme::FAINT, 31.0);
    let mut gone = false;
    if let Some(forget) = forget {
        if hovered {
            let ink = if forget.hovered() { Color32::WHITE } else { theme::FAINT };
            let font = FontId::proportional(16.0);
            ui.painter().text(cross.center(), Align2::CENTER_CENTER, "×", font, ink);
        }
        gone = forget.on_hover_text("Take off this list; the files stay").clicked();
    }
    (response, gone)
}

trait ScrollIf {
    fn scroll_to_me_if(&self, wanted: bool);
}

impl ScrollIf for egui::Response {
    fn scroll_to_me_if(&self, wanted: bool) {
        if wanted {
            self.scroll_to_me(None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_is_called_as_people_know_it() {
        let title = |path: &str| title(Path::new(path));
        assert_eq!(title("/a/blinker/main.ecl"), "blinker");
        assert_eq!(title("/a/robot/robot.kicad_pro"), "robot");
        assert_eq!(title("/a/robot/arm.ecl"), "robot — arm.ecl");
        assert_eq!(title("/a/v1.2"), "v1.2");
    }

    #[test]
    fn a_name_that_cannot_be_is_told_before_it_is_tried() {
        let dir = std::env::temp_dir().join(format!("welcome-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("full/in")).unwrap();
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        assert_eq!(problem("new", &dir), None);
        assert_eq!(problem("empty", &dir), None);
        assert!(problem("full", &dir).unwrap().contains("already"));
        assert!(problem("", &dir).is_some());
        assert!(problem("a/b", &dir).is_some() && problem("..", &dir).is_some());
        assert!(problem("new", Path::new("somewhere")).is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_picked_location_goes_into_the_form() {
        let form = Form { from: None, name: "x".into(), location: "/old".into(), kind: Kind::Electronics };
        let mut welcome = Welcome { form: Some(form), ..Welcome::default() };
        assert_eq!(welcome.picked(Purpose::Location, "/new".into()), None);
        assert_eq!(welcome.form.as_ref().unwrap().location, "/new");
        let open = welcome.picked(Purpose::Open, "/a".into());
        assert_eq!(open, Some(Choice::Open("/a".into())));
        assert_eq!(expand("~/x", Some(Path::new("/home/me"))), Path::new("/home/me/x"));
    }
}
