use super::*;
use egui::{Event, Modifiers, PointerButton};
use std::path::PathBuf;

mod by_hand;
const CODE: &str = "VCC = rail(\"VCC\", 5V)
GND = gnd()
R1 = res \"10k\" ref=R1
R2 = res \"20k\" ref=R2
VCC -- R1.pin1
R1.pin2 -- R2.pin1
R2.pin2 -- GND
board \"b\" {
    place R1 at (10, 10) on F.Cu
    place R2 at (30, 10) on F.Cu
}
";

/// A window on a project of its own, and the frames it is shown.
struct Window {
    ctx: egui::Context,
    desk: Desk,
    dir: PathBuf,
    time: f64,
    /// Whose turn it is with the libraries. Goes after all else.
    turn: Option<std::sync::MutexGuard<'static, ()>>,
}

impl std::ops::Drop for Window {
    fn drop(&mut self) {
        // Only then, for all others read the catalogue anew after it.
        if self.turn.is_some() {
            cw_kicad::installed::leave_project(&self.dir);
        }
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

impl Window {
    fn open() -> Self {
        let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ecl"), CODE).unwrap();
        Self::on(dir)
    }

    fn on(dir: PathBuf) -> Self {
        let files =
            Files { project: dir.join(".elec/layout.toml"), user: dir.join("user/layout.toml") };
        let desk = Desk::new(Workbench::open(dir.clone()), None, files);
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut window = Self { ctx, desk, dir, time: 0.0, turn: None };
        window.frame(vec![]);
        window.frame(vec![]);
        window
    }

    fn frame(&mut self, events: Vec<Event>) -> egui::FullOutput {
        self.time += 0.02;
        let modifiers = events
            .iter()
            .find_map(|event| match event {
                Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
            time: Some(self.time),
            modifiers,
            events,
            ..Default::default()
        };
        self.ctx.run(input, |ctx| self.desk.ui(ctx))
    }

    /// Lets every movement come to its end.
    fn rest(&mut self) {
        for _ in 0..50 {
            self.frame(vec![]);
        }
    }

    fn press(&mut self, modifiers: Modifiers, key: EguiKey) {
        self.frame(vec![Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }]);
        self.frame(vec![]);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        let button = |pos, pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for step in 1..=4 {
            self.frame(vec![Event::PointerMoved(from.lerp(to, step as f32 / 4.0))]);
        }
        self.frame(vec![button(to, false)]);
        self.frame(vec![]);
    }

    fn area(&self, view: View) -> (AreaId, Rect) {
        let area = self.desk.placed.areas.iter().find(|area| area.1 == view);
        area.map(|area| (area.0, area.2)).unwrap_or_else(|| panic!("no {view:?}"))
    }

    /// An empty spot of the view's header.
    fn header(&self, view: View) -> Pos2 {
        let rect = self.area(view).1;
        pos2(rect.right() - 110.0, rect.top() + HEADER / 2.0)
    }
}

#[test]
fn every_view_of_every_workspace_draws() {
    let mut window = Window::open();
    for index in 0..window.desk.layout.workspaces.len() {
        window.desk.layout.active = index;
        assert!(!window.frame(vec![]).shapes.is_empty());
    }
    for view in View::ALL {
        window.desk.layout = Layout::single(view);
        assert!(!window.frame(vec![]).shapes.is_empty(), "{view:?}");
    }
}

#[test]
fn a_border_follows_the_pointer() {
    let mut window = Window::open();
    let border = window.desk.placed.borders[0].rect;
    let to = border.center() + vec2(120.0, 0.0);
    window.drag(border.center(), to);
    let moved = window.desk.placed.borders[0].rect.center();
    assert!((moved.x - to.x).abs() < 3.0, "{moved} against {to}");
}

#[test]
fn an_area_dropped_on_the_middle_of_another_swaps_with_it() {
    let mut window = Window::open();
    let (editor, pcb) = (window.area(View::Editor).1, window.area(View::Pcb).1);
    window.drag(window.header(View::Editor), pcb.center());
    assert_eq!(window.area(View::Editor).1, pcb);
    assert_eq!(window.area(View::Pcb).1, editor);
}

#[test]
fn an_area_dropped_on_a_side_docks_there() {
    let mut window = Window::open();
    let schematic = window.area(View::Schematic).1;
    let edge = pos2(schematic.right() - 10.0, schematic.center().y);
    window.drag(window.header(View::Pcb), edge);
    let (schematic, pcb) = (window.area(View::Schematic).1, window.area(View::Pcb).1);
    assert!(pcb.left() > schematic.right() && pcb.top() == schematic.top());
}

#[test]
fn an_area_dropped_on_itself_stays() {
    let mut window = Window::open();
    let before = window.desk.layout.clone();
    let from = window.header(View::Schematic);
    window.drag(from, from + vec2(-40.0, 60.0));
    assert_eq!(window.desk.layout, before);
}

#[test]
fn a_corner_dragged_inward_splits_the_area_there() {
    let mut window = Window::open();
    let count = window.desk.placed.areas.len();
    let rect = window.area(View::Schematic).1;
    let from = rect.right_bottom() + vec2(-5.0, -5.0);
    let to = pos2(rect.left() + 0.6 * rect.width(), rect.bottom() - 20.0);
    window.drag(from, to);
    assert_eq!(window.desk.placed.areas.len(), count + 1);
    assert!((window.area(View::Schematic).1.right() - to.x).abs() < 8.0);
}

#[test]
fn a_corner_dragged_over_its_neighbour_joins_them() {
    let mut window = Window::open();
    let (pcb, model) = (window.area(View::Pcb).1, window.area(View::View3d).1);
    window.drag(pcb.right_bottom() + vec2(-5.0, -5.0), model.center());
    assert!(!window.desk.shows(View::View3d));
    assert_eq!(window.area(View::Pcb).1.right(), model.right());
}

#[test]
fn typing_in_the_editor_updates_the_schematic_and_the_board() {
    let mut window = Window::open();
    window.desk.workbench.pending_show = Some(CODE.len());
    window.frame(vec![]);
    let editor = window.area(View::Editor).1;
    let at = pos2(editor.left() + 200.0, editor.top() + HEADER + 300.0);
    window.drag(at, at);
    window.press(Modifiers::COMMAND, EguiKey::End);
    window.frame(vec![Event::Text("R3 = res \"1k\" ref=R3".into())]);
    window.frame(vec![]);
    let workbench = &window.desk.workbench;
    assert!(workbench.buffer.contains("R3"), "{}", workbench.buffer);
    assert!(workbench.dirty());
    assert!(!workbench.outdated(), "{:?}", workbench.diagnostics);
    let parts = workbench.schematic.as_ref().unwrap().items.iter().filter(|item| {
        matches!(item, cw_core::schematic::Item::Symbol(s) if cw_thermal::reference_of(s) == "R3")
    });
    assert_eq!(parts.count(), 1);
}

/// Moving the cursor in the code points out what it is on; and lets go of
/// what was picked in a view.
#[test]
fn the_views_show_what_the_cursor_is_on() {
    let mut window = Window::open();
    window.desk.workbench.select(Some("R1".into()));
    window.frame(vec![]);
    window.frame(vec![]);
    assert_eq!(window.desk.workbench.selected.as_deref(), Some("R1"));
    let place = |window: &Window, text: &str| window.desk.workbench.buffer.find(text).unwrap();
    for (text, label) in [("R2", "R2"), ("board", "")] {
        window.desk.workbench.pending_cursor = Some(place(&window, text));
        window.frame(vec![]);
        // By hand: to the right and back.
        window.press(Modifiers::NONE, EguiKey::ArrowRight);
        window.frame(vec![]);
        assert_eq!(window.desk.workbench.lit().label().unwrap_or_default(), label);
        assert_eq!(window.desk.workbench.selected, None);
    }
}

#[test]
fn a_part_of_the_circuit_is_shown_by_itself() {
    let mut window = Window::at(
        "|VCC = 5V\ncircuit load {\n    input a\n    R1 = 1k\n    a -- R1 -- GND\n}\nX1 = load { a = VCC }\nR7 = 1k\nVCC -- R7 -- GND\n",
    );
    window.desk.layout = Layout::single(View::Schematic);
    window.frame(vec![]);
    let shows = |window: &mut Window, text: &str| find(&window.frame(vec![]), text).is_some();
    assert!(shows(&mut window, "R7") && shows(&mut window, "X1_R1"));
    window.click("Whole circuit");
    window.click("X1 (load)");
    assert!(!shows(&mut window, "R7") && shows(&mut window, "X1_R1"));
    window.click("Up");
    assert!(shows(&mut window, "R7"));
}

/// The edge around the parts is only a guess until the code says it.
#[test]
fn the_outline_is_written_into_the_code() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    assert!(!window.desk.workbench.buffer.contains("size"));
    window.click("Write outline");
    let workbench = &window.desk.workbench;
    assert!(workbench.buffer.contains("    size "), "{}", workbench.buffer);
    assert!(workbench.pcb.board.as_ref().unwrap().outline.len() >= 4);
    assert!(find(&window.frame(vec![]), "Write outline").is_none());
}

/// The one at the top right, which is there in every workspace.
#[test]
fn the_run_button_runs_the_simulation() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    window.click("Run");
    assert!(window.desk.workbench.sim.running() || window.desk.workbench.sim.ran);
}

/// A finding of KiCad's leads to its line until the code changes.
#[test]
fn what_kicad_finds_is_among_the_problems() {
    use cw_build::checks::{Check, Finding, Report};
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Problems);
    window.frame(vec![]);
    let start = CODE.find("R2 = res").unwrap();
    let finding = Finding {
        check: Check::Board,
        kind: "courtyards_overlap".into(),
        severity: cw_lang::Severity::Error,
        message: "Courtyards overlap".into(),
        items: vec![],
        about: vec!["R2".into()],
        places: vec![cw_lang::Span { start, end: start + 2, file: 0 }],
        at: None,
    };
    let told = finding.told();
    let sources = window.desk.workbench.sources.clone();
    window.desk.workbench.kicad.found(Report { findings: vec![finding], excluded: 0, open_pins: 0 }, &sources);
    let shown = window.frame(vec![]);
    assert!(find(&shown, "Check with KiCad").is_some());
    assert!(find(&shown, "main.ecl:4").is_some());
    assert!(find(&shown, "courtyards_overlap").is_some());
    window.click(&told);
    // There is no code in view to take the cursor there yet.
    assert_eq!(window.desk.workbench.pending_show, Some(start));

    window.desk.workbench.set_buffer(CODE.replace("20k", "30k"));
    let shown = window.frame(vec![]);
    assert!(find(&shown, "check again").is_some());
    assert!(find(&shown, "main.ecl:4").is_none());
}

