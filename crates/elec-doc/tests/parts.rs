//! Parts that a design defines itself.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use elec_core::schematic::{Item, Schematic};
use elec_doc::{Lowered, lower};

const TIMER: &str = "\
part ne555 {
    left 2 TRIG, 6 THRES,
         5 CONT, 4 RESET
    right 3 OUT, 7 DISCH
    top 8 VCC
    bottom 1 GND
}
";

fn lowered(code: &str) -> Lowered {
    let (document, problems, _) = elec_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    lower(&document).unwrap_or_else(|error| panic!("{error}\n{code}"))
}

fn error(code: &str) -> (String, String) {
    let (document, problems, _) = elec_lang::parse(code);
    let (span, message) = match problems.first() {
        Some(problem) => (problem.span, problem.message.clone()),
        None => {
            let error = lower(&document).map(|_| ()).expect_err("an error");
            (error.span, error.message)
        }
    };
    (code[span.start..span.end].to_string(), message)
}

/// The nets, each as its pins: `U1.8`.
fn nets(lowered: &Lowered) -> BTreeSet<BTreeSet<String>> {
    let netlist = elec_netlist::resolve(&lowered.schematic, &lowered.library);
    let reference = |uuid| {
        let symbol = netlist.symbols.iter().find(|symbol| symbol.uuid == uuid).unwrap();
        let property = symbol.properties.iter().find(|p| p.name == "Reference");
        property.map(|p| p.value.clone()).unwrap_or_default()
    };
    let pins = |net: &elec_netlist::Net| {
        let pins = net.pins.iter().map(|pin| (reference(pin.symbol), &pin.number));
        pins.filter(|pin| !pin.0.is_empty()).map(|(part, pin)| format!("{part}.{pin}")).collect()
    };
    netlist.nets.iter().map(pins).collect()
}

fn net(pins: &str) -> BTreeSet<String> {
    pins.split(' ').map(String::from).collect()
}

/// Whether any wire is slanted, as those are for which no way was found.
fn slanted(sheet: &Schematic) -> bool {
    sheet.items.iter().any(|item| match item {
        Item::Wire(wire) => {
            wire.points.windows(2).any(|p| p[0].x.0 != p[1].x.0 && p[0].y.0 != p[1].y.0)
        }
        _ => false,
    })
}

const BLINKER: &str = "\
VCC = 9V
U1 = ne555
R1 = 10k
R2 = 47k
R3 = 470
C1 = 10uF
C2 = 10nF
D1 = led red
VCC -- (U1.VCC, U1.RESET)
VCC -- R1 -- U1.DISCH -- R2 -- timing -- C1 -- GND
timing -- (U1.TRIG, U1.THRES)
U1.CONT -- C2 -- GND
U1.OUT -- R3 -- D1 -- GND
U1.GND -- GND
";

#[test]
fn a_part_of_ones_own_is_used_like_any_other() {
    let lowered = lowered(&format!("{TIMER}{BLINKER}"));
    assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
    let nets = nets(&lowered);
    assert!(nets.contains(&net("U1.8 U1.4 R1.1")), "{nets:?}");
    assert!(nets.contains(&net("U1.2 U1.6 R2.2 C1.1")), "{nets:?}");
    assert!(nets.contains(&net("U1.7 R1.2 R2.1")), "{nets:?}");
    assert!(!slanted(&lowered.schematic));
}

#[test]
fn a_part_may_be_defined_after_its_use_and_in_a_circuit() {
    let after = lowered(&format!("{BLINKER}{TIMER}"));
    assert_eq!(nets(&after), nets(&lowered(&format!("{TIMER}{BLINKER}"))));
    let inside = "circuit c {\n input in\n part chip { pins 1 A, 2 B, 3 C }\n U1 = chip\n in -- U1.A\n}\n\
                  VCC = 5V\nX = c { in = VCC }\nR1 = 1k\nVCC -- R1 -- X.U1.C\n";
    assert!(nets(&lowered(inside)).contains(&net("X_U1.3 R1.2")));
}

#[test]
fn pins_without_sides_go_around_as_on_a_chip() {
    let code = "part amp { pins 1 OUT, 2 \"IN-\", 3 \"IN+\", 4 VSS, 5 NC, 6 VDD }\nU1 = amp\n";
    let lowered = lowered(code);
    let symbol = lowered.library.iter().find(|lib| lib.lib_id.ends_with(":amp")).expect("a symbol");
    let at = |number: &str| {
        let pin = symbol.pins.iter().find(|pin| pin.number == number).unwrap();
        (pin.at.position.x.0, pin.at.position.y.0)
    };
    assert!(at("1").0 < 0.0 && at("3").0 < 0.0 && at("4").0 > 0.0 && at("6").0 > 0.0);
    assert!(at("1").1 > at("3").1 && at("6").1 > at("4").1);
    assert_eq!(at("1").1, at("6").1);
}

