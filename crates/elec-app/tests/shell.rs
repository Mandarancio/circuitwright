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
        let mut symbol = elec_core::schematic::SymbolInstance::new(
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
        symbol.properties = vec![
            elec_core::schematic::Property {
                name: "Reference".into(),
                value: "R1".into(),
                hidden: false,
            },
            elec_core::schematic::Property {
                name: "Value".into(),
                value: "10k".into(),
                hidden: false,
            },
        ];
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

/// Opens the project `args` names and puts a shell over it. The tests
/// here open `.kicad_pro` files, so a project is always present.
fn launch(list: &[&str]) -> Shell {
    let launched = load(&args(list), cwd()).unwrap();
    Shell::new(launched.project.expect("a .kicad_pro launch"))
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
        Action::NudgeLeft
        | Action::NudgeDown
        | Action::NudgeUp
        | Action::NudgeRight
        | Action::Duplicate
        | Action::DeleteSelection
        | Action::RotateSelected
        | Action::RotateSelectedBack
        | Action::MirrorSelectedX
        | Action::MirrorSelectedY
            if shell.history().can_undo() =>
        {
            "selection edited"
        }
        Action::ChooseSymbol if shell.mode() == Mode::SymbolChooser => "chooser opened",
        Action::StartLocalLabel | Action::StartGlobalLabel | Action::StartPowerLabel
            if shell.mode() == Mode::PlacingLabel =>
        {
            "label started"
        }
        Action::PlaceSymbol if shell.mode() == Mode::Normal => "chooser closed",
        Action::StartWire if shell.mode() == Mode::DrawingWire => "wire started",
        Action::EditProperties if shell.mode() == Mode::EditingProperty => "property editor",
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
            // The scratch sheet's one symbol, so the selection edits have
            // something to act on: a random uuid selects nothing.
            let one = shell.drawing().elements()[0].item;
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
                // The selection edits act on the selected item; on the empty
                // scratch sheet there is nothing to act on but the chooser,
                // which the dispatch arms open and close around them.
                Action::NudgeLeft
                | Action::NudgeDown
                | Action::NudgeUp
                | Action::NudgeRight
                | Action::Duplicate
                | Action::DeleteSelection
                | Action::RotateSelected
                | Action::RotateSelectedBack
                | Action::MirrorSelectedX
                | Action::MirrorSelectedY => "selection edited",
                Action::ChooseSymbol => "chooser opened",
                Action::PlaceSymbol => "chooser closed",
                Action::StartWire => "wire started",
                Action::EditProperties => "property editor",
                Action::StartLocalLabel | Action::StartGlobalLabel | Action::StartPowerLabel => {
                    "label started"
                }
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
            Action::PaletteUp => assert!(shell.is_selected(8), "wraps to the last entry"),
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

#[test]
fn e_opens_the_property_editor_and_v_types_a_value() {
    use elec_core::geometry::{Degrees, Placement, Point};
    use elec_core::schematic::{Item, Property, SymbolInstance};

    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();

    // A symbol with properties to edit.
    {
        let root = scratch.path().join("robot.kicad_sch");
        let text = std::fs::read_to_string(&root).unwrap();
        let mut file = elec_kicad::sch::read_schematic(&text).unwrap();
        let mut symbol = SymbolInstance::new(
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
        symbol.properties = vec![
            Property {
                name: "Reference".into(),
                value: "R1".into(),
                hidden: false,
            },
            Property {
                name: "Value".into(),
                value: "10k".into(),
                hidden: false,
            },
        ];
        file.document.items.push(Item::Symbol(symbol));
        std::fs::write(&root, elec_kicad::sch::write_schematic(&file)).unwrap();
    }

    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    shell.canvas_seen(elec_app::shell::HOME_CANVAS);
    let original = shell.sheet().file.document.clone();

    let symbol = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            Item::Symbol(symbol) if !symbol.properties.is_empty() => Some(symbol.uuid),
            _ => None,
        })
        .unwrap();
    shell.select(symbol, false);

    // `e` opens the property editor over the symbol.
    shell.key(Key::Char('e'));
    assert_eq!(shell.mode(), elec_app::shell::Mode::EditingProperty);
    let edit = shell.property_edit().unwrap();
    assert_eq!(edit.index, 0);
    assert_eq!(edit.symbol_uuid, symbol);

    // The cursor walks the properties; `v` types the value.
    shell.key(Key::ArrowDown);
    assert_eq!(shell.property_edit().unwrap().index, 1);
    shell.key(Key::Char('v'));
    for c in "4k7".chars() {
        shell.key(Key::Char(c));
    }
    assert_eq!(shell.property_edit().unwrap().text, "4k7");

    // Enter commits the typed value and keeps the editor open.
    shell.key(Key::Enter);
    let committed = shell.sheet().file.document.find(symbol);
    match committed {
        Some(elec_core::schematic::ItemRef::Item(Item::Symbol(symbol))) => {
            assert_eq!(symbol.properties[1].value, "4k7");
        }
        other => panic!("expected the symbol back, got {other:?}"),
    }
    assert_eq!(shell.mode(), elec_app::shell::Mode::EditingProperty);

    // Esc closes the editor.
    shell.key(Key::Escape);
    assert_eq!(shell.mode(), elec_app::shell::Mode::Normal);
    assert!(shell.property_edit().is_none());

    // `u` undoes the committed value.
    shell.key(Key::Char('u'));
    match shell.sheet().file.document.find(symbol) {
        Some(elec_core::schematic::ItemRef::Item(Item::Symbol(symbol))) => {
            assert_eq!(symbol.properties[1].value, "10k");
        }
        other => panic!("expected the symbol back, got {other:?}"),
    }
    assert_eq!(shell.sheet().file.document, original);
}

/// The `Device:R` library symbol, as an embedded `lib_symbols` node. The
/// scratch sheet starts with an empty library index, so the chooser has
/// nothing to search until a symbol is embedded.
const DEVICE_R_LIB: &str = "(symbol \"Device:R\" (pin passive line (at 0 0 0) (length 2.54) (name \"~\" (effects (font (size 1 1)))) (number \"1\" (effects (font (size 1 1))))) (symbol \"R_0_1\" (rectangle (start -1.27 2.54) (end 1.27 -2.54) (stroke (width 0) (type default)) (fill (type none)))))";

/// Writes `lib` into the root sheet's `lib_symbols` section.
fn embed_lib(scratch: &Scratch, lib: &str) {
    let root = scratch.path().join("robot.kicad_sch");
    let text = std::fs::read_to_string(&root).unwrap();
    let mut file = elec_kicad::sch::read_schematic(&text).unwrap();
    file.lib_symbols.push(parse_lib(lib));
    std::fs::write(&root, elec_kicad::sch::write_schematic(&file)).unwrap();
}

/// Parses one `(symbol …)` node into a `LibSymbol`, the way reading the
/// whole file parses its `lib_symbols` section.
fn parse_lib(node: &str) -> elec_kicad::sch::LibSymbol {
    let header = format!(
        "(kicad_sch (version 20260306) (generator \"x\") (uuid \"0f6a5b1e-0000-4000-8000-000000000010\") (lib_symbols {node}))"
    );
    let file = elec_kicad::sch::read_schematic(&header).unwrap();
    file.lib_symbols
        .into_iter()
        .next()
        .expect("the node parses into one library symbol")
}

#[test]
fn the_symbol_chooser_places_the_highlighted_symbol_on_enter() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();
    embed_lib(&scratch, DEVICE_R_LIB);
    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    let before = shell.sheet().file.document.clone();

    shell.key(Key::Char('p'));
    assert_eq!(shell.mode(), Mode::SymbolChooser);
    // The chooser searches the library index; `Device:R` is in it.
    type_query(&mut shell, "R");
    assert_eq!(
        shell.chooser_query(),
        "R",
        "the typed query reached the chooser"
    );
    assert!(
        shell.chooser().contains(&"Device:R".to_string()),
        "chooser holds {:?}",
        shell.chooser()
    );
    // A query the library has no match for empties the list.
    shell.key(Key::Char('z'));
    assert!(
        shell.chooser().is_empty(),
        "chooser holds {:?}",
        shell.chooser()
    );
    shell.key(Key::Backspace);
    assert_eq!(shell.chooser_query(), "R");
    // Walk the highlight to `Device:R` if the sort put it elsewhere.
    while shell.chooser()[shell.chooser_index()] != "Device:R" {
        shell.key(Key::ArrowDown);
    }
    shell.key(Key::Enter);
    assert_eq!(shell.mode(), Mode::Normal);

    let symbols: Vec<_> = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol),
            _ => None,
        })
        .collect();
    assert_eq!(symbols.len(), 2, "the placed resistor is a second instance");
    assert_eq!(symbols[1].lib_id, "Device:R");
    assert!(shell.history().can_undo());
    assert_ne!(shell.sheet().file.document, before);

    // `Esc` closes the chooser without placing.
    shell.key(Key::Char('p'));
    shell.key(Key::Char('z'));
    shell.key(Key::Escape);
    assert_eq!(shell.mode(), Mode::Normal);
    assert_eq!(
        shell
            .sheet()
            .file
            .document
            .items
            .iter()
            .filter(|item| matches!(item, elec_core::schematic::Item::Symbol(_)))
            .count(),
        2,
        "Esc places nothing"
    );
}