/// With the first file itself in the editor, and whether or not KiCad is there.
#[test]
fn a_check_with_kicad_says_that_it_runs_and_how_it_went() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Problems);
    let shown = window.frame(vec![]);
    assert!(find(&shown, "KiCad has not checked this yet").is_some());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while window.desk.workbench.routing() && std::time::Instant::now() < until {
        window.frame(vec![]);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // Its own time: beside other tests the routing may have taken most of that.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(120);
    window.click("Check with KiCad");
    assert!(window.desk.workbench.kicad.running().is_some() || window.desk.workbench.kicad.said.is_some());
    while window.desk.workbench.kicad.said.is_none() && std::time::Instant::now() < until {
        assert!(find(&window.frame(vec![]), "KiCad is checking").is_some() || window.desk.workbench.kicad.said.is_some());
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let told = window.desk.workbench.kicad.told().expect("it says how it went");
    assert_eq!(window.desk.workbench.message.as_ref(), Some(&told));
    assert!(find(&window.frame(vec![]), &told).is_some());
}

/// The list of keys goes down to the button that closes the dialog.
#[test]
fn the_settings_fill_their_dialog() {
    let mut window = Window::open();
    window.desk.perform(Command::Settings, &window.ctx.clone());
    let mut close = Vec::new();
    for tab in ["Keys", "Checks", "Tools", "General", "Keys"] {
        window.click(tab);
        close.push(find(&window.frame(vec![]), "Close").unwrap());
    }
    assert!(close.iter().all(|at| at.distance(close[0]) < 1.0), "{close:?}");
    let shown = window.frame(vec![]);
    let rows = Command::keyed().into_iter().filter_map(|command| find(&shown, &command.label()));
    let last = rows.map(|at| at.y).filter(|y| *y < close[0].y).fold(0.0, f32::max);
    assert!(close[0].y - last < 60.0, "{last} {close:?}");
}

#[test]
fn strictness_and_kicads_rules_are_set_in_the_settings() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Problems);
    window.frame(vec![]);
    window.click("Settings");
    let shown = window.frame(vec![]);
    for text in ["Connections without a track are errors", "check --strict", "Import rules from KiCad…"] {
        assert!(find(&shown, text).is_some(), "{text}");
    }
    window.click("Connections without a track are errors");
    assert!(window.desk.settings.strict);

    let rules = window.dir.join("amp.kicad_dru");
    let odd = "(version 1)\n(rule odd (constraint hole_size (min 1mm)))\n";
    std::fs::write(&rules, odd).unwrap();
    let mut preferences = window.desk.preferences.take().unwrap();
    preferences.import(&rules, &mut window.desk.workbench);
    window.desk.preferences = Some(preferences);
    let shown = window.frame(vec![]);
    assert!(find(&shown, "Imported 1 rule from amp.kicad_dru").is_some());
    assert_eq!(std::fs::read_to_string(window.dir.join("kicad.kicad_dru")).unwrap(), odd);
    // The design goes by them at once.
    let told = &window.desk.workbench.diagnostics;
    assert!(told.iter().any(|problem| problem.message.contains("odd")), "{told:?}");
    window.click("Open kicad.kicad_dru");
    assert!(window.desk.preferences.is_none());
    assert!(window.desk.workbench.buffer.contains("hole_size"));
}

/// The editor with the language servers that are installed, for C and for
/// Verilog. The others are tried in `cw-code/tests/servers.rs`.
#[test]
fn servers_help_with_other_languages() {
    let has = |id: &str| cw_core::tools::place(id).is_some();
    if !has(cw_core::tools::CLANGD) || !has(cw_core::tools::VERIBLE) {
        return eprintln!("skipped: no clangd or no Verible");
    }
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("rtl")).unwrap();
    std::fs::write(dir.join("main.ecl"), CODE).unwrap();
    let c = "static int lamp_count;\nint main(void) {\n    lamp_count = 1;\n    return lamp_;\n}\n";
    std::fs::write(dir.join("a.c"), c).unwrap();
    std::fs::write(dir.join("rtl/top.v"), "module top(input wire clk);\n  lamp u1(.clk(clk));\nendmodule\n").unwrap();
    std::fs::write(dir.join("rtl/lamp.v"), "module lamp(input wire clk);\nendmodule\n").unwrap();
    let mut window = Window::on(dir.clone());
    window.desk.servers = true;
    let until = |window: &mut Window, what: &str, done: &dyn Fn(&mut Window) -> bool| {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        loop {
            window.frame(vec![]);
            if done(window) {
                return;
            }
            assert!(std::time::Instant::now() < end, "no {what}: {:?} {:?}", window.desk.workbench.message, window.desk.workbench.code_problems());
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let put = |window: &mut Window, file: &str, text: &str| {
        window.desk.workbench.open_path(dir.join(file));
        let at = window.desk.workbench.buffer.find(text).unwrap() + text.len();
        window.desk.workbench.pending_cursor = Some(at);
        window.frame(vec![]);
        window.frame(vec![]);
    };
    put(&mut window, "a.c", "return lamp");
    until(&mut window, "problem", &|window| window.desk.workbench.code_problems().iter().any(|problem| problem.line == 4 && problem.is_error));
    assert_eq!(window.desk.workbench.code_problems_here()[0].0, c.find("lamp_;").unwrap()..c.find("lamp_;").unwrap() + 5);

    // Words, as they are typed.
    put(&mut window, "a.c", "return lamp_");
    window.frame(vec![Event::Text("c".into())]);
    until(&mut window, "word", &|window| window.desk.helper.offered().contains(&"lamp_count"));
    window.press(Modifiers::NONE, EguiKey::Tab);
    until(&mut window, "sound code", &|window| window.desk.workbench.code_problems().is_empty());
    assert!(window.desk.workbench.buffer.contains("return lamp_count;"));

    let ctx = window.ctx.clone();
    window.desk.perform(Command::GoToDefinition, &ctx);
    until(&mut window, "definition", &|window| window.desk.helper.cursor(&window.desk.workbench) == Some("static int ".len()));
    window.desk.perform(Command::FindUses, &ctx);
    until(&mut window, "uses", &|window| window.desk.helper.is_open());
    window.press(Modifiers::NONE, EguiKey::Escape);
    window.desk.perform(Command::Rename, &ctx);
    window.frame(vec![]);
    window.frame(vec![Event::Text("lights".into())]);
    window.press(Modifiers::NONE, EguiKey::Enter);
    until(&mut window, "new name", &|window| window.desk.workbench.buffer.matches("lights").count() == 3);
    assert!(!window.desk.helper.is_open());
    window.desk.perform(Command::Format, &ctx);
    until(&mut window, "order", &|window| window.desk.workbench.buffer.contains("\n  return lights;"));

    // Verilog, over two files, and words of the text where the server has none.
    put(&mut window, "rtl/top.v", "  lam");
    until(&mut window, "module", &|window| {
        window.desk.perform(Command::GoToDefinition, &window.ctx.clone());
        window.desk.workbench.open_file.as_ref().is_some_and(|open| open.ends_with("lamp.v"))
    });
    put(&mut window, "rtl/top.v", "u1(.clk(clk));");
    window.frame(vec![Event::Text(" ".into())]);
    window.frame(vec![Event::Text("e".into())]);
    window.frame(vec![]);
    assert!(window.desk.helper.offered().contains(&"endmodule"), "{:?}", window.desk.helper.offered());
}

/// What the compiler says is in the list of problems, and a click goes to the
/// line. The compiler here is a command of the settings.
#[test]
fn errors_of_a_build_lead_to_their_line() {
    if cw_core::tools::find("sh").is_none() {
        return;
    }
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("fw")).unwrap();
    std::fs::write(dir.join("fw/main.c"), "int a;\nint µb = one;\n").unwrap();
    std::fs::write(dir.join("main.ecl"), format!("{CODE}\npart mcu {{\n    left 1 GPIO0\n}}\nU9 = mcu\nfirmware U9 \"fw/app.elf\"\n")).unwrap();
    std::fs::write(dir.join("fw/cc.sh"), "echo \"main.c:2:11: error: 'one' undeclared\" >&2; exit 1\n").unwrap();
    let mut window = Window::on(dir.clone());
    let ctx = window.ctx.clone();
    assert!(window.desk.workbench.recipes.is_empty());
    window.desk.settings.trust(&dir);
    window.desk.settings.builds.push(cw_build::settings::Build {
        project: cw_build::settings::whole(&dir),
        command: Some("sh cc.sh".into()),
        ..Default::default()
    });
    window.frame(vec![]);
    assert_eq!(window.desk.workbench.recipes.len(), 1);
    window.desk.perform(Command::BuildFirmware, &ctx);
    let end = std::time::Instant::now() + Duration::from_secs(30);
    while window.desk.workbench.live.is_building() && std::time::Instant::now() < end {
        window.frame(vec![]);
        std::thread::sleep(Duration::from_millis(5));
    }
    // Where the firmware is written; what the build said is there as well.
    assert_eq!(window.desk.layout.workspace().name, "Firmware");
    let list = window.area(View::Problems).1;
    let mut output = window.frame(vec![]);
    output.shapes.retain(|shape| list.contains_rect(shape.clip_rect));
    window.tap(find(&output, "'one' undeclared").expect("it is in the list"));
    let workbench = &window.desk.workbench;
    assert!(workbench.open_file.as_ref().unwrap().ends_with("fw/main.c"));
    let at = workbench.buffer.find("one").unwrap();
    assert_eq!(window.desk.helper.cursor(workbench), Some(at));
    assert_eq!(workbench.code_problems_here(), [(at..at + 3, true, "'one' undeclared")]);
}

/// A build reads the disk, so what is unsaved is asked about, until the user
/// says that it is always to be saved.
#[test]
fn a_build_asks_about_unsaved_sources() {
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("fw/build")).unwrap();
    std::fs::write(dir.join("fw/CMakeLists.txt"), "cmake_minimum_required(VERSION 3.13)\n").unwrap();
    std::fs::write(dir.join("fw/main.c"), "old").unwrap();
    std::fs::write(dir.join("fw/build/app.elf"), "").unwrap();
    std::fs::write(dir.join("main.ecl"), format!("{CODE}\npart mcu {{\n    left 1 GPIO0\n}}\nU9 = mcu\nfirmware U9 \"fw/build/app.elf\"\n")).unwrap();
    let mut window = Window::on(dir.clone());
    let ctx = window.ctx.clone();
    window.desk.workbench.open_path(dir.join("main.ecl"));
    assert_eq!(window.desk.workbench.recipes.len(), 1, "{:?}", window.desk.workbench.diagnostics);
    window.desk.workbench.open_path(dir.join("fw/main.c"));
    let edit = |window: &mut Window, text: &str| {
        window.desk.workbench.buffer = text.into();
        window.frame(vec![]);
    };
    let on_disk = || std::fs::read_to_string(dir.join("fw/main.c")).unwrap();

    edit(&mut window, "new");
    // First of all whether what is in the project may run.
    window.desk.perform(Command::BuildFirmware, &ctx);
    window.click("Cancel");
    assert!(window.desk.waiting.is_none() && window.desk.settings.trusted.is_empty());
    window.desk.perform(Command::BuildFirmware, &ctx);
    window.click("Trust it and build");
    assert!(window.desk.settings.trusts(&dir));
    assert!(!window.desk.workbench.live.is_building());
    window.frame(vec![]);
    assert!(find(&window.frame(vec![]), "It reads these files from the disk, where your changes are not yet:").is_some());
    window.click("Cancel");
    assert!(window.desk.waiting.is_none() && on_disk() == "old" && !window.desk.workbench.live.is_building());

    window.desk.perform(Command::BuildFirmware, &ctx);
    window.click("Always save before building");
    window.click("Save and build");
    assert_eq!(on_disk(), "new");
    assert!(window.desk.waiting.is_none() && window.desk.settings.save_before_build);

    // From now on without a question. The tests do not read this file.
    edit(&mut window, "newer");
    window.desk.perform(Command::Simulate, &ctx);
    assert_eq!(on_disk(), "new");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while window.desk.workbench.live.is_building() {
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(20));
        window.frame(vec![]);
    }
    window.desk.perform(Command::BuildAndRun, &ctx);
    assert_eq!(on_disk(), "newer");
    assert!(window.desk.waiting.is_none());
}

