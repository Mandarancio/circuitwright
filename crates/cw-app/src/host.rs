//! What the application's window holds: the [`Desk`] of a project, the
//! [`Welcome`] dialog, or the one over the other.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Modifiers, ViewportCommand};

use crate::desk::Desk;
use crate::desk::setup::Setup;
use crate::keymap::Keymap;
use crate::launch::{self, Launched};
use crate::layout::Files;
use crate::recent::{self, Recent};
use crate::settings::Settings;
use crate::shell::Shell;
use crate::theme;
use crate::welcome::{Choice, Welcome};
use crate::workbench::Workbench;

pub struct Host {
    /// The user's configuration.
    config: PathBuf,
    desk: Option<Desk>,
    /// The file the open project was opened by.
    root: Option<PathBuf>,
    welcome: Option<Welcome>,
    /// The project to go to once the changes to this one are seen to.
    next: Option<Launched>,
    /// What to tell in the project that is entered next.
    told: Option<String>,
    title: Option<String>,
    /// The guide to the tools, over the welcome dialog.
    setup: Option<(Setup, Settings)>,
    /// Whether the editor may start language servers.
    servers: bool,
    /// Whether the project that is entered next was made here just now.
    made: bool,
}

impl Host {
    /// The window on a project.
    pub fn open(launched: Launched, config: PathBuf) -> Self {
        let mut host =
            Self { config, desk: None, root: None, welcome: None, next: None, told: None, title: None, setup: None, servers: false, made: false };
        host.enter(launched);
        host
    }

    /// The window on the welcome dialog. A project in `cwd` is offered
    /// first.
    pub fn welcome(cwd: &Path, config: PathBuf) -> Self {
        let recent = Recent::load(&config.join(recent::FILE)).projects;
        let welcome = Welcome::new(recent, launch::project_file(cwd));
        Self {
            config,
            desk: None,
            root: None,
            welcome: Some(welcome),
            next: None,
            told: None,
            title: Some("Circuitwright".into()),
            setup: None,
            servers: false,
            made: false,
        }
    }

    /// The same with language servers, which are programs of their own.
    pub fn with_servers(mut self) -> Self {
        self.servers = true;
        if let Some(desk) = &mut self.desk {
            desk.servers = true;
        }
        self
    }

