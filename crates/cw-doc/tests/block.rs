//! Circuits in use several times, each placed as a whole.

use cw_doc::{Lowered, lower_unrouted};
use cw_pcb::{Board, Layer};

const FRONT: &str = "VCC = 5V
circuit front {
    input in
    output out
    R1 = 1k
    C1 = 100nF
    in -- R1 -- out -- C1 -- GND
    board {
        place R1 at 0, 0
        place C1 at 3, 0 rotated 90
        track R1.2 to 1.5, 1 to C1.1
        via GND at 3, 2.5
        text \"front\" at 1, -2
        label C1 at 1, 0
        route out 0.4mm
    }
}
J1 = connector 4
A1, A2, A3, A4 = front { in = VCC }
A1.out -- J1.1
A2.out -- J1.2
A3.out -- J1.3
A4.out -- J1.4
";

fn made(code: &str) -> Lowered {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    lower_unrouted(&document).unwrap_or_else(|error| panic!("{error}"))
}

fn board(lowered: &Lowered) -> &Board {
    lowered.board.as_ref().unwrap()
}

fn spot(board: &Board, part: &str) -> ([f64; 2], f64, Layer) {
    let on = board.footprint_by_reference(part).unwrap_or_else(|| panic!("no {part}"));
    (on.at, on.rotation, on.layer)
}

fn messages(lowered: &Lowered) -> Vec<&str> {
    lowered.warnings.iter().map(|warning| warning.message.as_str()).collect()
}

#[test]
fn each_use_has_the_layout_at_its_own_place() {
    let code = format!(
        "{FRONT}board {{
    size 80, 60
    place J1 at 5, 30
    place A1 at 20, 10
    place A2 at 20, 30 rotated 90
    place A3 at 50, 10 on bottom
    place A4 at 50, 30 on bottom rotated 90
    route all 0.2mm
}}\n"
    );
    let lowered = made(&code);
    assert_eq!(messages(&lowered), Vec::<&str>::new());
    let board = board(&lowered);
    assert_eq!(spot(board, "A1_R1"), ([20.0, 10.0], 0.0, Layer::Fcu));
    assert_eq!(spot(board, "A1_C1"), ([23.0, 10.0], 90.0, Layer::Fcu));
    // A quarter turn is counter-clockwise, and y goes down.
    assert_eq!(spot(board, "A2_C1"), ([20.0, 27.0], 180.0, Layer::Fcu));
    // On the bottom left and right change places.
    assert_eq!(spot(board, "A3_C1"), ([47.0, 10.0], 270.0, Layer::Bcu));
    assert_eq!(spot(board, "A4_C1"), ([50.0, 33.0], 0.0, Layer::Bcu));

    // The distances between all pads of a use are the same in each.
    let pads = |name: &str| {
        let own = board.pads().filter(|(part, _)| part.reference.starts_with(name));
        own.map(|(part, pad)| part.pad_centre(pad)).collect::<Vec<_>>()
    };
    let gaps = |name: &str| {
        let pads = pads(name);
        let all = pads.iter().flat_map(|a| pads.iter().map(move |b| (a[0] - b[0]).hypot(a[1] - b[1])));
        all.collect::<Vec<_>>()
    };
    for name in ["A2", "A3", "A4"] {
        assert!(gaps("A1").iter().zip(gaps(name)).all(|(a, b)| (a - b).abs() < 1e-6), "{name}");
    }

    // So are the copper and the text, each on its own net and its own side.
    assert_eq!((board.segments.len(), board.vias.len(), board.texts.len()), (8, 4, 4));
    for (index, name) in ["A1", "A2", "A3", "A4"].into_iter().enumerate() {
        let side = if index < 2 { Layer::Fcu } else { Layer::Bcu };
        let own = &board.segments[2 * index..2 * index + 2];
        let pin = |part: &str, number: &str| {
            let on = board.footprint_by_reference(&format!("{name}_{part}")).unwrap();
            let pad = on.pads.iter().find(|pad| pad.number == number).unwrap();
            (on.pad_centre(pad), pad.net)
        };
        let (from, net) = pin("R1", "2");
        assert!((own[0].start[0] - from[0]).hypot(own[0].start[1] - from[1]) < 1e-5);
        assert!(own.iter().all(|track| track.net == net && track.layer == side && track.width == 0.4));
        assert_eq!(board.texts[index].layer, side);
    }
    assert_eq!(board.texts[1].at, [18.0, 29.0]);
    let blocks: Vec<_> = lowered.blocks.iter().map(|b| (b.path.as_str(), b.put.is_some(), b.parts.len())).collect();
    assert_eq!(blocks, [("A1", true, 2), ("A2", true, 2), ("A3", true, 2), ("A4", true, 2)]);
}

