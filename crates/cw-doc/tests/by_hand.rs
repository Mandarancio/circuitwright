//! What someone has put somewhere: parts on the sheet, texts on the board,
//! nets that the router is to leave alone.

use cw_core::schematic::{Item, LabelKind};
use cw_doc::{Lowered, Put, Subsheet, draw_section, lower};
use cw_pcb::Layer;

fn made(code: &str) -> Lowered {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    lower(&document).unwrap_or_else(|error| panic!("{error}"))
}

fn puts(schematic: &cw_core::schematic::Schematic) -> Vec<(String, Put)> {
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) if !symbol.lib_id.contains("power:") => Some(symbol),
        _ => None,
    });
    let name = |symbol: &cw_core::schematic::SymbolInstance| {
        symbol.properties.iter().find(|p| p.name == "Reference").unwrap().value.clone()
    };
    symbols.map(|symbol| (name(symbol), Put::of(&symbol.at))).collect()
}

const CODE: &str = "VCC = 5V\nR1, R2, R3 = 10k\nC1 = 1uF\nVCC -- R1 -- out -- (R2, C1) -- GND\nout -- R3 -- GND\n";

#[test]
fn a_part_is_where_the_code_puts_it_and_the_others_stay() {
    let before = made(CODE);
    let after = made(&format!("{CODE}sheet {{\n    place R3 at 90, 40 rotated 90 mirrored\n}}\n"));
    assert!(after.warnings.is_empty(), "{:?}", after.warnings);
    let there = Put { at: (90, 40), turns: 1, mirrored: true };
    for (was, is) in puts(&before.schematic).iter().zip(puts(&after.schematic)) {
        let wanted = if was.0 == "R3" { ("R3".into(), there) } else { was.clone() };
        assert_eq!(is, wanted);
    }
    let nets = |lowered: &Lowered| lowered.netlist.nets.iter().map(|n| n.pins.len()).collect::<Vec<_>>();
    assert_eq!(nets(&before), nets(&after));
}

#[test]
fn a_part_in_the_way_gives_way() {
    let before = puts(&made(CODE).schematic);
    let at = before.iter().find(|put| put.0 == "R1").unwrap().1.at;
    let after = made(&format!("{CODE}sheet {{ place C1 at {}, {} }}\n", at.0, at.1));
    assert!(after.warnings.is_empty(), "{:?}", after.warnings);
    let after = puts(&after.schematic);
    let of = |name: &str| after.iter().find(|put| put.0 == name).unwrap().1.at;
    assert_eq!(of("C1"), at);
    assert_ne!(of("R1"), at);
}

#[test]
fn two_parts_on_one_place_are_told_and_short_nothing() {
    let code = format!("{CODE}sheet {{\n    place R1 at 50, 50\n    place R3 at 50, 50\n}}\n");
    let after = made(&code);
    assert!(after.warnings[0].message.contains("on top of each other"), "{:?}", after.warnings);
    assert_eq!(puts(&after.schematic), puts(&made(CODE).schematic));
}

#[test]
fn a_net_is_drawn_by_its_name_or_by_wires() {
    let count = |code: &str| {
        let lowered = made(code);
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        let labels = lowered.schematic.items.iter().filter(|item| {
            matches!(item, Item::Label(label) if label.text == "out" && label.kind == LabelKind::Global)
        });
        labels.count()
    };
    assert_eq!(count(CODE), 1);
    assert_eq!(count(&format!("{CODE}sheet {{ tag out }}\n")), 4);
    let far = "place R3 at 300, 40";
    assert!(count(&format!("{CODE}sheet {{ {far} }}\n")) > 1);
    assert_eq!(count(&format!("{CODE}sheet {{\n {far}\n wire out\n}}\n")), 1);
}

#[test]
fn a_circuit_in_use_has_a_sheet_of_its_own() {
    let code = "circuit half {\n input a\n output b\n R1 = 1k\n R2 = 1k\n a -- R1 -- b -- R2 -- GND\n}\n\
                VCC = 5V\nF1 = half { a = VCC }\nF2 = half { a = F1.b }\nR9 = 1k\nF2.b -- R9 -- GND\n\
                sheet F1 { place F1.R2 at 70, 30 }\n";
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    let lowered = lower(&document).unwrap();
    assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
    assert_eq!(lowered.paths["F1_R2"], "F1.R2");
    assert_eq!(lowered.paths["R9"], "R9");
    let of = |name: &str| {
        let part = Subsheet::Use(name.into());
        let section = lowered.sections.iter().find(|section| section.part == part).unwrap();
        puts(&draw_section(&document, &part, &section.parts, &lowered.netlist).unwrap().schematic)
    };
    assert_eq!(of("F1_")[1].1.at, (70, 30));
    assert_ne!(of("F2_")[1].1.at, (70, 30));
    // What the code can call the nets.
    let name = |net: &str| lowered.meanings.name_of(net, &lowered.netlist, &lowered.paths);
    assert_eq!(name("VCC").as_deref(), Some("VCC"));
    let pads = &lowered.netlist.nets;
    assert!(pads.iter().all(|net| name(&net.name).is_some()), "{pads:?}");
}

#[test]
fn unknown_names_on_a_sheet_are_told() {
    let lowered = made(&format!("{CODE}sheet {{\n place R7 at 1, 1\n tag oout\n}}\nsheet \"x.ecl\" {{ }}\n"));
    assert_eq!(lowered.warnings.len(), 3, "{:?}", lowered.warnings);
}