/// All that is missing is installed after one click, whose commands are shown.
#[cfg(unix)]
#[test]
fn a_guide_installs_what_is_missing() {
    let steps = |last: &str| {
        let words = |words: [&str; 3]| words.map(String::from).to_vec();
        cw_core::tools::Plan { steps: vec![words(["sh", "-c", "echo fetched"]), words(["sh", "-c", last])], by_hand: vec![] }
    };
    let wait = |window: &mut Window, text: &str| {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            let shown = window.frame(vec![]);
            if find(&shown, text).is_some() {
                return shown;
            }
            assert!(std::time::Instant::now() < end, "{text}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let mut window = Window::open();
    window.desk.setup = Some(super::setup::Setup::planned("firmware", "cmake", steps("exit 4")));
    wait(&mut window, "sh -c \"echo fetched\"");
    window.click("Install");
    let shown = wait(&mut window, "sh failed with the number 4: see what it says");
    assert!(find(&shown, "fetched").is_some());
    // Then it goes on tool by tool, as the system has it.
    window.click("Go on");
    wait(&mut window, "Back");
    assert!(find(&window.frame(vec![]), "These commands install what is missing:").is_none());

    window.desk.setup = Some(super::setup::Setup::planned("firmware", "cmake", steps("true")));
    wait(&mut window, "These commands install what is missing:");
    window.click("Tool by tool");
    wait(&mut window, "This page notices by itself when it is there.");
}

/// The button is there for a design, and tells how the check went.
#[test]
fn the_timing_is_checked_from_the_live_view() {
    let dir = std::env::temp_dir().join(format!("cw-timing-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let design = "part gate {\n    left 1 CLK\n}\nU9 = gate\nCK -- U9.CLK\nfpga U9 {\n    source \"top.v\"\n    clock clk = CK 1MHz\n}\n";
    std::fs::write(dir.join("main.ecl"), format!("{CODE}\n{design}")).unwrap();
    std::fs::write(dir.join("top.v"), "module top(input clk); endmodule\n").unwrap();
    let mut window = Window::on(dir.clone());
    window.desk.workbench.open_path(dir.join("main.ecl"));
    window.desk.perform(Command::Show(View::Live), &window.ctx.clone());
    window.frame(vec![]);
    window.click("Timing");
    let end = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while window.desk.workbench.live.timing.runs() {
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(20));
        window.frame(vec![]);
    }
    let shown = window.frame(vec![]);
    let wanted = format!("no timing check for this FPGA: `U9` is one that is not known here, and only {} have one", cw_doc::fpga::SUPPORTED);
    assert!(find(&shown, &wanted).is_some());
    std::fs::remove_dir_all(dir).unwrap();

    let mut window = Window::open();
    window.desk.perform(Command::CheckTiming, &window.ctx.clone());
    assert!(window.desk.workbench.message.as_deref().unwrap_or_default().starts_with("No timing to check"));
}

/// Each tool is listed with its guide, which goes through what is missing.
#[test]
fn a_guide_leads_to_the_tools() {
    let mut window = Window::open();
    window.desk.perform(Command::Settings, &window.ctx.clone());
    window.click("Tools");
    let shown = window.frame(vec![]);
    for text in ["ngspice", "KiCad 10", "CMake", "Guide…"] {
        assert!(find(&shown, text).is_some(), "{text}");
    }
    window.click("Close");

    window.desk.perform(Command::SetUp, &window.ctx.clone());
    window.click("Firmware");
    // Until the search is done, with the programs that are here.
    let end = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while find(&window.frame(vec![]), "Looking for what is there already…").is_some() {
        assert!(std::time::Instant::now() < end);
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    // Where something is missing, all of it is offered at once.
    if find(&window.frame(vec![]), "Tool by tool").is_some() {
        window.click("Tool by tool");
        window.frame(vec![]);
    }
    window.click("3  Pico SDK");
    assert!(find(&window.frame(vec![]), "The library that firmware for the RP2040 and the RP2350 is built with").is_some());
    let next = ["Next", "Skip"].into_iter().find(|word| find(&window.frame(vec![]), word).is_some()).unwrap();
    window.click(next);
    let shown = window.frame(vec![]);
    assert!(find(&shown, "All is there").is_some() || find(&shown, "Come back at any time, from Settings, Tools. All else works without.").is_some());
    window.click("Close");
    assert!(window.desk.setup.is_none());
}

/// From the menu into the code, and from there to the board.
#[test]
fn a_case_is_chosen_for_the_board() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    window.click("Size");
    window.click("DIN rail");
    let title = cw_pcb::FORMATS.iter().find(|format| format.name == "din_4").unwrap().title;
    window.click(title);
    let workbench = &window.desk.workbench;
    assert!(workbench.buffer.contains("    format din_4\n"), "{}", workbench.buffer);
    assert!(workbench.dirty());
    let (min, max) = cw_pcb::body(workbench.pcb.board.as_ref().unwrap()).unwrap();
    assert_eq!([max[0] - min[0], max[1] - min[1]], [68.0, 86.5]);
}

#[test]
fn a_stackup_is_chosen_for_the_board() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    window.click("Stackup");
    window.click("4 layers");
    window.click(cw_pcb::stackup::known("jlc04161h_7628").unwrap().title);
    let workbench = &window.desk.workbench;
    assert!(workbench.buffer.contains("    stackup jlc04161h_7628\n"), "{}", workbench.buffer);
    assert_eq!(workbench.pcb.board.as_ref().unwrap().copper().len(), 4);
}

#[test]
fn a_stackup_of_the_projects_own_is_chosen() {
    let mut window = Window::open();
    let folder = window.dir.join("stackups");
    std::fs::create_dir_all(&folder).unwrap();
    let known = cw_pcb::stackup::known("jlc04161h_7628").unwrap().stackup();
    cw_doc::stackups::save(&known, "House 4", &folder).unwrap();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    window.click("Stackup");
    window.click("Of this project");
    window.click("House 4 (4 layers)");
    let workbench = &window.desk.workbench;
    assert!(workbench.buffer.contains("    stackup house_4\n"), "{}", workbench.buffer);
    assert_eq!(workbench.pcb.board.as_ref().unwrap().stackup.as_ref().unwrap().name, "house_4");
}

#[test]
fn clicking_a_part_on_the_board_picks_it_everywhere() {
    let mut window = Window::open();
    let rect = window.area(View::Pcb).1;
    // R1 is on the left of the two; it may be anywhere up or down.
    'found: for row in 1..12 {
        for column in 1..24 {
            let x = rect.left() + rect.width() / 2.0 * column as f32 / 24.0;
            let at = pos2(x, rect.top() + HEADER + (rect.height() - HEADER) * row as f32 / 12.0);
            window.drag(at, at);
            window.time += 1.0;
            if window.desk.workbench.selected.is_some() {
                break 'found;
            }
        }
    }
    assert_eq!(window.desk.workbench.selected.as_deref(), Some("R1"));
}

/// Where the middle of the sheet and of the board is in their views, how
/// large they are drawn, and where the camera looks.
fn looks(window: &Window) -> [[f64; 3]; 3] {
    let of = |view, which: usize| window.desk.states[&window.area(view).0].looks()[which];
    [of(View::Schematic, 0), of(View::Pcb, 1), of(View::View3d, 2)]
}

/// A window with the three drawings beside the code.
fn drawings() -> Window {
    let mut window = Window::open();
    let mut layout = Layout::single(View::Editor);
    let editor = layout.areas()[0].0;
    for view in [View::Schematic, View::Pcb, View::View3d] {
        let area = layout.split(editor, Axis::Columns, 0.5).unwrap();
        layout.set_view(area, view);
    }
    window.desk.layout = layout;
    window.rest();
    window
}

#[test]
fn the_drawings_follow_the_cursor_in_the_code() {
    let mut window = drawings();
    // The 3D view gets its model whenever KiCad is done with it.
    let looks = |window: &Window| looks(window)[..2].to_vec();
    let before = looks(&window);
    let at = |name: &str| CODE.find(name).unwrap() + 1;
    window.desk.workbench.cursor_at(at("R2 ="), true);
    window.rest();
    let after = looks(&window);
    // R2 is at 30, 10 on the board.
    assert!((after[1][0] - 30.0).abs() < 0.01 && (after[1][1] - 10.0).abs() < 0.01, "{after:?}");
    // Both are large enough as they are in a window with two parts.
    assert_eq!([after[0][2], after[1][2]], [before[0][2], before[1][2]]);
    assert_ne!(after[0][..2], before[0][..2]);
    // The other name for the same part, a net and back to the part again.
    window.desk.workbench.cursor_at(at("R2 at"), true);
    window.rest();
    assert_eq!(looks(&window), after);
    window.desk.workbench.cursor_at(at("GND ="), true);
    window.rest();
    assert_eq!(looks(&window), after);

    // To a place by a command, where the editor then has the cursor.
    let aim = window.desk.workbench.aim().0;
    window.desk.workbench.cursor_at(at("R2 at"), false);
    assert_eq!(window.desk.workbench.aim().0, aim);
    window.desk.workbench.cursor_at(at("R2 at"), true);
    assert_eq!(window.desk.workbench.aim().0, aim + 1);
    window.rest();

    window.desk.settings.follow = false;
    window.desk.workbench.cursor_at(at("R1 ="), true);
    window.rest();
    assert_eq!(looks(&window), after);
    // Turning it on moves nothing by itself.
    window.desk.settings.follow = true;
    window.rest();
    assert_eq!(looks(&window), after);
}

#[test]
fn a_project_opens_with_everything_in_view() {
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    // The cursor is on R1, where nobody put it.
    std::fs::write(dir.join("main.ecl"), "R1, R2 = 1k\nR1.2 -- R2.1\n").unwrap();
    let mut window = Window::on(dir);
    window.rest();
    assert_eq!(window.desk.workbench.aim().0, 0);
}

#[test]
fn a_view_waits_for_the_second_click_before_it_moves() {
    let mut window = drawings();
    let at = place_of(&mut window, View::Pcb, "R1");
    window.desk.workbench.select(None);
    window.rest();
    window.desk.settings.follow = true;
    window.rest();
    let before = looks(&window);
    let button = |pressed| Event::PointerButton {
        pos: at,
        pressed,
        button: PointerButton::Primary,
        modifiers: Modifiers::NONE,
    };
    window.frame(vec![Event::PointerMoved(at)]);
    window.frame(vec![button(true)]);
    window.frame(vec![button(false)]);
    for _ in 0..5 {
        window.frame(vec![]);
    }
    let soon = looks(&window);
    assert_eq!(window.desk.workbench.selected.as_deref(), Some("R1"));
    assert_eq!(soon[1], before[1]);
    assert_ne!(soon[0], before[0]);
    window.rest();
    let after = looks(&window);
    assert!((after[1][0] - 10.0).abs() < 0.01 && (after[1][1] - 10.0).abs() < 0.01, "{after:?}");
}

/// The first place, going over an area, where a click picks `part`.
fn place_of(window: &mut Window, view: View, part: &str) -> Pos2 {
    // The view is to keep still under the pointer.
    window.desk.settings.follow = false;
    let rect = window.area(view).1;
    let body = rect.with_min_y(rect.top() + HEADER);
    // From the middle row out, for the parts are about there.
    let rows = (0..24).map(|row| if row % 2 == 0 { 12 + row / 2 } else { 11 - row / 2 });
    for (row, column) in rows.flat_map(|row| (0..24).map(move |column| (row, column))) {
        let at = body.lerp_inside(vec2(column as f32 / 24.0, row as f32 / 24.0));
        // All in one frame: there are many places.
        let button = |pressed| Event::PointerButton {
            pos: at,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        window.frame(vec![Event::PointerMoved(at)]);
        window.frame(vec![button(true), button(false)]);
        window.time += 1.0;
        if window.desk.workbench.selected.as_deref() == Some(part) {
            return at;
        }
    }
    panic!("no {part} in {view:?}")
}

#[test]
fn a_click_on_a_name_ties_its_net_together() {
    let mut window = Window::open();
    // Two supplies' signs, far enough apart for each to be on its own.
    let code = "VCC = 5V\nR1, R2 = 1k\nVCC -- (R1.1, R2.1)\nGND -- (R1.2, R2.2)\n";
    window.desk.workbench.set_buffer(code.into());
    window.frame(vec![]);
    let sheet = window.desk.workbench.schematic.clone().unwrap();
    let sign = sheet.items.iter().find_map(|item| match item {
        cw_core::schematic::Item::Label(label) if label.text == "GND" => Some(label.uuid),
        _ => None,
    });
    let workbench = &mut window.desk.workbench;
    let net = workbench.net_of(&sign.unwrap()).unwrap();
    assert_eq!(net, "GND");
    // Anywhere on the sheet that is of a net.
    let rect = window.area(View::Schematic).1;
    let body = rect.with_min_y(rect.top() + HEADER);
    let places = (0..60 * 60).map(|n| vec2((n % 60) as f32 / 60.0, (n / 60) as f32 / 60.0));
    for place in places {
        let at = body.lerp_inside(place);
        window.drag(at, at);
        window.time += 1.0;
        if window.desk.workbench.selected_net.is_some() {
            break;
        }
    }
    let workbench = &mut window.desk.workbench;
    let net = workbench.selected_net.clone().expect("a net is clicked");
    assert!(workbench.selected.is_none() && workbench.lit().nets.contains(&net));
    // A part picked next lets go of it.
    workbench.select(Some("R1".into()));
    assert!(workbench.selected_net.is_none() && workbench.lit().nets.is_empty());
    // So does moving on in the code.
    workbench.select_net(net);
    workbench.cursor_at(3, true);
    assert!(workbench.selected_net.is_none());
}

#[test]
fn the_pointer_is_a_hand_over_what_can_be_clicked() {
    use egui::CursorIcon::{Default as Arrow, PointingHand, Text};
    for view in [View::Schematic, View::Pcb] {
        let mut window = Window::open();
        let at = place_of(&mut window, view, "R2");
        let mut over = |at: Pos2| {
            window.frame(vec![Event::PointerMoved(at)]);
            window.frame(vec![]).platform_output.cursor_icon
        };
        assert_eq!(over(at), PointingHand, "{view:?}");
    }
    let mut window = Window::open();
    let (schematic, editor) = (window.area(View::Schematic).1, window.area(View::Editor).1);
    let mut over = |at: Pos2| {
        window.frame(vec![Event::PointerMoved(at)]);
        window.frame(vec![]).platform_output.cursor_icon
    };
    // A corner of the sheet has nothing, the menu of the view is a button.
    assert_eq!(over(schematic.right_bottom() - vec2(30.0, 30.0)), Arrow);
    assert_eq!(over(schematic.left_top() + vec2(30.0, HEADER / 2.0)), PointingHand);
    assert_eq!(over(editor.center()), Text);
}

#[test]
fn a_double_click_on_a_part_goes_to_its_code_to_write() {
    for view in [View::Schematic, View::Pcb] {
        let mut window = Window::open();
        let at = place_of(&mut window, view, "R2");
        // One click shows it, without taking the keyboard.
        typed(&mut window, "x");
        assert_eq!(window.desk.workbench.buffer, CODE, "{view:?}");
        window.time += 1.0;
        window.drag(at, at);
        window.drag(at, at);
        for _ in 0..4 {
            window.frame(vec![]);
        }
        assert_eq!(window.desk.active, Some(window.area(View::Editor).0));
        typed(&mut window, "x");
        assert!(window.desk.workbench.buffer.contains("\nxR2 = res"), "{view:?}");
    }
}

#[test]
fn a_double_click_brings_the_editor_when_it_is_not_there() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Pcb);
    window.frame(vec![]);
    let at = place_of(&mut window, View::Pcb, "R1");
    window.drag(at, at);
    window.drag(at, at);
    for _ in 0..4 {
        window.frame(vec![]);
    }
    typed(&mut window, "x");
    assert!(window.desk.workbench.buffer.contains("\nxR1 = res"));
}

/// The outcomes of tests as a run leaves them.
fn outcomes(names: &[&str]) -> Vec<cw_doc::Outcome> {
    let result = cw_doc::TestResult::Pass(1.0);
    names.iter().map(|name| cw_doc::Outcome { name: name.to_string(), result: result.clone(), unit: "", note: None }).collect()
}

#[test]
fn a_click_on_a_test_goes_to_its_check_in_the_code() {
    let window = Window::open();
    let main = "import \"bench.ecl\"\nR1 = 1k\n";
    let bench = "test \"first\" {\n    value R1 = 1k\n}\ntest \"two\" {\n    value R1 = 1k\n    value R1 < 2k\n}\n";
    std::fs::write(window.dir.join("bench.ecl"), bench).unwrap();
    std::fs::write(window.dir.join("main.ecl"), main).unwrap();
    let mut window = Window::on(window.dir.clone());
    window.desk.layout = Layout::single(View::Tests);
    let sim = &mut window.desk.workbench.sim;
    (sim.ran, sim.outcomes) = (true, outcomes(&["first", "two: value R1", "two: value R1", "gone"]));
    window.desk.workbench.simulated = window.desk.workbench.sources.clone();
    window.settle();

    // One that is no longer there leaves everything as it is.
    let place = window.find("gone");
    window.tap(place);
    window.settle();
    assert!(window.desk.workbench.open_file.as_ref().unwrap().ends_with("main.ecl"));
    assert!(window.desk.workbench.message.as_ref().unwrap().contains("gone"));

    // In another file, and with no editor in sight.
    let place = window.find("first");
    window.tap(place);
    window.settle();
    assert!(window.desk.workbench.open_file.as_ref().unwrap().ends_with("bench.ecl"));
    assert!(!window.desk.workbench.sim.outdated, "the code is the same");
    typed(&mut window, "#");
    assert!(window.desk.workbench.sim.outdated);
    assert!(window.desk.workbench.buffer.contains("test \"first\" {\n    #value R1 = 1k\n}"));
}

#[test]
fn the_curves_of_a_test_open_in_a_dialog() {
    use cw_build::bench::{CheckPlot, Curves};
    use cw_sim::series::{Series, Unit};
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Tests);
    let curve = |name: &str| Series { name: name.into(), x: vec![0.0, 1.0, 2.0], y: vec![0.0, 5.0, 1.0], unit: Unit::Volts };
    let curves = Curves { named: vec![curve("in"), curve("clean")], others: vec![curve("hidden")] };
    let plot = CheckPlot { curves: std::sync::Arc::new(curves), about: "clean".into(), window: (0.5, 1.0), limit: Some(9.0) };
    let sim = &mut window.desk.workbench.sim;
    (sim.ran, sim.outcomes, sim.test_plots) = (true, outcomes(&["at rest", "over time"]), vec![None, Some(plot)]);
    let output = window.frame(vec![]);
    let button = find(&output, "Plot").expect("a button for the one with curves");
    assert!((button.y - find(&output, "over time").unwrap().y).abs() < 6.0);
    window.tap(button);
    window.frame(vec![]);
    let output = window.frame(vec![]);
    let place = |name: &str| find(&output, name);
    assert!(place("clean").unwrap().y < place("in").unwrap().y, "what the check is about comes first");
    assert!(place("hidden").is_none());
    let close = window.find("Around the check");
    window.tap(close);
    assert!(window.desk.workbench.sim.shown.as_ref().unwrap().close);
    window.key(EguiKey::Escape);
    window.frame(vec![]);
    assert!(window.desk.workbench.sim.shown.is_none());
}

