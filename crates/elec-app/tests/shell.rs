//! End-to-end over the command layer: the project named on the command
//! line, a shell over it, keys and palette actions.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use elec_app::action::Action;
use elec_app::key::Key;
use elec_app::keymap::{Context, Keymap};
use elec_app::launch::load;
use elec_app::shell::{Mode, Shell};
use elec_kicad::project as files;

/// A temporary directory, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("elec-app-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// Creates `robot.kicad_pro` with its root sheet and sidecar inside,
    /// and one symbol on the sheet so the shell's canvas is not empty.
    fn init_project(&self) -> PathBuf {
        let pro = files::init(&self.0.join("robot.kicad_pro").to_string_lossy()).unwrap();
        let sch = self.0.join("robot.kicad_sch");
        let mut file =
            elec_kicad::sch::read_schematic(&std::fs::read_to_string(&sch).unwrap()).unwrap();
        let symbol = elec_core::schematic::SymbolInstance::new(
            "Device:R",
            elec_core::geometry::Placement {
                position: elec_core::geometry::Point {
                    x: elec_core::geometry::Millimetres(60.0),
                    y: elec_core::geometry::Millimetres(50.0),
                },
                rotation: elec_core::geometry::Degrees(0.0),
                mirror: None,
            },
        );
        file.document
            .items
            .push(elec_core::schematic::Item::Symbol(symbol));
        std::fs::write(&sch, elec_kicad::sch::write_schematic(&file)).unwrap();
        pro.kicad_pro
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn args(list: &[&str]) -> Vec<OsString> {
    list.iter().map(OsString::from).collect()
}

fn cwd() -> &'static Path {
    Path::new("/home/me")
}

/// Opens the project `args` names and puts a shell over it.
fn launch(list: &[&str]) -> Shell {
    let launched = load(&args(list), cwd()).unwrap();
    Shell::new(launched.project)
}

fn type_query(shell: &mut Shell, query: &str) {
    for c in query.chars() {
        shell.key(Key::Char(c));
    }
}

#[test]
fn the_project_on_the_command_line_is_opened_into_the_shell() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();

    let shell = launch(&[kicad_pro.to_str().unwrap()]);
    assert_eq!(shell.project().kicad_pro, kicad_pro);
    assert_eq!(
        shell.project().root_schematic,
        scratch.path().join("robot.kicad_sch")
    );
    assert_eq!(shell.mode(), Mode::Normal);
    assert_eq!(shell.status(), "robot: no boards");
}

#[test]
fn a_palette_action_runs_on_the_opened_project() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();
    let mut project = files::open(&kicad_pro).unwrap();
    elec_core::command::add_board(&mut project, "main", vec!["/".to_string()]).unwrap();
    elec_core::command::add_board(&mut project, "panel", vec![]).unwrap();
    files::save(&project).unwrap();

    // The project is read from disk, as the application reads it.
    let mut shell = launch(&[scratch.path().to_str().unwrap()]);
    assert_eq!(shell.status(), "robot: boards: main, panel");
    shell.run(Action::ShowBoards);

    shell.key(Key::Ctrl('k'));
    assert_eq!(shell.mode(), Mode::Palette);
    type_query(&mut shell, "brd");
    assert_eq!(shell.palette().selection(), Some(Action::ShowBoards));
    assert_eq!(shell.key(Key::Enter), Some(Action::PaletteRun));
    assert_eq!(shell.mode(), Mode::Normal);
    assert_eq!(shell.status(), "boards: main, panel");
}

#[test]
fn the_help_overlay_lists_the_keys_of_the_active_mode() {
    let scratch = Scratch::new();
    scratch.init_project();
    // From the command line: the project directory.
    let mut shell = launch(&[scratch.path().to_str().unwrap()]);
    shell.key(Key::Char('?'));
    assert_eq!(shell.mode(), Mode::Help);
    let keys: Vec<String> = shell.help().into_iter().map(|e| e.key).collect();
    assert!(keys.contains(&"Ctrl+K".to_string()));
    assert!(keys.contains(&"Esc".to_string()));
}

