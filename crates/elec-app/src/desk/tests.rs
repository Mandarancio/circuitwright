use super::*;
use egui::{Event, Modifiers, PointerButton};
use std::path::PathBuf;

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
}

impl std::ops::Drop for Window {
    fn drop(&mut self) {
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
        let desk = Desk::new(Workbench::open(dir.clone()), None, files, "ngspice".into());
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let mut window = Self { ctx, desk, dir, time: 0.0 };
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
    window.desk.workbench.scroll_to_line(CODE.lines().count());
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
        matches!(item, elec_core::schematic::Item::Symbol(s) if elec_thermal::reference_of(s) == "R3")
    });
    assert_eq!(parts.count(), 1);
}

#[test]
fn clicking_a_part_on_the_board_picks_it_everywhere() {
    let mut window = Window::open();
    let rect = window.area(View::Pcb).1;
    // R1 is on the left of the two.
    let at = pos2(rect.left() + 0.1 * rect.width(), rect.center().y + HEADER / 2.0);
    let mut x = at.x;
    while window.desk.workbench.selected.is_none() && x < rect.center().x {
        window.drag(pos2(x, at.y - 25.0), pos2(x, at.y - 25.0));
        window.time += 1.0;
        x += 6.0;
    }
    assert_eq!(window.desk.workbench.selected.as_deref(), Some("R1"));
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
    let project = elec_kicad::project::init(&name.to_string_lossy()).expect("a project");
    let shell = Shell::new(project);
    let files = Files { project: dir.join(".elec/layout.toml"), user: dir.join("layout.toml") };
    let desk = Desk::new(Workbench::open(dir.clone()), Some(shell), files, "ngspice".into());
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