#[test]
fn pins_of_the_same_name_are_reached_together() {
    let code = "part chip { left 1 GND, 2 GND, 3 IN\n right 4 GND }\nU1 = chip\nR1 = 1k\n\
                U1.GND -- GND\nU1.IN -- R1 -- GND\n";
    assert!(nets(&lowered(code)).contains(&net("U1.1 U1.2 U1.4 R1.2")));
}

#[test]
fn a_value_and_properties_go_with_it() {
    let code = "part reg { pins 1 IN, 2 GND, 3 OUT\n footprint \"No_Such:Thing\" }\nU1 = reg \"LM7805\" power=0.5\n";
    let lowered = lowered(code);
    let Item::Symbol(symbol) = &lowered.schematic.items[0] else { panic!() };
    let property = |name: &str| {
        symbol.properties.iter().find(|p| p.name == name).map(|p| p.value.as_str())
    };
    assert_eq!(property("Value"), Some("LM7805"));
    assert_eq!(property("Footprint"), Some("No_Such:Thing"));
    assert_eq!(property("power"), Some("0.5"));
}

#[test]
fn a_connector_has_the_pins_it_is_given() {
    let code = "VCC = 5V\nJ1 = connector 4\nR1, R2 = 1k\nVCC -- J1.1\nJ1.2 -- R1 -- GND\n\
                J1.3 -- R2 -- GND\nJ1.4 -- GND\n";
    let lowered = lowered(code);
    assert!(nets(&lowered).contains(&net("J1.4 R1.2 R2.2")));
    assert!(!slanted(&lowered.schematic));
    let (at, message) = error("J1 = connector 4\nJ1.5 -- GND\n");
    assert!(at == "J1.5" && message.contains("no pin `5`"), "{at}: {message}");
}

#[test]
fn a_resistor_pack_can_be_wired() {
    let code = "VCC = 5V\nX1 = resistor_pack 10k\nVCC -- (X1.1, X1.2)\nX1.8 -- a\nX1.7 -- b\n\
                R1, R2 = 1k\na -- R1 -- GND\nb -- R2 -- GND\n";
    let nets = nets(&lowered(code));
    assert!(nets.contains(&net("X1.8 R1.1")) && nets.contains(&net("X1.7 R2.1")), "{nets:?}");
}

#[test]
fn a_module_gives_its_parts_too() {
    let read = |path: &Path| {
        Some(match path.file_name()?.to_str()? {
            "main.ecl" => "import \"chips.ecl\" as chips\nimport ne555 from \"chips.ecl\"\n\
                           import \"other.ecl\" as other\n\
                           U1 = chips.ne555\nU2 = ne555\nU3 = other.ne555\n\
                           U1.OUT -- U2.TRIG\nU3.B -- U1.TRIG\n"
                .to_string(),
            "chips.ecl" => TIMER.to_string(),
            "other.ecl" => "part ne555 { pins 1 A, 2 B, 3 C }\n".to_string(),
            _ => return None,
        })
    };
    let root = PathBuf::from("/project");
    let project = elec_lang::project::resolve_with(&root.join("main.ecl"), &root, &read);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
    let lowered = lower(&project.document).unwrap_or_else(|error| panic!("{error}"));
    let nets = nets(&lowered);
    assert!(nets.contains(&net("U1.3 U2.2")) && nets.contains(&net("U3.2 U1.2")), "{nets:?}");
}

#[test]
fn mistakes_in_a_part_are_told() {
    let (at, message) = error("part x { left 1 A, 1 B }\nU1 = x\n");
    assert!(at.starts_with('1') && message.contains("pin `1`"), "{at}: {message}");
    let (_, message) = error("part x { }\nU1 = x\n");
    assert!(message.contains("no pins"), "{message}");
    let (_, message) = error("part x { lefft 1 A }\n");
    assert!(message.contains("`left`"), "{message}");
    let (at, message) = error(&format!("{TIMER}U1 = ne55\n"));
    assert!(at == "ne55" && message.contains("ne555"), "{at}: {message}");
    let (at, message) = error(&format!("{TIMER}U1 = ne555\nU1.TRG -- GND\n"));
    assert!(at == "U1.TRG" && message.contains("U1.TRIG"), "{at}: {message}");
}

