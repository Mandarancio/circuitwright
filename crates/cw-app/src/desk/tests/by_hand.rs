//! Changing the drawings with the mouse, which has to change the code.

use super::*;

const BOARD: &str = "VCC = 5V
R1, R2 = 1k
VCC -- R1 -- out -- R2 -- GND
board {
    size 40, 20
    route all 0.2mm
    place R1 at 10, 10
    place R2 at 30, 10
}
";

/// A window with only `view`, which is in edit mode.
fn editing(view: View, code: &str) -> Window {
    let mut window = Window::open();
    window.desk.workbench.set_buffer(code.into());
    window.desk.layout = Layout::single(view);
    window.frame(vec![]);
    window.click("Edit");
    window.routed();
    assert!(!window.desk.workbench.outdated(), "{:?}", window.desk.workbench.diagnostics);
    // Keys are for the view that the mouse is over.
    let over = window.area(view).1.center();
    window.frame(vec![Event::PointerMoved(over)]);
    window
}

impl Window {
    /// Lets the router come to its end.
    fn routed(&mut self) {
        for _ in 0..500 {
            self.frame(vec![]);
            if !self.desk.workbench.routing() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.rest();
    }

    fn spot(&self, at: [f64; 2]) -> Pos2 {
        let view = self.desk.placed.areas[0].1;
        self.desk.states[&self.area(view).0].on_screen(view, at)
    }

    fn drag_on(&mut self, from: [f64; 2], to: [f64; 2]) {
        let (from, to) = (self.spot(from), self.spot(to));
        self.drag(from, to);
        self.time += 1.0;
        self.routed();
    }

    fn click_on(&mut self, at: [f64; 2]) {
        let at = self.spot(at);
        self.drag(at, at);
        self.time += 1.0;
    }

    fn hit(&mut self, key: EguiKey) {
        self.press(Modifiers::NONE, key);
        self.routed();
    }

    #[track_caller]
    fn has(&self, line: &str) {
        let said = &self.desk.workbench.message;
        assert!(self.code().contains(line), "no `{line}` in\n{}\n{said:?}", self.code());
        assert!(!self.desk.workbench.outdated(), "{:?}", self.desk.workbench.diagnostics);
    }

    fn board(&self) -> &cw_pcb::Board {
        self.desk.workbench.pcb.board.as_ref().unwrap()
    }

    fn pad(&self, part: &str, number: &str) -> [f64; 2] {
        let part = self.board().footprint_by_reference(part).unwrap();
        part.pad_centre(part.pads.iter().find(|pad| pad.number == number).unwrap())
    }

    /// Where a pin is on the sheet.
    fn pin(&self, part: &str, number: &str) -> [f64; 2] {
        let workbench = &self.desk.workbench;
        let sheet = workbench.schematic.as_ref().unwrap();
        let symbol = sheet.items.iter().find_map(|item| match item {
            cw_core::schematic::Item::Symbol(symbol) if cw_thermal::reference_of(symbol) == part => Some(symbol),
            _ => None,
        });
        let at = cw_netlist::pin_at(symbol.unwrap(), workbench.library(), number).unwrap();
        [at.x.0, at.y.0]
    }

    fn part(&self, part: &str) -> [f64; 2] {
        let (a, b) = (self.pin(part, "1"), self.pin(part, "2"));
        [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0]
    }
}

#[test]
fn a_part_is_moved_turned_and_flipped_on_the_board() {
    let mut window = editing(View::Pcb, BOARD);
    window.drag_on([10.0, 10.0], [12.1, 6.9]);
    window.has("    place R1 at 12, 7\n");
    // The pointer is still over it.
    window.hit(EguiKey::R);
    window.has("    place R1 at 12, 7 rotated 90\n");
    window.hit(EguiKey::F);
    window.has("    place R1 at 12, 7 on bottom rotated 90\n");
    for _ in 0..3 {
        window.press(Modifiers::COMMAND, EguiKey::Z);
    }
    assert_eq!(window.code(), BOARD);
    window.press(Modifiers::COMMAND | Modifiers::SHIFT, EguiKey::Z);
    window.has("    place R1 at 12, 7\n");
    // Nothing of it is saved by itself.
    assert!(window.desk.workbench.dirty());
}

#[test]
fn without_edit_mode_the_mouse_moves_the_view() {
    let mut window = editing(View::Pcb, BOARD);
    window.click("Edit");
    window.drag_on([10.0, 10.0], [12.0, 7.0]);
    assert_eq!(window.code(), BOARD);
}

#[test]
fn a_routed_track_is_bent_and_then_is_in_the_code() {
    let mut window = editing(View::Pcb, BOARD);
    let (from, to) = (window.pad("R1", "2"), window.pad("R2", "1"));
    assert!(!window.board().segments.is_empty());
    let y = (from[1] + to[1]) / 2.0;
    window.drag_on([20.0, y], [20.0, 15.0]);
    window.has("    track R");
    window.has(" to 20, 15 to ");
    // It is by hand now: a corner of it is moved.
    window.drag_on([20.0, 15.0], [22.0, 16.0]);
    window.has("22, 16");
    assert!(!window.code().contains("20, 15"));
    window.hit(EguiKey::Delete);
    assert!(!window.code().contains("track"), "{}", window.code());
}

/// The router would only lay it again.
#[test]
fn a_routed_track_that_is_deleted_stays_away() {
    let mut window = editing(View::Pcb, BOARD);
    let y = window.pad("R1", "2")[1];
    window.click_on([20.0, y]);
    window.hit(EguiKey::Delete);
    window.has("    route all 0.2mm\n    route out off\n");
    assert!(window.board().segments.is_empty());
    assert!(!window.desk.workbench.pcb.rats.is_empty());
}

#[test]
fn a_track_is_laid_pad_by_pad_and_through_the_board() {
    let mut window = editing(View::Pcb, BOARD);
    let (from, to) = (window.pad("R1", "2"), window.pad("R2", "1"));
    window.hit(EguiKey::X);
    window.click_on(from);
    window.click_on([15.0, 15.0]);
    window.hit(EguiKey::V);
    window.click_on([25.0, 15.0]);
    window.hit(EguiKey::V);
    window.click_on(to);
    window.routed();
    window.has("    track R1.2 to 15, 15 on bottom to 25, 15 on top to R2.1\n");
    assert_eq!(window.board().vias.len(), 2);
    assert!(window.desk.workbench.pcb.rats.is_empty());
}

#[test]
fn a_plane_a_via_and_a_text_are_put_on_the_board() {
    let mut window = editing(View::Pcb, BOARD);
    window.click("Plane");
    window.drag_on([2.0, 2.0], [38.0, 6.0]);
    window.has("    plane GND on top within 2, 2 to 38, 6\n");
    window.click("Via");
    window.click_on([5.0, 4.0]);
    window.has("    via GND at 5, 4\n");
    window.click("Text");
    window.click_on([20.0, 17.0]);
    window.has("    text \"Text\" at 20, 17\n");
    window.hit(EguiKey::Escape);
    // A corner of the plane, and the text with it out of the way.
    window.drag_on([38.0, 6.0], [30.0, 7.0]);
    window.has("within 2, 2 to 38, 2 to 30, 7 to 2, 6");
    window.drag_on([20.0, 17.0], [10.0, 16.0]);
    window.has("text \"Text\" at 10, 16");
    window.hit(EguiKey::R);
    window.has("text \"Text\" at 10, 16 rotated 90");
    window.hit(EguiKey::Delete);
    assert!(!window.code().contains("text"));
}

#[test]
fn an_area_without_copper_is_drawn_and_changed() {
    let mut window = editing(View::Pcb, BOARD);
    window.click("Keep-out");
    window.drag_on([2.0, 14.0], [12.0, 18.0]);
    window.has("    keepout 2, 14 to 12, 18\n");
    assert_eq!(window.board().keepouts.len(), 1);
    window.hit(EguiKey::Escape);
    window.drag_on([12.0, 18.0], [14.0, 19.0]);
    window.has("    keepout 2, 14 to 12, 14 to 14, 19 to 2, 18\n");
    window.click("vias");
    window.has("    keepout tracks, planes 2, 14 to ");
    // The keys are the view's when the mouse is back in it.
    window.click_on([6.0, 14.0]);
    window.hit(EguiKey::Delete);
    assert!(!window.code().contains("keepout"));
}

#[test]
fn the_name_of_a_part_is_moved_and_left_out() {
    let mut window = editing(View::Pcb, BOARD);
    let label = window.board().label(window.board().footprint_by_reference("R2").unwrap()).unwrap();
    window.drag_on(label.at, [label.at[0], 14.0]);
    window.has("    label R2 at 0, 4\n");
    window.hit(EguiKey::Delete);
    window.has("    label R2 off\n");
}

#[test]
fn a_pair_is_laid_with_equal_lengths() {
    let code = "J1, J2 = connector 4\nJ1.1 -- P -- J2.1\nJ1.2 -- N -- J2.2\nboard {\n    size 60, 40\n    place J1 at 10, 15\n    place J2 at 50, 25\n    pair P, N 0.2mm gap 0.2mm\n    route P, N off\n}\n";
    let mut window = editing(View::Pcb, code);
    window.hit(EguiKey::D);
    window.click_on(window.pad("J1", "1"));
    window.click_on([30.0, 15.0]);
    window.click_on(window.pad("J2", "1"));
    window.routed();
    window.has("    track J1.1 to ");
    window.has("    track J1.2 to ");
    let board = window.board();
    let length = |name: &str| {
        let net = board.nets.iter().find(|net| net.name == name).unwrap().index;
        let own = board.segments.iter().filter(|track| track.net == net);
        own.map(|track| (track.end[0] - track.start[0]).hypot(track.end[1] - track.start[1])).sum::<f64>()
    };
    assert!((length("P") - length("N")).abs() < 0.12, "{} {}", length("P"), length("N"));
    assert!(window.desk.workbench.pcb.rats.is_empty());
}

#[test]
fn a_symbol_is_moved_and_turned_and_the_others_stay() {
    let mut window = editing(View::Schematic, BOARD);
    let (r1, r2) = (window.part("R1"), window.part("R2"));
    window.drag_on(r1, [r1[0] - 12.7, r1[1] + 7.62]);
    window.has("sheet {\n    place R1 at ");
    let now = window.part("R1");
    assert!((now[0] - r1[0] + 12.7).abs() < 0.01 && (now[1] - r1[1] - 7.62).abs() < 0.01, "{r1:?} {now:?}");
    assert_eq!(window.part("R2"), r2);
    window.hit(EguiKey::R);
    window.has("rotated");
    let turned = window.part("R1");
    assert!((turned[0] - now[0]).abs() < 0.01 && (turned[1] - now[1]).abs() < 0.01);
    window.hit(EguiKey::Delete);
    assert!(!window.code().contains("place R1 at -"));
    assert_eq!(window.part("R1"), r1);
}

#[test]
fn a_symbol_does_not_go_on_top_of_another() {
    let mut window = editing(View::Schematic, BOARD);
    // One that nobody has put makes room.
    window.drag_on(window.part("R1"), window.part("R2"));
    window.has("place R1 at");
    let apart = |window: &Window| window.part("R1") != window.part("R2");
    assert!(apart(&window));
    let r2 = window.part("R2");
    window.drag_on(r2, [r2[0] + 12.7, r2[1]]);
    window.has("place R2 at");
    let before = window.code().to_string();
    window.drag_on(window.part("R1"), window.part("R2"));
    assert_eq!(window.code(), before);
    assert!(apart(&window));
    assert!(window.desk.workbench.message.as_ref().unwrap().contains("on top"));
}

#[test]
fn a_wire_connects_and_a_tag_names() {
    let code = "VCC = 5V\nR1, R2, R3 = 1k\nVCC -- R1.1\nR1.2 -- R2.1\nR2.2 -- GND\nR3.2 -- GND\n";
    let mut window = editing(View::Schematic, code);
    window.hit(EguiKey::W);
    window.click_on(window.pin("R1", "2"));
    window.click_on(window.pin("R3", "1"));
    window.routed();
    window.has("R3.2 -- GND\nR1.2 -- R3.1\n");
    // They are connected: this is about the drawing.
    window.click_on(window.pin("R2", "2"));
    window.click_on(window.pin("R3", "2"));
    window.routed();
    window.has("sheet {\n    wire GND\n}");
    window.click("Tag");
    window.click_on(window.pin("R2", "2"));
    window.routed();
    window.has("sheet {\n    tag GND\n}");
    let field = find(&window.frame(vec![]), "Rearrange").unwrap() + vec2(130.0, 0.0);
    window.drag(field, field);
    window.frame(vec![Event::Text("mid".into())]);
    window.click_on(window.pin("R2", "1"));
    window.routed();
    window.has("mid -- R2.1\n");
    window.has("    tag mid\n");
    assert_eq!(window.desk.workbench.net_of_pin("R3", "1").as_deref(), Some("mid"));
    // Two nets with names are not joined by a slip of the hand.
    let before = window.code().to_string();
    window.click("Wire");
    window.click_on(window.pin("R1", "1"));
    window.click_on(window.pin("R1", "2"));
    assert_eq!(window.code(), before);
}

/// Or the 3D view would be made again for a symbol that moves.
#[test]
fn the_schematic_changes_nothing_on_the_board() {
    let code = BOARD.replace(" out --", "");
    let mut window = editing(View::Schematic, &code);
    let before = window.board().clone();
    let r1 = window.part("R1");
    window.drag_on(r1, [r1[0] - 12.7, r1[1]]);
    window.has("sheet {");
    assert!(crate::workbench::same_look(&before, window.board()));
    let mut other = before.clone();
    other.footprints[0].at[0] += 1.0;
    assert!(!crate::workbench::same_look(&before, &other));
}

#[test]
fn a_pin_is_taken_off_its_net() {
    let code = "VCC = 5V\nR1, R2, R3 = 1k\nVCC -- R1 -- out -- (R2, R3) -- GND\n";
    let mut window = editing(View::Schematic, code);
    window.click("Disconnect");
    window.click_on(window.pin("R2", "1"));
    window.routed();
    window.has("VCC -- R1 -- out -- R3 -- GND\nR2 -- GND\n");
    let net = |window: &Window, part: &str, pin: &str| window.desk.workbench.net_of_pin(part, pin);
    assert_eq!(net(&window, "R3", "1").as_deref(), Some("out"));
    assert_ne!(net(&window, "R2", "1").as_deref(), Some("out"));
    assert_eq!(net(&window, "R2", "2").as_deref(), Some("GND"));
    window.click_on(window.pin("R2", "1"));
    assert!(window.desk.workbench.message.as_ref().unwrap().contains("not connected"));
    window.press(Modifiers::COMMAND, EguiKey::Z);
    assert_eq!(window.desk.workbench.buffer, code);
}

/// The other uses of the circuit would lose it as well.
#[test]
fn a_pin_within_a_circuit_stays() {
    let code = "VCC = 5V\ncircuit load {\n    input a\n    R1 = 1k\n    a -- R1 -- GND\n}\nX1 = load { a = VCC }\nX2 = load { a = VCC }\n";
    let mut window = editing(View::Schematic, code);
    window.click("Disconnect");
    window.click_on(window.pin("X1_R1", "2"));
    assert_eq!(window.desk.workbench.buffer, code);
    assert!(window.desk.workbench.message.as_ref().unwrap().contains("only the code"));
}

const FRONTS: &str = "VCC = 5V
circuit front {
    input in
    output out
    R1, R2 = 1k
    in -- R1 -- out -- R2 -- GND
}
A1, A2 = front { in = VCC }
board {
    size 60, 40
    place A1.R1 at 10, 10
    place A1.R2 at 16, 10 rotated 90
    track A1.R1.2 to 13, 8 to A1.R2.1
    place A2.R1 at 40, 20 rotated 90
}
";

#[test]
fn a_layout_made_once_is_that_of_each_use() {
    let mut window = editing(View::Pcb, FRONTS);
    window.click_on([10.0, 10.0]);
    window.click("Make layout");
    window.routed();
    window.has(
        "    in -- R1 -- out -- R2 -- GND
    board {
        place R1 at 0, 0
        place R2 at 6, 0 rotated 90
        track R1.2 to 3, -2 to R2.1
    }
}
",
    );
    window.has("board {\n    size 60, 40\n    place A1 at 10, 10\n    place A2 at 40, 20 rotated 90\n}\n");
    assert_eq!(window.board().footprints.len(), 4);
    // A part moves all of it, with its copper; the other use stays.
    let other = window.pad("A2_R2", "1");
    window.drag_on([16.0, 10.0], [21.0, 15.0]);
    window.has("place A1 at 15, 15\n");
    assert_eq!(window.board().footprint_by_reference("A1_R2").unwrap().at, [21.0, 15.0]);
    assert_eq!(window.board().segments[0].end, [18.0, 13.0]);
    assert_eq!(window.pad("A2_R2", "1"), other);
    window.hit(EguiKey::R);
    window.has("place A1 at 15, 15 rotated 90\n");
    // By itself it gets a place of its own.
    window.click("As a whole");
    let at = window.board().footprint_by_reference("A1_R2").unwrap().at;
    window.drag_on(at, [30.0, 30.0]);
    window.has("place A1.R2 at 30, 30 rotated 180\n");
    window.has("place A1 at 15, 15 rotated 90\n");
}