    /// Draws a frame, once [`theme::apply`] has been.
    pub fn ui(&mut self, ctx: &egui::Context) {
        if let Some(desk) = &mut self.desk {
            desk.covered = self.welcome.is_some();
            desk.ui(ctx);
            let (projects, import) = (std::mem::take(&mut desk.wants_projects), std::mem::take(&mut desk.wants_import));
            if projects && self.welcome.is_none() {
                self.show_welcome();
            }
            if import && self.welcome.is_none() {
                self.show_welcome();
                if let Some(welcome) = &mut self.welcome {
                    welcome.import_kicad(ctx);
                }
            }
        } else {
            let ground = egui::Frame::NONE.fill(theme::GROUND);
            egui::CentralPanel::default().frame(ground).show(ctx, |_| {});
            let quit = |input: &mut egui::InputState| input.consume_key(Modifiers::COMMAND, Key::Q);
            if ctx.input_mut(quit) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
        // The question about unsaved changes has been answered.
        if self.next.is_some() && self.desk.as_ref().is_none_or(|desk| !desk.asking()) {
            let next = self.next.take();
            let may = self.desk.as_mut().is_none_or(|desk| std::mem::take(&mut desk.may_leave));
            if let Some(next) = next.filter(|_| may) {
                self.enter(next);
            }
            ctx.request_repaint();
        }
        if let Some((setup, settings)) = &mut self.setup {
            let before = settings.clone();
            let mut stays = setup.ui(ctx, settings);
            let file = self.config.join("settings.toml");
            if *settings != before
                && let (Err(error), Some(welcome)) = (settings.save_to(&file), &mut self.welcome)
            {
                welcome.error = Some(format!("The settings are not saved: {error}"));
            }
            // The model belongs to the Assistant view, which a project has.
            if std::mem::take(&mut setup.wants_model) {
                stays = false;
                if let Some(welcome) = &mut self.welcome {
                    welcome.error = Some("Open or create a project: its Assistant view has the choice of the model".into());
                }
            }
            if !stays {
                self.setup = None;
            }
            theme::point_out(ctx);
            return;
        }
        let over = self.desk.is_some();
        if let Some(choice) = self.welcome.as_mut().and_then(|welcome| welcome.ui(ctx, over)) {
            self.chosen(choice);
            ctx.request_repaint();
        }
        theme::point_out(ctx);
        if let Some(title) = self.title.take() {
            ctx.send_viewport_cmd(ViewportCommand::Title(title));
        }
    }

    fn show_welcome(&mut self) {
        let recent = Recent::load(&self.recent()).projects;
        self.welcome = Some(Welcome::new(recent, None));
    }

    fn recent(&self) -> PathBuf {
        self.config.join(recent::FILE)
    }

    fn chosen(&mut self, choice: Choice) {
        let launched = match choice {
            Choice::Close => {
                self.welcome = None;
                return;
            }
            Choice::SetUp => {
                match &mut self.desk {
                    // It has the settings.
                    Some(desk) => {
                        desk.workbench.wants_setup = Some("");
                        self.welcome = None;
                    }
                    None => match Settings::load_from(&self.config.join("settings.toml")) {
                        Ok(settings) => self.setup = Some((Setup::new(None), settings)),
                        Err(error) => {
                            if let Some(welcome) = &mut self.welcome {
                                welcome.error = Some(error.to_string());
                            }
                        }
                    },
                }
                return;
            }
            Choice::Forget(project) => {
                let forgotten = Recent::forget(&self.recent(), &project);
                let recent = Recent::load(&self.recent()).projects;
                if let Some(welcome) = &mut self.welcome {
                    welcome.list(recent);
                    welcome.error = forgotten.err().map(|e| format!("Cannot change the list: {e}"));
                }
                return;
            }
            Choice::Open(path) => launch::existing(&path),
            Choice::Create { parent, name, kind } => {
                let made = launch::create(&parent, &name, kind);
                self.made = made.is_ok();
                made
            }
            Choice::Imported { entry, told } => {
                self.told = Some(told);
                launch::existing(&entry)
            }
        };
        match launched {
            Ok(launched) if self.root.as_ref() == Some(&launched.root) => self.welcome = None,
            Ok(launched) => {
                self.welcome = None;
                if self.desk.as_mut().is_none_or(Desk::leave) {
                    self.enter(launched);
                } else {
                    self.next = Some(launched);
                }
            }
            Err(error) => {
                if let Some(welcome) = &mut self.welcome {
                    welcome.error = Some(error);
                }
            }
        }
    }

    /// Puts a project in the window, in place of what is there.
    fn enter(&mut self, launched: Launched) {
        let file = launched.root;
        let name = file.file_stem().filter(|stem| *stem != "main");
        let name = name.or(file.parent().and_then(Path::file_name));
        let name = name.map_or("Circuitwright".into(), |name| name.to_string_lossy());
        self.title = Some(format!("{name} — Circuitwright"));

        // A pure `.ecl` project has no KiCad schematic to draw.
        let shell = launched.project.map(|project| Shell::new(project).with_keymap(self.keymap()));
        let folder = file.parent().unwrap_or(Path::new(".")).to_path_buf();
        let files =
            Files { user: self.config.join("layout.toml"), ..Files::of(&folder) };
        if let Some(left) = self.root.as_deref().and_then(Path::parent) {
            cw_kicad::installed::leave_project(left);
        }
        let mut workbench = Workbench::open(folder);
        // Read now, so that the first search or completion has it.
        std::thread::spawn(cw_parts::Catalogue::current);
        // The file named, not only the project it is in.
        if file.extension().is_some_and(|extension| extension == "ecl") {
            workbench.open_path(file.clone());
        }
        if let Some(told) = self.told.take() {
            workbench.message = Some(told);
        }
        // Not worth a word: the next one may be kept again.
        let _ = Recent::add(&self.recent(), &file);
        let mut desk = Desk::new(workbench, shell, files);
        desk.servers = self.servers;
        if std::mem::take(&mut self.made) {
            // All that is in it is ours.
            desk.trust();
        }
        self.desk = Some(desk);
        self.root = Some(file);
    }

    /// The keymap file, or the built-in keys when the file is missing or
    /// bad, so that a typo in it never locks the user out.
    fn keymap(&self) -> Keymap {
        Keymap::load_from(&self.config.join("keymap.toml")).unwrap_or_else(|error| {
            eprintln!("circuitwright: {error}; using the default keys");
            Keymap::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, PointerButton, Pos2, Rect, vec2};

    /// The application on a folder of its own.
    struct Window {
        ctx: egui::Context,
        host: Host,
        dir: PathBuf,
        time: f64,
        shapes: Vec<egui::epaint::ClippedShape>,
        title: String,
    }

    impl Drop for Window {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("host-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("config")).unwrap();
        dir
    }

    fn project(dir: &Path, name: &str) -> PathBuf {
        let file = dir.join(name).join("main.ecl");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "R1 = 10k\n").unwrap();
        file
    }

    impl Window {
        /// Started without a project, with these in the list.
        fn welcome(dir: PathBuf, recent: &[&Path]) -> Self {
            for project in recent.iter().rev() {
                Recent::add(&dir.join("config").join(recent::FILE), project).unwrap();
            }
            let host = Host::welcome(&dir.join("config"), dir.join("config"));
            Self::on(host, dir)
        }

        fn on(host: Host, dir: PathBuf) -> Self {
            let ctx = egui::Context::default();
            theme::apply(&ctx);
            let title = String::new();
            let mut window = Self { ctx, host, dir, time: 0.0, shapes: vec![], title };
            window.frame(vec![]);
            window.frame(vec![]);
            window
        }

        fn frame(&mut self, events: Vec<Event>) {
            self.time += 0.02;
            let modifiers = events.iter().find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            });
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
                time: Some(self.time),
                modifiers: modifiers.unwrap_or_default(),
                events,
                ..Default::default()
            };
            let output = self.ctx.run(input, |ctx| self.host.ui(ctx));
            for command in &output.viewport_output[&egui::ViewportId::ROOT].commands {
                if let ViewportCommand::Title(title) = command {
                    self.title.clone_from(title);
                }
            }
            self.shapes = output.shapes;
        }

        /// Where a text is that has `wanted` in it.
        fn find(&self, wanted: &str) -> Option<Pos2> {
            fn look(shape: &egui::Shape, wanted: &str) -> Option<Pos2> {
                match shape {
                    egui::Shape::Text(text) if text.galley.text().contains(wanted) => {
                        Some(text.pos + text.galley.size() / 2.0)
                    }
                    egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| look(shape, wanted)),
                    _ => None,
                }
            }
            // What is drawn last is on top.
            self.shapes.iter().rev().find_map(|shape| look(&shape.shape, wanted))
        }