#[test]
fn an_edited_part_is_drawn_anew() {
    let before = lowered("part x { left 1 A, 2 B\n right 3 C }\nU1 = x\nU1.C -- GND\n");
    let after = lowered("part x { left 1 A\n right 2 B, 3 C }\nU1 = x\nU1.C -- GND\n");
    assert!(nets(&before).contains(&net("U1.3")) && nets(&after).contains(&net("U1.3")));
}

#[test]
fn a_part_survives_being_written_and_read_again() {
    let first = lowered(&format!("{TIMER}{BLINKER}J1 = connector 3\nJ1.3 -- GND\n"));
    let code = elec_doc::serialize(&first.schematic, &first.library);
    assert_eq!(nets(&lowered(&code)), nets(&first), "{code}");
}

#[test]
fn every_pin_has_a_pad_of_its_own_on_the_board() {
    let code = format!("{TIMER}U1 = ne555\nJ1 = connector 5\nU1.OUT -- J1.5\nU1.GND -- J1.1\n\
                        board {{\n place U1 at 20, 20\n place J1 at 40, 20 on bottom\n route all 0.3mm\n}}\n");
    let board = lowered(&code).board.expect("a board");
    assert_eq!(board.footprints.iter().map(|f| f.pads.len()).collect::<Vec<_>>(), [8, 5]);
    let wrong: Vec<_> = elec_pcb::run_drc(&board, 0.1, 0.15).into_iter().flat_map(|c| c.violations).collect();
    assert!(wrong.is_empty(), "{:?}", wrong.iter().map(|w| w.to_string()).collect::<Vec<_>>());
}

#[test]
fn an_unknown_footprint_is_told() {
    let code = "R1 = 1k pkg=\"No_Such:Thing\"\nboard { place R1 at 1, 1 }\n";
    let lowered = lowered(code);
    assert!(lowered.warnings.iter().any(|w| w.message.contains("No_Such:Thing")), "{:?}", lowered.warnings);
    assert_eq!(lowered.board.unwrap().footprints[0].pads.len(), 2);
}

/// Needs KiCad's libraries, as the comparisons with `kicad-cli` do.
#[test]
fn a_footprint_of_kicads_brings_its_own_pads() {
    if elec_pcb::library::pads("Package_DIP:DIP-8_W7.62mm").is_err() {
        return;
    }
    let part = TIMER.replace("}\n", " footprint \"Package_DIP:DIP-8_W7.62mm\"\n}\n");
    let lowered = lowered(&format!("{part}U1 = ne555\nU1.OUT -- a\nboard {{ place U1 at 20, 20 }}\n"));
    assert!(lowered.warnings.iter().all(|w| !w.message.contains("footprint")), "{:?}", lowered.warnings);
    let board = lowered.board.unwrap();
    let footprint = &board.footprints[0];
    assert_eq!(footprint.library_id, "Package_DIP:DIP-8_W7.62mm");
    let pad = |number: &str| footprint.pads.iter().find(|pad| pad.number == number).unwrap();
    assert!((pad("8").at[0] - 7.62).abs() < 1e-6 && pad("8").drill.is_some());
    assert_eq!(pad("8").layers.len(), 2);
    assert_eq!(board.net_name(pad("3").net), "a");
}

#[test]
fn a_footprint_without_a_pad_for_a_pin_is_told() {
    if elec_pcb::library::pads("Package_DIP:DIP-8_W7.62mm").is_err() {
        return;
    }
    let code = "part x { pins 1, 2, 9 EP\n footprint \"Package_DIP:DIP-8_W7.62mm\" }\n\
                U1 = x\nboard { place U1 at 20, 20 }\n";
    let warnings = lowered(code).warnings;
    assert!(warnings.iter().any(|w| w.message.contains("pad") && w.message.contains('9')), "{warnings:?}");
}

#[test]
fn the_sheet_says_what_a_part_is_but_not_its_footprint() {
    let first = lowered("part chip { pins 1 A, 2 B, 3 C }\nU1 = chip pkg=\"Lib:Foot\"\nU1.A -- GND\n");
    let Item::Symbol(symbol) = &first.schematic.items[0] else { panic!() };
    let property = |name: &str| symbol.properties.iter().find(|p| p.name == name).unwrap();
    assert_eq!((property("Value").value.as_str(), property("Value").hidden), ("chip", false));
    assert!(property("Footprint").hidden);
    let code = elec_doc::serialize(&first.schematic, &first.library);
    assert!(code.contains("U1 = chip pkg=\"Lib:Foot\"\n"), "{code}");
}