#[test]
fn a_part_with_a_line_of_its_own_is_there() {
    let code = format!("{FRONT}board {{\n    place A1 at 20, 10\n    place A1.C1 at 30, 12\n}}\n");
    let lowered = made(&code);
    let board = board(&lowered);
    assert_eq!(spot(board, "A1_C1"), ([30.0, 12.0], 0.0, Layer::Fcu));
    assert_eq!(spot(board, "A1_R1"), ([20.0, 10.0], 0.0, Layer::Fcu));
    assert_eq!(board.footprints.len(), 2);
    assert_eq!(lowered.blocks[0].put.as_ref().unwrap().parts, ["A1_R1"]);
}

#[test]
fn a_layout_can_have_circuits_in_it() {
    let code = FRONT.replace("J1 = connector 4\n", "").split("A1, A2").next().unwrap().to_string()
        + "circuit two {
    input in
    L, R = front { in = in }
    board {
        place L at 0, 0
        place R at 10, 0 rotated 180
    }
}
B1, B2 = two { in = VCC }
board {
    place B1 at 10, 10
    place B2 at 40, 10 rotated 90
    place B2.R at 60, 20
}
";
    let lowered = made(&code);
    let board = board(&lowered);
    assert_eq!(spot(board, "B1_L_C1").0, [13.0, 10.0]);
    assert_eq!(spot(board, "B1_R_C1"), ([17.0, 10.0], 270.0, Layer::Fcu));
    assert_eq!(spot(board, "B2_L_C1").0, [40.0, 7.0]);
    assert_eq!(spot(board, "B2_R_C1"), ([63.0, 20.0], 90.0, Layer::Fcu));
    assert_eq!(board.footprints.len(), 8);
}

#[test]
fn a_width_on_the_board_is_before_that_of_the_circuit() {
    let code = format!("{FRONT}board {{\n    place A1 at 20, 10\n    route A2.out 1mm\n    route all 0.2mm\n}}\n");
    let lowered = made(&code);
    let plan = &lowered.routing.plan;
    let width = |part: &str| {
        let on = lowered.netlist.symbols.iter().find(|s| {
            s.properties.iter().any(|p| p.name == "Reference" && p.value == part)
        });
        let pin = |pin: &cw_netlist::PinRef| Some(pin.symbol) == on.map(|on| on.uuid) && pin.number == "2";
        let net = lowered.netlist.nets.iter().find(|net| net.pins.iter().any(pin)).unwrap();
        let index = board(&lowered).nets.iter().find(|other| other.name == net.name).unwrap().index;
        plan.orders.iter().find(|order| order.net == index).unwrap().width
    };
    assert_eq!((width("A1_R1"), width("A2_R1")), (0.4, 1.0));
}

#[test]
fn what_is_wrong_with_a_layout_is_said_once() {
    let code = FRONT.replace("place R1 at 0, 0", "place R1 at 0, 0\n        place R9 at 1, 1\n        size 10, 10")
        + "R9 = 1k\nR9.1 -- VCC\nboard {\n    place A1 at 20, 10\n    place A2 at 40, 10\n    place A1 at 5, 5\n}\n";
    let lowered = made(&code);
    let said = messages(&lowered);
    let about = |words: &str| said.iter().filter(|message| message.contains(words)).count();
    assert_eq!(about("there is no `R9` in this circuit"), 1, "{said:?}");
    assert_eq!(about("about the whole board"), 1, "{said:?}");
    assert_eq!(about("`A1` is placed already"), 1, "{said:?}");
    assert!(board(&lowered).footprint_by_reference("R9").is_none());

    let bare = "VCC = 5V\ncircuit f {\n input in\n R1 = 1k\n in -- R1 -- GND\n}\nA1 = f { in = VCC }\nboard { place A1 at 1, 1 }\n";
    let lowered = made(bare);
    assert!(messages(&lowered)[0].contains("the circuit `f` has no layout"), "{:?}", messages(&lowered));
}

#[test]
fn a_place_in_a_circuit_is_found_from_one_on_the_board() {
    for (rotation, flipped) in [(0.0, false), (90.0, false), (30.0, true), (270.0, true)] {
        let shift = cw_doc::Shift { at: [12.0, 7.5], rotation, flipped };
        assert_eq!(shift.back(shift.point([3.25, -1.5])), [3.25, -1.5]);
        assert!((shift.turn_back(shift.turn(45.0)) - 45.0).abs() < 1e-9);
    }
}