#[test]
fn a_changed_layout_is_kept_with_the_project() {
    let mut window = Window::open();
    let file = window.dir.join(".elec/layout.toml");
    assert!(!file.exists(), "nothing is written before anything has changed");
    window.press(Modifiers::COMMAND, EguiKey::Backslash);
    let count = window.desk.layout.areas().len();
    assert!(file.exists());
    let again = Window::on(window.dir.clone());
    assert_eq!(again.desk.layout.areas().len(), count);
}

#[test]
fn maximizing_does_not_touch_the_kept_layout() {
    let mut window = Window::open();
    window.press(Modifiers::COMMAND, EguiKey::Space);
    assert_eq!(window.desk.placed.areas.len(), 1);
    assert!(!window.dir.join(".elec/layout.toml").exists());
}

#[test]
fn the_users_default_can_be_set_and_gone_back_to() {
    let mut window = Window::open();
    let ctx = window.ctx.clone();
    window.desk.layout = Layout::single(View::Pcb);
    window.desk.perform(Command::KeepLayout, &ctx);
    window.desk.perform(Command::SplitRight, &ctx);
    window.frame(vec![]);
    assert_eq!(window.desk.layout.areas().len(), 2);
    window.desk.perform(Command::RestoreLayout, &ctx);
    assert_eq!(window.desk.layout.areas().iter().map(|a| a.1).collect::<Vec<_>>(), [View::Pcb]);
    window.desk.perform(Command::FactoryLayout, &ctx);
    assert_eq!(window.desk.layout.areas().len(), Layout::factory(false).areas().len());
}