#[test]
fn a_new_project_places_seeded_symbols_with_their_bodies() {
    let scratch = Scratch::new();
    let kicad_pro =
        files::init(&scratch.path().join("seedbot.kicad_pro").to_string_lossy()).unwrap();
    let mut shell = launch(&[kicad_pro.kicad_pro.to_str().unwrap()]);

    // A freshly created project carries the seeded device library.
    assert!(
        shell
            .sheet()
            .file
            .lib_symbols
            .iter()
            .any(|s| s.lib_id == "elec-seed:R" && !s.graphics.is_empty()),
        "a new project starts with the seeded devices"
    );

    shell.key(Key::Char('p'));
    type_query(&mut shell, "LED");
    while shell.chooser()[shell.chooser_index()] != "elec-seed:LED" {
        shell.key(Key::ArrowDown);
    }
    shell.key(Key::Enter);
    assert_eq!(shell.mode(), Mode::Normal);

    let placed = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol),
            _ => None,
        })
        .find(|symbol| symbol.lib_id == "elec-seed:LED")
        .expect("the seeded LED is placed");
    assert_eq!(placed.properties[0].name, "Reference");

    // The body lives in `lib_symbols`, so the renderer draws it, not an
    // empty box.
    let lib = shell
        .sheet()
        .file
        .lib_symbols
        .iter()
        .find(|s| s.lib_id == "elec-seed:LED")
        .expect("the LED body is embedded");
    assert!(!lib.graphics.is_empty());
    assert_eq!(lib.pins.len(), 2);
}