        fn click_at(&mut self, at: Pos2) {
            for pressed in [true, false] {
                let button = PointerButton::Primary;
                let modifiers = Modifiers::NONE;
                let press = Event::PointerButton { pos: at, pressed, button, modifiers };
                self.frame(vec![Event::PointerMoved(at), press]);
            }
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn click(&mut self, text: &str) {
            let at = self.find(text).unwrap_or_else(|| panic!("no `{text}`"));
            self.click_at(at);
        }

        fn press(&mut self, modifiers: Modifiers, key: Key) {
            let event = Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
            self.frame(vec![event]);
            self.frame(vec![]);
            self.frame(vec![]);
        }

        fn buffer(&self) -> &str {
            &self.host.desk.as_ref().expect("a project is open").workbench.buffer
        }
    }

    #[test]
    fn without_a_project_the_latest_are_offered_and_nothing_is_written() {
        let dir = scratch();
        let (a, b) = (project(&dir, "amplifier"), project(&dir, "blinker"));
        let mut window = Window::welcome(dir.clone(), &[&b, &a]);
        assert!(window.host.desk.is_none());
        assert!(window.find("blinker").unwrap().y < window.find("amplifier").unwrap().y);
        window.click("amplifier");
        assert_eq!(window.buffer(), "R1 = 10k\n");
        assert_eq!(window.title, "amplifier — Circuitwright");
        assert!(window.host.welcome.is_none());
        let recent = Recent::load(&dir.join("config").join(recent::FILE)).projects;
        assert_eq!(recent, [a, b], "the latest is first now");
        assert!(!dir.join("config/main.ecl").exists());
    }