#[test]
fn the_palette_finds_a_command_by_its_letters() {
    let mut window = Window::open();
    window.press(Modifiers::COMMAND, EguiKey::K);
    window.frame(vec![Event::Text("tests".into())]);
    window.frame(vec![]);
    let palette = window.desk.palette.as_ref().expect("open");
    assert_eq!(palette.query, "tests");
    window.press(Modifiers::NONE, EguiKey::Escape);
    assert!(window.desk.palette.is_none());

    window.press(Modifiers::COMMAND, EguiKey::K);
    window.frame(vec![Event::Text("show thermal".into())]);
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert!(window.desk.palette.is_none());
    assert!(window.desk.shows(View::Thermal));
}

#[test]
fn files_are_opened_and_switched_by_the_keyboard() {
    let mut window = Window::open();
    std::fs::create_dir(window.dir.join("lib")).unwrap();
    std::fs::write(window.dir.join("lib/usb.ecl"), "# usb\n").unwrap();
    std::fs::write(window.dir.join("notes.ecl"), "# notes\n").unwrap();
    let open = |window: &Window| file_name(window.desk.workbench.open_file.as_ref().unwrap());
    window.desk.workbench.pending_cursor = Some(5);
    typed(&mut window, "");
    for _ in 0..4 {
        window.frame(vec![]);
    }

    window.press(Modifiers::COMMAND, EguiKey::E);
    window.frame(vec![Event::Text("usb".into())]);
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert!(window.desk.palette.is_none());
    assert_eq!(open(&window), "usb.ecl");
    // It has the keyboard, with the cursor at its beginning.
    for _ in 0..4 {
        window.frame(vec![]);
    }
    typed(&mut window, "x");
    assert_eq!(window.desk.workbench.buffer, "x# usb\n");

    // Only what was open is in the other list; Enter goes to the last one.
    window.press(Modifiers::COMMAND | Modifiers::SHIFT, EguiKey::E);
    let listed = window.desk.found(window.desk.palette.as_ref().expect("open"));
    assert_eq!(listed.len(), 2, "{listed:?}");
    window.press(Modifiers::NONE, EguiKey::Enter);
    for _ in 0..4 {
        window.frame(vec![]);
    }
    assert_eq!(open(&window), "main.ecl");
    // Where the cursor was.
    typed(&mut window, "y");
    assert_eq!(window.desk.workbench.buffer, CODE.replacen("VCC =", "VCC =y", 1));

    // Escape leaves everything, and the keyboard is the editor's again.
    window.press(Modifiers::COMMAND, EguiKey::E);
    window.press(Modifiers::NONE, EguiKey::Escape);
    for _ in 0..4 {
        window.frame(vec![]);
    }
    typed(&mut window, "z");
    assert_eq!(window.desk.workbench.buffer, CODE.replacen("VCC =", "VCC =yz", 1));

    // What was not saved is still there.
    window.press(Modifiers::COMMAND | Modifiers::SHIFT, EguiKey::E);
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert_eq!((open(&window), &*window.desk.workbench.buffer), ("usb.ecl".into(), "x# usb\n"));
}

#[test]
fn a_file_is_found_by_its_name_before_its_folder() {
    let mut window = Window::open();
    std::fs::create_dir(window.dir.join("firmware")).unwrap();
    std::fs::write(window.dir.join("firmware/main.c"), "int main() {}\n").unwrap();
    window.press(Modifiers::COMMAND, EguiKey::E);
    window.frame(vec![Event::Text("main.c".into())]);
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert_eq!(file_name(window.desk.workbench.open_file.as_ref().unwrap()), "main.c");
}

#[test]
fn helix_picks_a_file_after_a_space() {
    let mut window = with_modes(crate::settings::Editing::Helix);
    std::fs::write(window.dir.join("notes.ecl"), "# notes\n").unwrap();
    typed(&mut window, " f");
    assert_eq!(window.desk.palette.as_ref().map(|palette| palette.find), Some(Find::File));
    typed(&mut window, "notes");
    window.press(Modifiers::NONE, EguiKey::Enter);
    for _ in 0..4 {
        window.frame(vec![]);
    }
    assert_eq!(window.desk.workbench.buffer, "# notes\n");
    typed(&mut window, " b");
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert_eq!(window.desk.workbench.buffer, CODE);
}

#[test]
fn save_goes_by_its_key_and_save_all_by_the_longer_one() {
    let mut window = Window::open();
    window.desk.workbench.set_buffer("R9 = res \"1k\" ref=R9\n".into());
    std::fs::write(window.dir.join("b.ecl"), "").unwrap();
    window.desk.workbench.open_path(window.dir.join("b.ecl"));
    window.press(Modifiers::COMMAND, EguiKey::S);
    assert_eq!(window.desk.workbench.unsaved().len(), 1, "only the open file");
    window.press(Modifiers::COMMAND | Modifiers::SHIFT, EguiKey::S);
    assert!(window.desk.workbench.unsaved().is_empty());
}

#[test]
fn closing_with_unsaved_changes_asks_first() {
    let mut window = Window::open();
    let close = |window: &mut Window| {
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))),
            time: Some(100.0),
            ..Default::default()
        };
        let viewport = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        viewport.events.push(egui::ViewportEvent::Close);
        let output = window.ctx.run(input, |ctx| window.desk.ui(ctx));
        output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .contains(&ViewportCommand::CancelClose)
    };
    assert!(!close(&mut window), "nothing to lose");
    window.desk.workbench.buffer.push_str("# more\n");
    assert!(close(&mut window));
    assert!(window.desk.asking());
}

#[test]
fn a_bad_layout_file_is_mentioned_and_the_window_opens() {
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join(".elec")).unwrap();
    std::fs::write(dir.join("main.ecl"), CODE).unwrap();
    std::fs::write(dir.join(".elec/layout.toml"), "nonsense").unwrap();
    let window = Window::on(dir);
    assert!(window.desk.workbench.message.as_ref().unwrap().contains("layout.toml"));
}

#[test]
fn a_kicad_project_without_code_opens_on_its_sheet() {
    let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let name = dir.join("demo.kicad_pro");
    let project = cw_kicad::project::init(&name.to_string_lossy()).expect("a project");
    let shell = Shell::new(project);
    let files = Files { project: dir.join(".elec/layout.toml"), user: dir.join("layout.toml") };
    let desk = Desk::new(Workbench::open(dir.clone()), Some(shell), files);
    let shows_sheet = desk.shows(View::Sheet);
    let active = desk.active().and_then(|id| desk.layout.view(id));
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(shows_sheet);
    assert_eq!(active, Some(View::Sheet), "its keys work at once");
}

/// The view on screen that shows a model's answer to a question typed.
#[test]
fn a_question_typed_is_answered_with_a_change_to_take() {
    use crate::assistant::server::{Server, ollama};
    let mut window = Window::open();
    let better = CODE.replace("10k", "22k");
    let answer = format!("Done.\n```ecl main.ecl\n{better}```\n");
    let server = Server::new(vec![ollama(&[&answer])]);
    window.press(Modifiers::COMMAND, EguiKey::I);
    assert!(window.desk.shows(View::Assistant) && window.desk.assistant.setup, "no model yet");
    window.desk.assistant.provider.url = server.url.clone();
    window.desk.assistant.provider.model = "small".into();
    window.desk.assistant.setup = false;
    window.press(Modifiers::COMMAND, EguiKey::I);
    window.frame(vec![Event::Text("Halve the current".into())]);
    window.press(Modifiers::SHIFT, EguiKey::Enter);
    assert_eq!(window.desk.assistant.input, "Halve the current\n");
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert!(server.asked().len() <= 1 && window.desk.assistant.input.is_empty());
    let start = std::time::Instant::now();
    while window.desk.assistant.busy() {
        assert!(start.elapsed().as_secs() < 20);
        window.frame(vec![]);
        std::thread::sleep(Duration::from_millis(2));
    }
    window.frame(vec![]);
    let output = window.frame(vec![]);
    let find = |wanted: &str| {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.text() == wanted => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            _ => None,
        })
    };
    let accept = find("Accept").expect("a button to take it");
    assert_eq!(window.desk.workbench.buffer, CODE);
    window.drag(accept, accept);
    assert_eq!(window.desk.workbench.buffer, better);
}

// ----- help with the code -------------------------------------------------

const FILTER: &str = "circuit lowpass {
    input in
    output out
    R1 = 1k
    in -- R1 -- out
}
";
const USER: &str = "import \"f.ecl\" as f
VCC = 5V
F1 = f.lowpass { in = VCC }
F1.out -- R9 -- GND
R9 = 1k
";

impl Window {
    /// A project with `code` as its `main.ecl`, and the cursor in the
    /// editor at the `|` in it.
    fn at(code: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = code.find('|').expect("a cursor");
        std::fs::write(dir.join("main.ecl"), code.replacen('|', "", 1)).unwrap();
        std::fs::write(dir.join("f.ecl"), FILTER).unwrap();
        let mut window = Self::on(dir);
        window.desk.workbench.pending_cursor = Some(at);
        window.frame(vec![]);
        window.frame(vec![]);
        window
    }

    fn type_in(&mut self, text: &str) {
        for letter in text.chars() {
            self.frame(vec![Event::Text(letter.to_string())]);
        }
        self.frame(vec![]);
    }

    fn key(&mut self, key: EguiKey) {
        self.press(Modifiers::NONE, key);
    }

    fn code(&self) -> &str {
        &self.desk.workbench.buffer
    }

    /// The text from the cursor on.
    fn after_cursor(&self) -> &str {
        &self.code()[self.desk.helper.cursor(&self.desk.workbench).expect("a cursor")..]
    }
}

#[test]
fn what_is_typed_is_completed_with_tab() {
    let mut window = Window::at(&USER.replace("F1.out -- R9", "F1|.out -- R9 -- x\nR9"));
    window.key(EguiKey::End);
    window.type_in(" -- F1.");
    assert_eq!(window.desk.helper.offered(), ["in", "out", "R1"]);
    window.type_in("o");
    assert_eq!(window.desk.helper.offered(), ["out"]);
    window.key(EguiKey::Tab);
    assert!(window.code().contains("-- x -- F1.out\n"), "{}", window.code());
    assert!(window.desk.helper.offered().is_empty());
    // It goes on behind the word.
    window.type_in(" ");
    assert!(window.code().contains("-- x -- F1.out \n"));
}

#[test]
fn a_new_line_is_a_new_line_unless_something_was_picked() {
    let mut window = Window::at("VCC = 5V\nR1 = 1k\n|\n");
    window.type_in("V");
    assert_eq!(window.desk.helper.offered()[0], "VCC");
    window.key(EguiKey::Enter);
    assert!(window.code().contains("R1 = 1k\nV\n"), "{}", window.code());
    window.type_in("V");
    window.key(EguiKey::ArrowDown);
    window.key(EguiKey::Enter);
    assert!(window.code().contains("V\nVCC\n"), "{}", window.code());
}

#[test]
fn escape_only_closes_the_list() {
    let mut window = Window::at("VCC = 5V\nR1 = 1k\n|\n");
    window.type_in("V");
    window.key(EguiKey::Escape);
    assert!(window.desk.helper.offered().is_empty());
    window.type_in("5");
    assert!(window.code().contains("V5\n"), "the editor still has the keyboard");
}