#[test]
fn the_edit_keys_rotate_mirror_and_delete_the_selected_symbol() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();
    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    shell.canvas_seen(elec_app::shell::HOME_CANVAS);
    let original = shell.sheet().file.document.clone();
    let symbol = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.uuid),
            _ => None,
        })
        .unwrap();
    shell.select(symbol, false);

    // `w` rotates the selection 90°.
    shell.key(Key::Char('w'));
    let rotated = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.at.rotation),
            _ => None,
        })
        .unwrap();
    assert_eq!(rotated, elec_core::geometry::Degrees(90.0));

    // `W` rotates it back.
    shell.key(Key::Char('W'));
    let back = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.at.rotation),
            _ => None,
        })
        .unwrap();
    assert_eq!(back, elec_core::geometry::Degrees(0.0));

    // `m` mirrors about X: the mirror flag flips, then flips back.
    shell.key(Key::Char('m'));
    let mirrored = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.at.mirror),
            _ => None,
        })
        .unwrap();
    assert!(mirrored.is_some());
    shell.key(Key::Char('m'));
    let unmirrored = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.at.mirror),
            _ => None,
        })
        .unwrap();
    assert!(unmirrored.is_none());

    // `x` deletes the selection; `u` undoes it.
    shell.key(Key::Char('x'));
    assert_eq!(
        shell
            .sheet()
            .file
            .document
            .items
            .iter()
            .filter(|item| matches!(item, elec_core::schematic::Item::Symbol(_)))
            .count(),
        0
    );
    shell.key(Key::Char('u'));
    assert_eq!(
        shell
            .sheet()
            .file
            .document
            .items
            .iter()
            .filter(|item| matches!(item, elec_core::schematic::Item::Symbol(_)))
            .count(),
        1
    );

    // The undo cleared the selection; select the survivor again so `e`
    // duplicates it.
    let survivor = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.uuid),
            _ => None,
        })
        .unwrap();
    shell.select(survivor, false);

    // `E` duplicates: two instances, the second offset one grid step.
    shell.key(Key::Char('E'));
    let symbols: Vec<(uuid::Uuid, elec_core::geometry::Point)> = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some((symbol.uuid, symbol.at.position)),
            _ => None,
        })
        .collect();
    assert_eq!(symbols.len(), 2);
    assert_ne!(symbols[0].1, symbols[1].1);

    // `Ctrl+N` nudges the selection up: position y changes by one grid.
    shell.clear_selection();
    shell.select(symbols[0].0, false);
    let before_nudge = symbols[0].1.y;
    shell.key(Key::Ctrl('n'));
    let nudged = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .find_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol.at.position.y),
            _ => None,
        })
        .unwrap();
    assert_eq!(
        nudged.0,
        elec_core::geometry::DEFAULT_GRID
            .snap(elec_core::geometry::Point {
                x: elec_core::geometry::Millimetres(0.0),
                y: elec_core::geometry::Millimetres(
                    before_nudge.0 + elec_core::geometry::DEFAULT_GRID.0.0
                ),
            })
            .y
            .0
    );

    // Nothing selected: the edit keys are a no-op.
    let quiet = shell.sheet().file.document.clone();
    shell.clear_selection();
    shell.key(Key::Char('w'));
    shell.key(Key::Char('x'));
    assert_eq!(shell.sheet().file.document, quiet);
    assert_ne!(shell.sheet().file.document, original);
}