/// What `action` did to `shell`, by its observable effect.
fn effect(shell: &Shell, action: Action) -> &'static str {
    match action {
        Action::Quit if shell.wants_quit() => "quit",
        Action::OpenPalette if shell.mode() == Mode::Palette => "palette opened",
        Action::ToggleHelp if shell.mode() == Mode::Help => "help opened",
        Action::Close if shell.mode() == Mode::Normal => "closed",
        Action::ShowBoards if shell.status() == "no boards" => "boards shown",
        Action::Undo | Action::Redo => "history changed",
        Action::SelectAll if !shell.selection().is_empty() => "everything selected",
        Action::ClearSelection if shell.selection().is_empty() => "nothing selected",
        Action::PanLeft
        | Action::PanDown
        | Action::PanUp
        | Action::PanRight
        | Action::ZoomIn
        | Action::ZoomOut
        | Action::ZoomFit => "view moved",
        _ => "nothing",
    }
}

#[test]
fn every_keybinding_dispatches_its_action_on_an_opened_project() {
    let scratch = Scratch::new();
    scratch.init_project();

    // Normal mode, in every context the keymap defines.
    for context in Context::ALL {
        for binding in elec_app::keymap::Keymap::default().bindings(context) {
            let mut shell = launch(&[scratch.path().to_str().unwrap()]);
            shell.set_context(context);
            // A selected item, so the selection actions have something to
            // select and clear: the scratch sheet is empty.
            let one = uuid::Uuid::new_v4();
            shell.select(one, false);
            let before = shell.viewport();
            assert_eq!(
                shell.key(binding.key),
                Some(binding.action),
                "{} {}",
                context.id(),
                binding.key
            );
            let expected = match binding.action {
                Action::Quit => "quit",
                Action::OpenPalette => "palette opened",
                Action::ToggleHelp => "help opened",
                Action::ShowBoards => "boards shown",
                Action::Undo | Action::Redo => "history changed",
                Action::SelectAll => "everything selected",
                Action::ClearSelection => "nothing selected",
                Action::BoxSelectStart | Action::BoxSelectEnd => "nothing",
                Action::Recover | Action::DiscardRecovery => "nothing",
                Action::PanLeft
                | Action::PanDown
                | Action::PanUp
                | Action::PanRight
                | Action::ZoomIn
                | Action::ZoomOut
                | Action::ZoomFit => "view moved",
                other => panic!("unexpected {context:?} action {other:?}"),
            };
            if matches!(
                binding.action,
                Action::PanLeft
                    | Action::PanDown
                    | Action::PanUp
                    | Action::PanRight
                    | Action::ZoomIn
                    | Action::ZoomOut
            ) {
                // A pan or a zoom moves the view; whether the viewport
                // changed is what the action did. A fit may be a no-op when
                // the drawing already fits, so it is not checked here.
                assert_ne!(shell.viewport(), before, "{} {}", context.id(), binding.key);
            }
            assert_eq!(
                effect(&shell, binding.action),
                expected,
                "{} {}",
                context.id(),
                binding.key
            );
        }
    }

    // Palette mode, opened with Ctrl+K.
    let opened = launch(&[scratch.path().to_str().unwrap()]);
    for binding in opened.bindings(Mode::Palette) {
        let mut shell = launch(&[scratch.path().to_str().unwrap()]);
        shell.key(Key::Ctrl('k'));
        let before = shell.palette().clone();
        assert_eq!(
            shell.key(binding.key),
            Some(binding.action),
            "{}",
            binding.key
        );
        match binding.action {
            Action::Close => assert_eq!(shell.mode(), Mode::Normal),
            Action::PaletteBackspace => {
                assert_eq!(shell.mode(), Mode::Palette);
                assert_eq!(
                    shell.palette().query,
                    before.query,
                    "an empty query stays empty"
                );
            }
            Action::PaletteDown => assert!(shell.is_selected(1)),
            Action::PaletteUp => assert!(shell.is_selected(7), "wraps to the last entry"),
            Action::PaletteRun => {
                assert_eq!(shell.mode(), Mode::Normal);
                assert_eq!(shell.status(), "no boards", "runs the first entry, Boards");
            }
            other => panic!("unexpected palette action {other:?}"),
        }
    }

    // Help mode, over normal.
    let opened = launch(&[scratch.path().to_str().unwrap()]);
    for binding in opened.bindings(Mode::Help) {
        let mut shell = launch(&[scratch.path().to_str().unwrap()]);
        shell.key(Key::Char('?'));
        assert_eq!(shell.mode(), Mode::Help);
        assert_eq!(
            shell.key(binding.key),
            Some(binding.action),
            "{}",
            binding.key
        );
        assert_eq!(shell.mode(), Mode::Normal, "{}", binding.key);
    }
}