#[test]
fn nothing_is_offered_until_asked_where_all_fits() {
    let mut window = Window::at("VCC = 5V\nR1 = 1k\nVCC -- |\n");
    window.frame(vec![]);
    assert!(window.desk.helper.offered().is_empty());
    window.press(Modifiers::COMMAND, EguiKey::Period);
    assert!(window.desk.helper.offered().contains(&"R1"));
}

#[test]
fn the_definition_is_opened_in_its_file() {
    let mut window = Window::at(&USER.replace("lowpass", "low|pass"));
    window.key(EguiKey::F12);
    window.frame(vec![]);
    assert!(window.desk.workbench.open_file.as_ref().unwrap().ends_with("f.ecl"));
    assert!(window.after_cursor().starts_with("lowpass {"));
}

#[test]
fn a_rename_changes_all_files_and_saves_none() {
    let mut window = Window::at(&USER.replace("lowpass", "low|pass"));
    window.key(EguiKey::F2);
    window.press(Modifiers::COMMAND, EguiKey::A);
    window.type_in("a b");
    window.key(EguiKey::Enter);
    assert!(window.desk.helper.is_open(), "it says what is wrong and waits");
    window.press(Modifiers::COMMAND, EguiKey::A);
    window.type_in("rc");
    window.key(EguiKey::Enter);
    assert!(!window.desk.helper.is_open());
    assert!(window.code().contains("F1 = f.rc {"), "{}", window.code());
    assert!(window.desk.workbench.diagnostics.is_empty());
    let other = window.dir.join("f.ecl");
    assert_eq!(std::fs::read_to_string(&other).unwrap(), FILTER);
    assert!(window.desk.workbench.text_of(&other).unwrap().starts_with("circuit rc {"));
    assert_eq!(window.desk.workbench.unsaved().len(), 2);
    assert!(window.after_cursor().starts_with(" {") || window.after_cursor().starts_with("rc"));
}

#[test]
fn the_uses_of_a_name_are_listed() {
    let mut window = Window::at(&USER.replace("R9 = 1k", "R|9 = 1k"));
    window.press(Modifiers::SHIFT, EguiKey::F12);
    assert!(window.desk.helper.is_open());
    window.frame(vec![]);
    window.key(EguiKey::Enter);
    window.frame(vec![]);
    assert!(!window.desk.helper.is_open());
    assert!(window.after_cursor().starts_with("R9 -- GND"));
}

#[test]
fn code_is_laid_out_by_command() {
    let mut window = Window::at("VCC = 5V\ncircuit a {\ninput |in\n}\n");
    window.press(Modifiers::COMMAND | Modifiers::SHIFT, EguiKey::I);
    assert!(window.code().contains("{\n    input in\n}"));
    assert!(window.after_cursor().starts_with("in\n"), "the cursor stays where it was");
}

#[test]
fn typing_goes_on_in_the_editor_after_a_dialog() {
    let mut window = Window::at(&USER.replace("R9 = 1k", "R|9 = 1k"));
    window.press(Modifiers::SHIFT, EguiKey::F12);
    window.key(EguiKey::Enter);
    window.frame(vec![]);
    window.type_in("x");
    assert!(window.code().contains("-- xR9 -- GND"), "{}", window.code());
}

/// The middle of the last text drawn that has `wanted` in it.
fn find(output: &egui::FullOutput, wanted: &str) -> Option<Pos2> {
    fn look(shape: &egui::Shape, wanted: &str) -> Option<Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text().contains(wanted) => {
                Some(text.pos + text.galley.size() / 2.0)
            }
            egui::Shape::Vec(shapes) => shapes.iter().rev().find_map(|shape| look(shape, wanted)),
            _ => None,
        }
    }
    output.shapes.iter().rev().find_map(|shape| look(&shape.shape, wanted))
}

impl Window {
    /// A window whose user has these settings.
    fn with_settings(text: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("desk-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("user")).unwrap();
        std::fs::write(dir.join("main.ecl"), CODE).unwrap();
        std::fs::write(dir.join("user/settings.toml"), text).unwrap();
        Self::on(dir)
    }

    fn click(&mut self, text: &str) {
        self.frame(vec![]);
        let at = find(&self.frame(vec![]), text).unwrap_or_else(|| panic!("no `{text}`"));
        for pressed in [true, false] {
            let press = Event::PointerButton {
                pos: at,
                pressed,
                button: PointerButton::Primary,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![Event::PointerMoved(at), press]);
        }
        self.frame(vec![]);
        self.frame(vec![]);
    }

    fn kept_settings(&self) -> cw_build::Settings {
        cw_build::Settings::load_from(&self.dir.join("user/settings.toml")).unwrap()
    }
}

#[test]
fn a_key_of_the_settings_takes_the_place_of_the_usual_one() {
    let mut window = Window::with_settings("[keys]\npalette = \"F9\"\n");
    window.press(Modifiers::COMMAND, EguiKey::K);
    assert!(window.desk.palette.is_none());
    window.press(Modifiers::NONE, EguiKey::F9);
    assert!(window.desk.palette.is_some());
}

#[test]
fn a_key_is_changed_by_pressing_it_in_the_settings() {
    let mut window = Window::open();
    window.press(Modifiers::COMMAND, EguiKey::Comma);
    window.click("Keys");
    window.click("Ctrl+K");
    // Now it is caught, not carried out.
    window.press(Modifiers::NONE, EguiKey::F5);
    assert!(!window.desk.workbench.sim.running());
    assert!(find(&window.frame(vec![]), "Run simulation and tests has no key now").is_some());
    window.press(Modifiers::NONE, EguiKey::Escape);
    window.press(Modifiers::NONE, EguiKey::F5);
    assert!(window.desk.palette.is_some());
    let keys = window.kept_settings().keys;
    assert_eq!(keys["palette"], "F5");
    assert_eq!(keys["simulate"], "");
}

#[test]
fn a_damaged_settings_file_is_told_and_kept_aside() {
    let mut window = Window::with_settings("ngspice_path = \n");
    let message = window.desk.workbench.message.clone().expect("told");
    assert!(message.contains("settings.toml"), "{message}");
    let file = window.dir.join("user/settings.toml");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "ngspice_path = \n", "not touched");
    window.desk.settings.ambient_c = 40.0;
    window.frame(vec![]);
    assert_eq!(window.kept_settings().ambient_c, 40.0);
    let aside = std::fs::read_to_string(window.dir.join("user/settings.toml.bak")).unwrap();
    assert_eq!(aside, "ngspice_path = \n");
}

#[test]
fn the_scale_is_applied_and_a_zoom_by_key_is_kept() {
    let mut window = Window::with_settings("scale = 1.25\n");
    window.frame(vec![]);
    assert_eq!(window.ctx.zoom_factor(), 1.25);
    window.ctx.set_zoom_factor(1.5);
    for _ in 0..3 {
        window.frame(vec![]);
    }
    assert_eq!(window.kept_settings().scale, 1.5);
    assert_eq!(window.ctx.zoom_factor(), 1.5);
}

#[test]
fn settings_nobody_can_read_by_are_brought_into_range() {
    let mut window = Window::with_settings("scale = 90.0\ncode_size = 0.0\n");
    window.frame(vec![]);
    assert!(window.ctx.zoom_factor() <= 3.0);
    assert!(window.desk.settings.code_size >= 8.0);
}

#[test]
fn build_writes_what_the_command_line_does() {
    let mut window = Window::open();
    let routed = CODE.replace("(30, 10) on F.Cu\n", "(30, 10) on F.Cu\n    route all 0.3mm\n");
    window.desk.workbench.set_buffer(routed);
    window.frame(vec![]);
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while window.desk.workbench.routing() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        window.frame(vec![]);
    }
    let ctx = window.ctx.clone();
    window.desk.perform(Command::Build, &ctx);
    while window.desk.export.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        window.frame(vec![]);
    }
    let message = window.desk.workbench.message.clone().unwrap();
    assert!(message.starts_with("4 files in"), "{message}");
    let build = window.dir.join("build");
    let name = cw_build::find::name(&window.dir.join("main.ecl"));
    for extension in ["kicad_sch", "kicad_pcb", "net", "csv"] {
        assert!(build.join(format!("{name}.{extension}")).is_file(), "{extension}");
    }
    let board = std::fs::read_to_string(build.join(format!("{name}.kicad_pcb"))).unwrap();
    assert!(board.contains("(segment"), "with the tracks");

    // And a project to go on with in KiCad, in a folder of its own.
    window.desk.perform(Command::ExportKicad, &ctx);
    while window.desk.export.is_some() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        window.frame(vec![]);
    }
    let message = window.desk.workbench.message.clone().unwrap();
    assert!(message.starts_with("KiCad project: "), "{message}");
    for file in [format!("{name}.kicad_pro"), format!("{name}.kicad_pcb"), "sym-lib-table".into()] {
        assert!(window.dir.join("kicad").join(&file).is_file(), "{file}");
    }
}

fn typed(window: &mut Window, text: &str) {
    for letter in text.chars() {
        window.frame(vec![Event::Text(letter.to_string())]);
    }
    window.frame(vec![]);
}

/// A window with the keys of `editing`, the cursor at the first character.
fn with_modes(editing: crate::settings::Editing) -> Window {
    let mut window = Window::open();
    window.desk.settings.editing = editing;
    window.frame(vec![]);
    window.desk.workbench.pending_cursor = Some(0);
    for _ in 0..4 {
        window.frame(vec![]);
    }
    window
}

#[test]
fn the_editor_has_the_modes_of_vim() {
    use crate::modal::Mode;
    let mut window = with_modes(crate::settings::Editing::Vim);
    typed(&mut window, "dd");
    let rest = CODE.split_once('\n').unwrap().1;
    assert_eq!(window.desk.workbench.buffer, rest);
    typed(&mut window, "Oab");
    assert_eq!(window.desk.modes.mode(), Mode::Insert);
    assert!(window.desk.workbench.buffer.starts_with("ab\nGND"));
    // Escape leaves the mode, not the editor.
    window.press(Modifiers::NONE, EguiKey::Escape);
    assert_eq!(window.desk.modes.mode(), Mode::Normal);
    typed(&mut window, "x");
    assert!(window.desk.workbench.buffer.starts_with("a\nGND"));
    typed(&mut window, "uuu");
    assert_eq!(window.desk.workbench.buffer, CODE);
    // The views follow.
    assert!(window.desk.workbench.diagnostics.is_empty());
    typed(&mut window, ":3");
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert_eq!(window.desk.workbench.lit().label().as_deref(), Some("R1"));
}