    #[test]
    fn enter_opens_the_latest_project() {
        let dir = scratch();
        let (a, b) = (project(&dir, "amplifier"), project(&dir, "blinker"));
        let mut window = Window::welcome(dir, &[&b, &a]);
        window.press(Modifiers::NONE, Key::Enter);
        assert_eq!(window.host.root.as_ref(), Some(&b));
    }

    #[test]
    fn a_new_project_gets_a_folder_and_a_circuit_that_works() {
        let dir = scratch();
        let known = project(&dir, "known");
        let mut window = Window::welcome(dir.clone(), &[&known]);
        window.click("New project");
        window.frame(vec![Event::Text("synth".into())]);
        window.frame(vec![]);
        // Next to the latest one.
        assert!(window.find(&dir.join("synth").display().to_string()).is_some());
        window.click("Create project");
        assert_eq!(window.buffer(), cw_build::find::STARTER_ECL);
        assert_eq!(window.host.root, Some(dir.join("synth/main.ecl")));
        assert_eq!(window.title, "synth — Circuitwright");
    }

    /// A KiCad project becomes one of code, by the form that a new one has.
    #[test]
    fn a_kicad_project_is_imported_and_opened() {
        if !cw_pcb::library::installed() || cw_core::tools::command(cw_core::tools::KICAD).arg("version").output().is_err() {
            return eprintln!("skipped: no KiCad");
        }
        let dir = scratch();
        let known = project(&dir, "known");
        let (document, _, _) = cw_lang::parse("VCC = 5V\nR1 = 1k pkg=0603\nVCC -- R1 -- GND\n");
        let lowered = cw_doc::lower_unrouted(&document).unwrap();
        cw_build::kicad::write(&lowered, &dir.join("there"), "divider", &Default::default(), false).unwrap();

        let mut window = Window::welcome(dir.clone(), &[&known]);
        assert!(window.find("Import from KiCad…").is_some());
        window.host.welcome.as_mut().unwrap().found(dir.join("there/divider.kicad_pro"));
        window.frame(vec![]);
        window.frame(vec![]);
        // It is called as in KiCad, and goes next to the latest one.
        assert!(window.find(&dir.join("divider").display().to_string()).is_some());
        window.press(Modifiers::NONE, Key::Enter);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while window.host.desk.is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
            window.frame(vec![]);
        }
        assert!(window.buffer().contains("R1 = 1k pkg=0603"), "{}", window.buffer());
        assert_eq!(window.host.root, Some(dir.join("divider/main.ecl")));
        let message = window.host.desk.as_ref().unwrap().workbench.message.clone();
        assert!(message.is_some_and(|message| message.starts_with("Imported 1 parts")));
    }

    #[test]
    fn an_import_that_fails_is_told_in_the_form() {
        let dir = scratch();
        std::fs::write(dir.join("empty.kicad_pro"), "{}").unwrap();
        let mut window = Window::welcome(dir.clone(), &[]);
        window.host.welcome.as_mut().unwrap().found(dir.join("empty.kicad_pro"));
        window.frame(vec![]);
        window.frame(vec![Event::Text("copy".into())]);
        assert!(window.find("Import from KiCad").is_some());
        window.host.welcome.as_mut().unwrap().start_import(&window.ctx.clone(), dir.join("empty.kicad_pro"), dir.join("copy"));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while window.find("There is no schematic").is_none() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
            window.frame(vec![]);
        }
        assert!(window.find("There is no schematic").is_some());
        assert!(!dir.join("copy").exists() && window.host.desk.is_none());
    }

    #[test]
    fn a_folder_without_a_project_is_told_and_stays_as_it_is() {
        let dir = scratch();
        let mut window = Window::welcome(dir.clone(), &[]);
        window.host.chosen(Choice::Open(dir.join("config")));
        window.frame(vec![]);
        assert!(window.host.desk.is_none());
        assert!(window.find("no project").is_some());
        assert!(!dir.join("config/main.ecl").exists());
    }

    #[test]
    fn a_project_that_is_gone_can_only_be_forgotten() {
        let dir = scratch();
        let gone = dir.join("gone/main.ecl");
        let mut window = Window::welcome(dir.clone(), &[&gone]);
        window.click("not there any more");
        assert!(window.host.desk.is_none());
        let cross = window.find("×").expect("under the pointer");
        window.click_at(cross);
        assert!(window.find("No projects yet").is_some());
        assert_eq!(Recent::load(&dir.join("config").join(recent::FILE)).projects.len(), 0);
    }

    #[test]
    fn a_project_in_the_folder_it_was_started_in_is_first() {
        let dir = scratch();
        let (a, b) = (project(&dir, "amplifier"), project(&dir, "blinker"));
        Recent::add(&dir.join("config").join(recent::FILE), &b).unwrap();
        let host = Host::welcome(a.parent().unwrap(), dir.join("config"));
        let window = Window::on(host, dir);
        assert!(window.find("this folder").is_some());
        assert!(window.find("amplifier").unwrap().y < window.find("blinker").unwrap().y);
    }

    /// A window on `amplifier`, with a change, that is asked for `blinker`.
    fn leaving() -> (Window, PathBuf, PathBuf) {
        let dir = scratch();
        let (a, b) = (project(&dir, "amplifier"), project(&dir, "blinker"));
        let config = dir.join("config");
        Recent::add(&config.join(recent::FILE), &b).unwrap();
        let host = Host::open(launch::existing(&a).unwrap(), config);
        let mut window = Window::on(host, dir);
        window.host.desk.as_mut().unwrap().workbench.set_buffer("R1 = 22k\n".into());
        window.press(Modifiers::COMMAND, Key::O);
        window.click("blinker");
        assert!(window.find("Save your changes?").is_some());
        assert_eq!(window.host.root.as_ref(), Some(&a), "still here");
        (window, a, b)
    }

    #[test]
    fn going_to_another_project_saves_what_is_unsaved_if_so_wanted() {
        let (mut window, a, b) = leaving();
        window.click("Save and open");
        assert_eq!(window.host.root, Some(b));
        assert_eq!(std::fs::read_to_string(a).unwrap(), "R1 = 22k\n");

        let (mut window, a, b) = leaving();
        window.click("Open without saving");
        assert_eq!(window.host.root, Some(b));
        assert_eq!(std::fs::read_to_string(a).unwrap(), "R1 = 10k\n");
    }

    #[test]
    fn staying_keeps_the_project_and_the_change() {
        let (mut window, a, _) = leaving();
        window.click("Cancel");
        assert_eq!(window.host.root.as_ref(), Some(&a));
        assert_eq!(window.buffer(), "R1 = 22k\n");
        // And without another question the dialog comes and goes.
        window.press(Modifiers::COMMAND, Key::O);
        assert!(window.host.welcome.is_some());
        window.press(Modifiers::NONE, Key::Escape);
        assert!(window.host.welcome.is_none());
        assert_eq!(window.buffer(), "R1 = 22k\n");
    }

    #[test]
    fn keys_do_not_reach_the_project_under_the_dialog() {
        let (mut window, a, _) = leaving();
        window.click("Cancel");
        window.press(Modifiers::COMMAND, Key::O);
        window.press(Modifiers::COMMAND, Key::S);
        assert_eq!(std::fs::read_to_string(a).unwrap(), "R1 = 10k\n");
    }
}