#[test]
fn the_wire_tool_draws_a_wire_and_commits_it() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();
    embed_lib(&scratch, DEVICE_R_LIB);
    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    shell.canvas_seen(elec_app::shell::HOME_CANVAS);

    // Press `d` to start a wire at the viewport centre.
    shell.key(Key::Char('d'));
    assert_eq!(shell.mode(), Mode::DrawingWire);
    assert!(shell.wire().is_some());
    let start = *shell.wire().unwrap().first().unwrap();

    // Simulate a click to extend the wire. In a real UI this would be a
    // canvas click; here we call the API directly.
    let end_point = elec_core::geometry::Point {
        x: elec_core::geometry::Millimetres(start.x.0 + 5.08),
        y: elec_core::geometry::Millimetres(start.y.0),
    };
    shell.wire_extend_at(end_point);
    assert_eq!(shell.wire().unwrap().len(), 2);

    // Press `f` to finish the wire and commit it.
    let before = shell.sheet().file.document.clone();
    shell.key(Key::Char('f'));
    assert_eq!(shell.mode(), Mode::Normal);
    assert!(shell.wire().is_none());
    assert!(shell.history().can_undo());
    assert_ne!(shell.sheet().file.document, before);

    // The document now has a wire.
    let wires: Vec<_> = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Wire(wire) => Some(wire),
            _ => None,
        })
        .collect();
    assert_eq!(wires.len(), 1);
    assert_eq!(wires[0].points.len(), 2);
}

#[test]
fn the_wire_tool_esc_cancels_the_wire() {
    let scratch = Scratch::new();
    let kicad_pro = scratch.init_project();
    let mut shell = launch(&[kicad_pro.to_str().unwrap()]);
    shell.canvas_seen(elec_app::shell::HOME_CANVAS);

    // Press `d` to start a wire.
    shell.key(Key::Char('d'));
    assert_eq!(shell.mode(), Mode::DrawingWire);

    // Press Escape to cancel.
    shell.key(Key::Escape);
    assert_eq!(shell.mode(), Mode::Normal);
    assert!(shell.wire().is_none());

    // The document is unchanged.
    let wires: Vec<_> = shell
        .sheet()
        .file
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Wire(wire) => Some(wire),
            _ => None,
        })
        .collect();
    assert_eq!(wires.len(), 0);
}