#[test]
fn keys_that_come_in_one_frame_keep_their_order() {
    let mut window = with_modes(crate::settings::Editing::Vim);
    let text = |text: &str| Event::Text(text.into());
    let escape = Event::Key {
        key: EguiKey::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    window.frame(vec![text("i"), text("#"), text(" "), escape, text("x"), text("j"), text("x")]);
    window.frame(vec![]);
    assert!(window.desk.workbench.buffer.starts_with("#VCC = rail(\"VCC\", 5V)\nGD"));
}

#[test]
fn the_editor_has_the_keys_of_helix() {
    let mut window = with_modes(crate::settings::Editing::Helix);
    typed(&mut window, "xd:w");
    window.press(Modifiers::NONE, EguiKey::Enter);
    let rest = CODE.split_once('\n').unwrap().1;
    assert_eq!(std::fs::read_to_string(window.dir.join("main.ecl")).unwrap(), rest);
}

#[test]
fn without_modes_letters_are_letters() {
    let mut window = with_modes(crate::settings::Editing::Standard);
    typed(&mut window, "dd");
    assert!(window.desk.workbench.buffer.starts_with("ddVCC"));
}

// ---------------------------------------------------------------- the parts

/// All windows share the libraries: a test that finds parts must not find those
/// that another imports. They take turns.
static LIBRARIES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A window on the catalogue beside the schematic, with the libraries read;
/// `None` where KiCad's are not installed.
fn catalogue() -> Option<Window> {
    cw_kicad::installed::symbol("Timer:NE555P").ok()?;
    let turn = LIBRARIES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut window = Window::open();
    window.turn = Some(turn);
    window.desk.perform(Command::Show(View::Parts), &window.ctx.clone());
    window.settle();
    Some(window)
}

impl Window {
    /// Frames until no other thread is at anything for the catalogue.
    fn settle(&mut self) {
        for _ in 0..600 {
            self.frame(vec![]);
            let busy = self.desk.shelf.poll(&mut self.desk.workbench);
            if !busy && self.desk.shelf.catalogue.is_some() {
                self.frame(vec![]);
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("the catalogue never settled");
    }

    /// Where something with this word on it is.
    fn find(&mut self, word: &str) -> Pos2 {
        fn within(shape: &egui::Shape, word: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(text) if text.galley.text().contains(word) => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| within(shape, word)),
                _ => None,
            }
        }
        let shapes = self.frame(vec![]).shapes;
        let found = shapes.iter().rev().find_map(|clipped| {
            within(&clipped.shape, word).filter(|at| clipped.clip_rect.contains(*at))
        });
        found.unwrap_or_else(|| panic!("no {word:?} on screen"))
    }

    fn tap(&mut self, at: Pos2) {
        self.drag(at, at);
    }
}

#[test]
fn a_part_is_found_and_dragged_onto_the_schematic() {
    let Some(mut window) = catalogue() else { return };
    // Other tests have libraries of their own.
    window.desk.shelf.filter.origin = Some(cw_kicad::installed::Origin::KiCad);
    window.frame(vec![Event::Text("ne555p".into())]);
    window.settle();
    let first = window.desk.shelf.found[0];
    let catalogue = window.desk.shelf.catalogue.clone().unwrap();
    assert_eq!(catalogue.entries[first].id, "Timer:NE555P");

    let row = window.find("NE555P");
    window.tap(row);
    let picked = window.desk.shelf.picked.as_ref().unwrap();
    assert_eq!(picked.id(), "Timer:NE555P");
    assert_eq!(picked.preview.problem, None);
    assert!(picked.preview.sheet.is_some() && picked.preview.has_model());

    let sheet = window.area(View::Schematic).1.center();
    window.drag(row, sheet);
    assert!(window.desk.workbench.buffer.contains("U1 = \"Timer:NE555P\"\n"), "{}", window.desk.workbench.buffer);
    assert!(!window.desk.workbench.outdated());
    assert_eq!(window.desk.workbench.selected.as_deref(), Some("U1"));
    // Let go elsewhere it does nothing.
    let before = window.desk.workbench.buffer.clone();
    window.drag(row, window.header(View::Parts));
    assert_eq!(window.desk.workbench.buffer, before);
}

#[test]
fn enter_shows_the_part_in_full_and_escape_closes_that() {
    let Some(mut window) = catalogue() else { return };
    window.frame(vec![Event::Text("lm358".into())]);
    window.settle();
    window.press(Modifiers::NONE, EguiKey::Enter);
    assert!(window.desk.shelf.large);
    let button = window.find("Add to the code");
    window.tap(button);
    assert!(!window.desk.shelf.large, "{button} {:?}", window.desk.workbench.message);
    assert!(window.desk.workbench.buffer.contains("LM358"));
    window.desk.shelf.large = true;
    window.frame(vec![]);
    window.press(Modifiers::NONE, EguiKey::Escape);
    assert!(!window.desk.shelf.large);
}

#[test]
fn a_resistor_is_written_as_the_language_has_it() {
    let Some(mut window) = catalogue() else { return };
    let shelf = &mut window.desk.shelf;
    let entries = &shelf.catalogue.as_ref().unwrap().entries;
    let index = entries.iter().position(|entry| entry.id == "Device:R").unwrap();
    shelf.show(index);
    let pick = shelf.picked.as_ref().unwrap().pick().unwrap();
    assert!(shelf.put(pick, &mut window.desk.workbench));
    assert!(window.desk.workbench.buffer.contains("R3 = resistor 10k\n"));
}

#[test]
fn a_part_is_made_from_a_package_and_used() {
    let Some(mut window) = catalogue() else { return };
    let ctx = window.ctx.clone();
    window.desk.perform(Command::NewPart, &ctx);
    window.frame(vec![]);
    let catalogue = window.desk.shelf.catalogue.clone().unwrap();
    let making = window.desk.shelf.making.as_mut().unwrap();
    making.draft.name = "sensor".into();
    making.family = 1;
    making.repackage(&catalogue);
    assert!(making.draft.footprint.contains("SOIC-8"));
    making.draft.pins[0].name = "VDD".into();
    making.look();
    assert!(making.preview.sheet.is_some() && making.preview.board.is_some(), "{:?}", making.preview.problem);
    let create = window.find("Create");
    window.tap(create);
    assert!(window.desk.shelf.making.is_none());
    let workbench = &mut window.desk.workbench;
    assert!(workbench.buffer.contains("import \"parts.ecl\"") && workbench.buffer.contains("U1 = sensor\n"));
    assert!(!workbench.outdated(), "{:?}", workbench.diagnostics);
    let labels: Vec<String> = {
        let end = workbench.buffer.len();
        workbench.completions(end).unwrap().1.into_iter().map(|c| c.label).collect()
    };
    assert!(labels.contains(&"U1".to_string()));
}

/// Nothing of EasyEDA is fetched before its licence is accepted, and what is
/// says whose it is.
#[test]
fn a_part_downloaded_from_another_site_is_offered_and_imported() {
    let Some(mut window) = catalogue() else { return };
    let folder = std::env::temp_dir().join(format!("cw-arrive-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&folder).unwrap();
    window.desk.shelf.watch = Some(cw_parts::sites::Watch::new(folder.clone()));
    window.frame(vec![]);
    window.find("it will be offered here");
    let part = r#"(footprint "Odd" (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu")))"#;
    std::fs::write(folder.join("Odd.kicad_mod"), part).unwrap();
    for _ in 0..200 {
        if !window.desk.shelf.arrived.is_empty() {
            break;
        }
        window.frame(vec![]);
        std::thread::sleep(Duration::from_millis(20));
    }
    window.frame(vec![]);
    window.find("Odd.kicad_mod was downloaded");
    let library = window.desk.workbench.root.join("library/footprints/Odd.pretty/Odd.kicad_mod");
    assert!(!library.exists(), "only when the user says so");
    let button = window.find("Import");
    window.tap(button);
    window.settle();
    assert!(library.is_file());
    assert!(window.desk.shelf.arrived.is_empty() && window.desk.shelf.watch.is_none());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_drawings_of_easyeda_need_their_licence() {
    let Some(mut window) = catalogue() else { return };
    let offer = cw_parts::online::Offer { name: "NE555DR".into(), package: "SOIC-8".into(), lcsc: 7593, ..Default::default() };
    let shelf = &mut window.desk.shelf;
    shelf.online = true;
    shelf.offers = Some(vec![offer]);
    window.frame(vec![]);
    let row = window.find("NE555DR");
    window.tap(row);
    let button = window.find("Drawings from EasyEDA");
    window.tap(button);
    window.frame(vec![]);
    window.find("belong to JLCEDA/EasyEDA");
    let cancel = window.find("Cancel");
    window.tap(cancel);
    assert!(!window.desk.shelf.licence && !window.desk.shelf.drawing() && !window.desk.settings.easyeda);

    // In the settings the box is only ticked by accepting.
    window.desk.preferences = Some(Preferences::default());
    window.frame(vec![]);
    window.frame(vec![]);
    let tick = window.find("I accept its licence");
    window.tap(tick);
    window.frame(vec![]);
    assert!(!window.desk.settings.easyeda);
    let accept = window.find("I accept these terms");
    window.tap(accept);
    window.frame(vec![]);
    assert!(window.desk.settings.easyeda && window.desk.preferences.is_some());
    let tick = window.find("I accept its licence");
    window.tap(tick);
    assert!(!window.desk.settings.easyeda, "taken back at once");
    window.desk.preferences = None;

    let fetched = cw_parts::easyeda::Fetched {
        symbol: "EasyEDA:X".into(),
        footprint: "EasyEDA:Y".into(),
        model: false,
    };
    window.desk.shelf.drawn(7593, fetched, &window.desk.workbench);
    window.frame(vec![]);
    window.find("Copyright JLCEDA/EasyEDA");
}

#[test]
fn an_offer_without_a_symbol_asks_for_its_pins() {
    let Some(mut window) = catalogue() else { return };
    let offer = |name: &str, package: &str| cw_parts::online::Offer {
        name: name.into(),
        package: package.into(),
        ..Default::default()
    };
    let shelf = &mut window.desk.shelf;
    shelf.online = true;
    shelf.offers = Some(vec![offer("NE555DR", "SOIC-8"), offer("QQZ99118", "TSSOP-16")]);
    window.frame(vec![]);
    let row = window.find("NE555DR");
    window.tap(row);
    let button = window.find("Add to the code");
    window.tap(button);
    let text = &window.desk.workbench.buffer;
    assert!(text.contains("U1 = ne555dr\n"), "{text}");
    assert!(!window.desk.workbench.outdated(), "{:?}", window.desk.workbench.diagnostics);
    // A second one is of the same kind.
    let button = window.find("Add another");
    window.tap(button);
    assert!(window.desk.workbench.buffer.contains("U2 = ne555dr\n"));

    let row = window.find("QQZ99118");
    window.tap(row);
    let button = window.find("Name its pins");
    window.tap(button);
    assert_eq!(window.desk.shelf.making.as_ref().unwrap().draft.pins.len(), 16);
    window.frame(vec![]);
}

#[test]
fn an_imported_part_is_shown_and_can_be_used() {
    let Some(mut window) = catalogue() else { return };
    // One of KiCad's own, as somebody else's file.
    let folder = cw_kicad::installed::symbol_folders().pop().unwrap().1;
    let file = window.dir.join("Theirs.kicad_sym");
    std::fs::copy(folder.join("Timer.kicad_sym"), &file).unwrap();
    window.desk.shelf.bring(vec![file], &window.desk.workbench);
    window.settle();
    assert!(window.desk.shelf.import.is_none(), "{:?}", window.desk.shelf.import);
    assert!(window.dir.join("library/symbols/Theirs.kicad_sym").is_file());
    let picked = window.desk.shelf.picked.as_ref().unwrap();
    assert!(picked.id().starts_with("Theirs:"));
    let pick = picked.pick().unwrap();
    assert!(window.desk.shelf.put(pick, &mut window.desk.workbench));
    assert!(!window.desk.workbench.outdated(), "{:?}", window.desk.workbench.diagnostics);
    // What is no part says so in the dialog.
    let bad = window.dir.join("bad.kicad_sym");
    std::fs::write(&bad, "hello").unwrap();
    window.desk.shelf.bring(vec![bad], &window.desk.workbench);
    window.settle();
    assert!(window.desk.shelf.import.as_ref().unwrap().problem.is_some());
}

#[test]
fn a_library_part_is_completed_in_the_editor() {
    let Some(mut window) = catalogue() else { return };
    let ctx = window.ctx.clone();
    window.desk.workbench.set_buffer("VCC = 5V\nU1 = \"".into());
    window.desk.workbench.pending_cursor = Some(window.desk.workbench.buffer.len());
    window.desk.perform(Command::Show(View::Editor), &ctx);
    window.frame(vec![]);
    window.frame(vec![]);
    for letter in ["t", "i", "m", "e", "r", ":", "5", "5", "5", "p"] {
        window.frame(vec![Event::Text(letter.into())]);
    }
    assert!(window.desk.helper.offered().contains(&"Timer:NE555P"), "{:?}", window.desk.helper.offered());
    window.press(Modifiers::NONE, EguiKey::Tab);
    let text = &window.desk.workbench.buffer;
    assert!(text.contains("U1 = \"Timer:"), "{text}");
}

/// The firmware of the example runs in the window: its lamp follows the
/// button on the schematic and in the view, and the console answers.
#[test]
fn the_firmware_runs_in_the_window() {
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/lamp");
    let window = Window::open();
    std::fs::create_dir(window.dir.join("firmware")).unwrap();
    std::fs::copy(format!("{example}/firmware/lamp.elf"), window.dir.join("firmware/lamp.elf")).unwrap();
    std::fs::copy(format!("{example}/main.ecl"), window.dir.join("main.ecl")).unwrap();
    let mut window = Window::on(window.dir.clone());
    window.desk.layout = Layout::single(View::Schematic);
    window.desk.settings.follow = false;
    window.press(Modifiers::SHIFT, EguiKey::F5);
    assert!(window.desk.workbench.live.is_on(), "{:?}", window.desk.workbench.message);
    assert_eq!(window.desk.layout.workspace().name, "Live");
    assert!(window.desk.shows(View::Live));
    let until = |window: &mut Window, what: &str| {
        let start = std::time::Instant::now();
        while find(&window.frame(vec![]), what).is_none() {
            assert!(start.elapsed().as_secs() < 20, "{what} is not shown");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    until(&mut window, "lamp off");

    // Held down, the button is pressed; let go, it is not.
    let place = {
        let workbench = &window.desk.workbench;
        let of_button = std::collections::BTreeSet::from(["SW1".to_string()]);
        let extent = crate::canvas::place(workbench.schematic.as_ref().unwrap(), workbench.drawing.as_ref().unwrap(), &of_button);
        let middle = [(extent.min.x.0 + extent.max.x.0) / 2.0, (extent.min.y.0 + extent.max.y.0) / 2.0];
        window.desk.states[&window.area(View::Schematic).0].on_screen(View::Schematic, middle)
    };
    let button = |pressed| Event::PointerButton { pos: place, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE };
    window.frame(vec![Event::PointerMoved(place)]);
    window.frame(vec![button(true)]);
    assert!(window.desk.workbench.live.holds());
    let start = std::time::Instant::now();
    while !window.desk.workbench.live.glow().unwrap().contacts["SW1"] {
        assert!(start.elapsed().as_secs() < 20, "the button is not pressed");
        window.frame(vec![]);
    }
    until(&mut window, "lamp dim");
    window.frame(vec![button(false)]);
    window.frame(vec![]);
    assert_eq!(window.desk.workbench.selected, None, "a press is no pick");
    assert!(!window.desk.workbench.live.holds());
    until(&mut window, "lamp dim");
    let start = std::time::Instant::now();
    while window.desk.workbench.live.glow().unwrap().lamps["D1"] < 0.1 {
        assert!(start.elapsed().as_secs() < 20, "the lamp stays dark");
        window.frame(vec![]);
    }

    // The console.
    let field = window.find("A line for U1");
    window.tap(field);
    window.frame(vec![Event::Text("on".into())]);
    window.press(Modifiers::NONE, EguiKey::Enter);
    until(&mut window, "lamp on");

    // Other code is told, and the same key stops it.
    typed_into(&mut window, "R9 = 1k\n");
    assert!(window.desk.workbench.live.outdated);
    window.press(Modifiers::SHIFT, EguiKey::F5);
    assert!(!window.desk.workbench.live.is_on());
}

/// The same by the 3D view, whose model KiCad makes: its button
/// is pressed there, and its light comes on, in the colour that it names.
#[test]
fn the_board_is_used_in_3d() {
    if cw_core::tools::place(cw_core::tools::KICAD).is_none() {
        return;
    }
    let example = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/lamp");
    let window = Window::open();
    std::fs::create_dir(window.dir.join("firmware")).unwrap();
    std::fs::copy(format!("{example}/firmware/lamp.elf"), window.dir.join("firmware/lamp.elf")).unwrap();
    let code = std::fs::read_to_string(format!("{example}/main.ecl")).unwrap();
    std::fs::write(window.dir.join("main.ecl"), code.replace("D1 = led", "D1 = led \"green\"")).unwrap();
    let mut window = Window::on(window.dir.clone());
    window.desk.layout = Layout::single(View::View3d);
    window.desk.settings.follow = false;
    window.press(Modifiers::SHIFT, EguiKey::F5);
    let wait = |window: &mut Window, what: &str, is: &dyn Fn(&Window) -> bool| {
        let start = std::time::Instant::now();
        while !is(window) {
            assert!(start.elapsed().as_secs() < 25, "{what}: {:?}", window.desk.workbench.view3d.error());
            window.frame(vec![]);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    wait(&mut window, "the model", &|window| window.desk.workbench.view3d.model().is_some() && !window.desk.workbench.view3d.updating());
    wait(&mut window, "the run", &|window| window.desk.workbench.live.glow().is_some_and(|glow| glow.lamps.contains_key("D1")));
    std::thread::sleep(std::time::Duration::from_millis(200));
    window.frame(vec![]);

    // Where the switch is to be seen.
    let area = window.area(View::View3d);
    let place = window.desk.states[&area.0].in_3d("SW1").expect("the switch is to be seen");
    let button = |pressed| Event::PointerButton { pos: place, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE };
    window.frame(vec![Event::PointerMoved(place)]);
    window.frame(vec![button(true)]);
    assert!(window.desk.workbench.live.holds());
    wait(&mut window, "the contact", &|window| window.desk.workbench.live.glow().unwrap().contacts["SW1"]);
    std::thread::sleep(std::time::Duration::from_millis(200));
    let green = window.desk.workbench.live.glow().unwrap().colour("D1");
    assert!(green.g() > 2 * green.r(), "{green:?}");
    window.frame(vec![button(false)]);
    window.frame(vec![]);
    assert!(!window.desk.workbench.live.holds());
    assert_eq!(window.desk.workbench.selected, None, "a press is no pick");
    wait(&mut window, "the light", &|window| window.desk.workbench.live.glow().unwrap().lamps["D1"] > 0.1);
}

/// The workspaces for programs are there while the project has one.
#[test]
fn a_project_with_a_program_has_workspaces_for_it() {
    let mut window = Window::open();
    let ctx = window.ctx.clone();
    let count = window.desk.layout.workspaces.len();
    assert!(find(&window.frame(vec![]), "Firmware").is_none());
    let code = window.desk.workbench.buffer.clone();
    typed_into(&mut window, "part pico {\n    left 1 GPIO0, 2 GND\n}\nU1 = pico\nfirmware U1 \"app.elf\"\n");
    window.settle();
    assert_eq!(window.desk.layout.shown().len(), count + 2);
    assert_eq!(window.desk.layout.workspace().name, "Design", "nothing moves by itself");
    let tab = window.find("Firmware");
    window.tap(tab);
    assert_eq!(window.desk.layout.workspace().name, "Firmware");
    assert!(!window.frame(vec![]).shapes.is_empty());

    // Code that cannot be read for the moment changes nothing.
    let sound = window.desk.workbench.buffer.clone();
    window.desk.workbench.set_buffer(sound + "}\n");
    window.settle();
    assert_eq!(window.desk.layout.workspace().name, "Firmware");

    // Without the program they are gone, and not stepped through.
    window.desk.workbench.set_buffer(code);
    window.settle();
    assert_eq!(window.desk.layout.workspace().name, "Design");
    assert!(find(&window.frame(vec![]), "Firmware").is_none());
    for _ in 0..count {
        window.desk.perform(Command::NextWorkspace, &ctx);
        assert!(window.desk.layout.workspace().purpose.is_none());
    }
    assert_eq!(window.desk.layout.workspace().name, "Design");
}

/// Puts a line at the end of the open file.
fn typed_into(window: &mut Window, line: &str) {
    let text = window.desk.workbench.buffer.clone() + line;
    window.desk.workbench.set_buffer(text);
    window.frame(vec![]);
}

/// A chip that takes a program is found, and the project becomes one with
/// both, and electronics only again.
#[test]
fn a_project_is_converted_in_the_window() {
    let mut window = Window::open();
    window.desk.layout = Layout::single(View::Live);
    assert!(find(&window.frame(vec![]), "Electronics only").is_some());
    let pico = "part pico {\n    left 1 GPIO0, 2 GPIO1, 3 GND, 4 GPIO2, 5 GPIO3\n}\nU1 = pico\nU1.GPIO2 -- out -- R1.1\nR1 = 1k\nR1.2 -- U1.GND\n";
    window.desk.workbench.set_buffer(pico.into());
    window.desk.workbench.save().unwrap();
    window.settle();
    window.find("U1 can have a program");
    let button = window.find("Add firmware");
    window.tap(button);
    window.settle();
    assert!(window.desk.workbench.buffer.contains("firmware U1 \"firmware/build/app.elf\""), "{:?}", window.desk.workbench.message);
    let pins = std::fs::read_to_string(window.dir.join("firmware/pins.h")).unwrap();
    assert!(pins.contains("#define PIN_OUT 2 "), "{pins}");
    window.find("Electronics and firmware");
    window.find("Not running");

    let menu = window.find("Programs");
    window.tap(menu);
    let remove = window.find("Remove its program");
    window.tap(remove);
    window.settle();
    assert_eq!(window.desk.workbench.buffer.trim(), pico.trim());
    window.find("Add firmware");
    assert!(window.dir.join("firmware/main.c").exists());
}