#[test]
fn a_keymap_file_rebinds_every_context_of_an_opened_project() {
    let scratch = Scratch::new();
    scratch.init_project();
    let path = scratch.path().join("keymap.toml");
    std::fs::write(
        &path,
        r#"[global]
"z" = "app.quit"
[schematic]
"s" = "project.show_boards"
[pcb]
"p" = "palette.open"
[plotter]
"h" = "help.toggle"
"#,
    )
    .unwrap();
    let keymap = Keymap::load_from(&path).unwrap();

    // A key of the file dispatches its action, in its context and in no other.
    let cases = [
        (Context::Schematic, 's', Action::ShowBoards, "boards shown"),
        (Context::Pcb, 'p', Action::OpenPalette, "palette opened"),
        (Context::Plotter, 'h', Action::ToggleHelp, "help opened"),
    ];
    for (context, key, action, expected) in cases {
        for other in Context::ALL {
            let mut shell = launch(&[scratch.path().to_str().unwrap()]).with_keymap(keymap.clone());
            shell.set_context(other);
            let ran = shell.key(Key::Char(key));
            if other == context {
                assert_eq!(ran, Some(action), "{} {key}", other.id());
                assert_eq!(effect(&shell, action), expected);
            } else {
                assert_eq!(ran, None, "{key} does nothing in {}", other.id());
            }
        }
    }

    // A global key of the file works in every context.
    for context in Context::ALL {
        let mut shell = launch(&[scratch.path().to_str().unwrap()]).with_keymap(keymap.clone());
        shell.set_context(context);
        assert_eq!(
            shell.key(Key::Char('z')),
            Some(Action::Quit),
            "{}",
            context.id()
        );
        assert!(shell.wants_quit());
        assert_eq!(
            shell.key(Key::Ctrl('k')),
            None,
            "the file replaced the defaults"
        );
    }
}

#[test]
fn a_change_is_recorded_undone_and_redone_through_the_keys() {
    use elec_core::geometry::{Degrees, Placement, Point};
    use elec_core::schematic::{Item, SymbolInstance};

    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();

    // Put a symbol in the root sheet so a move has something to move.
    {
        let root = scratch.path().join("robot.kicad_sch");
        let text = std::fs::read_to_string(&root).unwrap();
        let mut file = elec_kicad::sch::read_schematic(&text).unwrap();
        let symbol = SymbolInstance::new(
            "Device:R",
            Placement {
                position: Point {
                    x: elec_core::geometry::Millimetres(60.0),
                    y: elec_core::geometry::Millimetres(70.0),
                },
                rotation: Degrees(0.0),
                mirror: None,
            },
        );
        file.document.items.push(Item::Symbol(symbol));
        std::fs::write(&root, elec_kicad::sch::write_schematic(&file)).unwrap();
    }

    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    shell.canvas_seen(elec_app::shell::HOME_CANVAS);
    let original = shell.sheet().file.document.clone();

    // The change set builder of elec-core moves the symbol on the grid.
    let symbol = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            Item::Symbol(symbol) => Some(symbol.uuid),
            _ => None,
        })
        .unwrap();
    let changes = elec_core::placement::move_item(
        &shell.sheet().file.document,
        symbol,
        Point {
            x: elec_core::geometry::Millimetres(120.0),
            y: elec_core::geometry::Millimetres(60.0),
        },
        elec_core::geometry::DEFAULT_GRID,
    )
    .unwrap();
    shell.apply_change(&changes);
    assert_ne!(shell.sheet().file.document, original);
    assert!(shell.history().can_undo());
    assert!(!shell.history().can_redo());

    // `u` undoes, `U` redoes.
    shell.key(Key::Char('u'));
    assert_eq!(shell.sheet().file.document, original);
    assert!(!shell.history().can_undo());
    assert!(shell.history().can_redo());

    shell.key(Key::Char('U'));
    assert_ne!(shell.sheet().file.document, original);
    assert!(shell.history().can_undo());
    assert!(!shell.history().can_redo());
}