/// `sheet` is still a name where it is used as one.
#[test]
fn a_part_can_be_called_sheet() {
    let lowered = made("VCC = 5V\nR1 = 1k\nVCC -- R1 -- sheet\nsheet -- GND\n");
    assert!(lowered.schematic.items.len() > 2);
}

const BOARD: &str = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- out -- R2 -- GND\n";

#[test]
fn texts_and_labels_are_on_the_silkscreen() {
    let code = format!(
        "{BOARD}board {{\n place R1 at 10, 10\n place R2 at 20, 10 on bottom\n \
         text \"v1.2\" at 15, 3 on bottom rotated 90 size 1.5\n label R1 at 0, -2.5 size 0.8\n label R2 off\n}}\n"
    );
    let lowered = made(&code);
    assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
    let board = lowered.board.unwrap();
    let text = &board.texts[0];
    assert_eq!((text.at, text.rotation, text.size, text.layer), ([15.0, 3.0], 90.0, 1.5, Layer::Bcu));
    let label = |name: &str| board.label(board.footprint_by_reference(name).unwrap());
    assert_eq!(label("R1").map(|label| (label.at, label.size)), Some(([10.0, 7.5], 0.8)));
    assert_eq!(label("R2"), None);
    let file = cw_pcb::write_board(&board);
    assert_eq!(cw_pcb::load(&file).unwrap().texts, board.texts);
}

#[test]
fn a_net_that_is_off_is_left_alone() {
    let code = |more: &str| {
        format!("{BOARD}board {{\n place R1 at 10, 10\n place R2 at 20, 10\n route all 0.2mm\n{more}}}\n")
    };
    let all = made(&code("")).board.unwrap();
    assert!(!all.segments.is_empty() && cw_pcb::ratsnest(&all).is_empty());
    let lowered = made(&code(" route out off\n"));
    assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
    let board = lowered.board.unwrap();
    assert!(board.segments.is_empty());
    assert_eq!(cw_pcb::ratsnest(&board).len(), 1);
    let half = made(&code(" route out off\n track R1.2 to 15, 6\n"));
    assert_eq!(half.board.unwrap().segments.len(), 1);
    assert_eq!(half.hand.segments.len(), 1);
}

/// A via has the usual size, or the one that is written with it.
#[test]
fn a_via_can_have_a_size_of_its_own() {
    let board = made(
        "R1 = 1k\nR1.1 -- GND\nboard {\n    size 30mm, 20mm\n    place R1 at (10, 10)\n    route all off\n    via GND at 20, 5\n    via GND at 22, 5 1mm 0.5mm\n}\n",
    )
    .board
    .unwrap();
    let own = board.vias.iter().find(|via| via.at[0] == 22.0).expect("the second");
    let usual = board.vias.iter().find(|via| via.at[0] == 20.0).expect("the first");
    assert_eq!((own.size, own.drill), (1.0, 0.5));
    assert!(usual.size < 1.0 && usual.drill < 0.5, "{usual:?}");
}

#[test]
fn an_area_without_copper_is_on_the_layers_it_names() {
    let of = |line: &str| {
        let made = made(&format!("R1 = 1k\nR1.1 -- GND\nboard {{\n    size 30, 20\n    place R1 at 10, 10\n    {line}\n}}\n"));
        (made.board.unwrap().keepouts, made.warnings)
    };
    let (all, none) = (of("keepout 20, 0 to 30, 20").0, of("keepout 20, 0 to 30, 20 on inner3"));
    assert_eq!(all[0].polygon, [[20.0, 0.0], [30.0, 0.0], [30.0, 20.0], [20.0, 20.0]]);
    assert!(all[0].tracks && all[0].vias && all[0].planes && all[0].on(Layer::Bcu));
    assert!(none.0.is_empty() && none.1.iter().any(|warning| warning.message.contains("no layer `inner3`")));
    let some = &of("keepout tracks, planes 20, 0 to 30, 0 to 30, 20 on top").0[0];
    assert!(some.tracks && !some.vias && some.planes && some.on(Layer::Fcu) && !some.on(Layer::Bcu));
    assert_eq!(some.polygon.len(), 3);
    assert!(!cw_lang::parse("board { keepout parts 0, 0 to 5, 5 }").1.is_empty());
}

/// A circuit takes its areas with it, also to the other side.
#[test]
fn an_area_goes_along_with_its_circuit() {
    let made = made(
        "circuit front {\n    R1 = 1k\n    R1.1 -- GND\n    board {\n        place R1 at 2, 2\n        keepout 4, 0 to 6, 3 on top\n    }\n}\n\
         A1 = front\nboard {\n    size 50, 50\n    place A1 at 20, 20 rotated 90 on bottom\n}\n",
    );
    let areas = made.board.unwrap().keepouts;
    assert_eq!((areas.len(), areas[0].polygon.len(), &areas[0].layers[..]), (1, 4, &[Layer::Bcu][..]));
    assert!(areas[0].polygon.iter().all(|at| (at[0] - 20.0).hypot(at[1] - 20.0) < 7.0), "{areas:?}");
}

#[test]
fn a_part_that_is_not_fitted_has_its_place_only() {
    let made = made("VCC = 5V\nR1, R2 = 1k\nR3 = 1k fitted=no\nVCC -- R1 -- out -- (R2, R3) -- GND\nboard {\n    place R3 at 5, 5\n}\n");
    assert_eq!(made.board.as_ref().unwrap().unfitted, ["R3"]);
    assert!(cw_doc::serialize(&made.schematic, &made.library).contains("fitted=no"));
    let (document, ..) = cw_lang::parse("R1 = 1k fitted=maybe\n");
    assert!(lower(&document).unwrap_err().message.contains("`fitted=no`"));
}
