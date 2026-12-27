//! What the code says must be what the sheet and the board show: parts
//! joined where they are joined, and nothing drawn or routed as if it were.

use cw_core::geometry::Point;
use cw_core::schematic::{Item, Label, LabelKind, Schematic, SymbolInstance, Wire};
use cw_doc::Lowered;
use std::collections::BTreeSet;

const FILTER: &str = "VCC = rail(\"VCC\", 5V)
GND = gnd()
R1 = res \"10k\"
R2 = res \"20k\"
C1 = cap \"100n\"
L1 = ind \"10u\"
D1 = led \"red\"
VCC -- R1.pin1
R1.pin2 -- R2.pin1
R1.pin2 -- C1.pin1
R2.pin2 -- GND
C1.pin2 -- GND
VCC -- L1.pin1
L1.pin2 -- D1.pin1
D1.pin2 -- GND
net n1 { R1.pin2 }
";

fn lowered(code: &str) -> Lowered {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    cw_doc::lower(&document).expect("lowers")
}

fn symbols(sheet: &Schematic) -> Vec<&SymbolInstance> {
    let symbols = sheet.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    });
    symbols.collect()
}

fn wires(sheet: &Schematic) -> Vec<&Wire> {
    let wires = sheet.items.iter().filter_map(|item| match item {
        Item::Wire(wire) => Some(wire),
        _ => None,
    });
    wires.collect()
}

fn reference(symbol: &SymbolInstance) -> &str {
    symbol.properties.iter().find(|p| p.name == "Reference").map_or("", |p| &p.value)
}

fn named<'a>(sheet: &'a Schematic, name: &str) -> &'a SymbolInstance {
    symbols(sheet).into_iter().find(|s| reference(s) == name).expect("placed")
}

/// The nets as sets of `R1.1`.
fn nets(sheet: &Schematic) -> BTreeSet<BTreeSet<String>> {
    let library = cw_kicad::seed_symbols::prefixed_symbols();
    let name = |uuid| reference(symbols(sheet).into_iter().find(|s| s.uuid == uuid).unwrap());
    let netlist = cw_netlist::resolve(sheet, &library);
    let pins = |net: &cw_netlist::Net| {
        net.pins.iter().map(|pin| format!("{}.{}", name(pin.symbol), pin.number)).collect()
    };
    netlist.nets.iter().map(pins).filter(|net: &BTreeSet<String>| !net.is_empty()).collect()
}

fn set(pins: &[&str]) -> BTreeSet<String> {
    pins.iter().map(|pin| pin.to_string()).collect()
}

#[test]
fn every_part_kind_connects_where_the_code_says() {
    for kind in ["res", "cap", "ind", "led", "diode"] {
        let sheet = lowered(&format!(
            "R1 = res \"1k\"\nX1 = {kind} \"1\"\nR1.pin2 -- X1.pin1\nX1.pin2 -- R1.pin1\n"
        ))
        .schematic;
        let expected = BTreeSet::from([set(&["R1.2", "X1.1"]), set(&["X1.2", "R1.1"])]);
        assert_eq!(nets(&sheet), expected, "{kind}");
    }
}

#[test]
fn the_nets_are_those_of_the_code() {
    let expected = BTreeSet::from([
        set(&["R1.1", "L1.1"]),
        set(&["R1.2", "R2.1", "C1.1"]),
        set(&["R2.2", "C1.2", "D1.2"]),
        set(&["L1.2", "D1.1"]),
    ]);
    assert_eq!(nets(&lowered(FILTER).schematic), expected);
}

#[test]
fn a_chain_reads_from_its_supply_down_to_ground() {
    let sheet = lowered(FILTER).schematic;
    let at = |name| named(&sheet, name).at.position;
    let rail = |id: &str| {
        symbols(&sheet).into_iter().find(|s| s.lib_id.ends_with(id)).unwrap().at.position
    };
    assert!(rail("PWR_FLAG").y.0 < at("R1").y.0);
    assert!(at("R1").y.0 < at("R2").y.0);
    assert!(at("R2").y.0 < rail("GND").y.0);
    assert_eq!(at("R1").x.0, at("R2").x.0, "in one line");
    assert_eq!(at("R2").y.0, at("C1").y.0, "parallel parts side by side");
}

#[test]
fn wires_run_along_the_sheet_and_around_the_parts() {
    let sheet = lowered(FILTER).schematic;
    for wire in wires(&sheet) {
        for pair in wire.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            assert!(a.x.0 == b.x.0 || a.y.0 == b.y.0, "slanted: {a:?} {b:?}");
            for symbol in symbols(&sheet).iter().filter(|s| !reference(s).is_empty()) {
                let centre = symbol.at.position;
                let within = |from: f64, to: f64, at: f64| from.min(to) < at + 2.0 && from.max(to) > at - 2.0;
                let through = within(a.x.0, b.x.0, centre.x.0) && within(a.y.0, b.y.0, centre.y.0);
                assert!(!through, "a wire runs through {}", reference(symbol));
            }
        }
    }
}

#[test]
fn no_wire_runs_along_or_ends_on_one_of_another_net() {
    let sheet = lowered(FILTER).schematic;
    let library = cw_kicad::seed_symbols::prefixed_symbols();
    let netlist = cw_netlist::resolve(&sheet, &library);
    let net = |wire: &Wire| netlist.nets.iter().position(|n| n.items.contains(&wire.uuid));
    let on = |p: Point, a: Point, b: Point| {
        let within = |v: f64, a: f64, b: f64| v >= a.min(b) - 1e-6 && v <= a.max(b) + 1e-6;
        within(p.x.0, a.x.0, b.x.0) && within(p.y.0, a.y.0, b.y.0)
    };
    for wire in wires(&sheet) {
        for other in wires(&sheet).into_iter().filter(|other| net(other) != net(wire)) {
            for point in &wire.points {
                assert!(!other.points.windows(2).any(|pair| on(*point, pair[0], pair[1])));
            }
        }
    }
}

#[test]
fn a_branch_is_marked_with_a_dot() {
    let sheet = lowered(FILTER).schematic;
    assert!(sheet.items.iter().any(|item| matches!(item, Item::Junction(_))));
}

#[test]
fn a_part_entered_by_its_second_pin_is_turned_over() {
    let sheet = lowered("V = rail(\"V\", 5V)\nR1 = res \"1k\"\nV -- R1.pin2\n").schematic;
    assert!(named(&sheet, "R1").at.mirror.is_some());
    assert_eq!(nets(&sheet), BTreeSet::from([set(&["R1.2"])]));
}

#[test]
fn a_large_circuit_is_laid_out_in_good_time_and_keeps_its_nets() {
    let mut code = String::from("VCC = rail(\"VCC\", 5V)\nGND = gnd()\n");
    let mut expected = BTreeSet::new();
    let (mut top, mut bottom) = (BTreeSet::new(), BTreeSet::new());
    for i in 0..40 {
        let (a, b) = (format!("RA{i}"), format!("CB{i}"));
        code += &format!("{a} = res \"1k\"\n{b} = cap \"1n\"\nVCC -- {a}.pin1\n{a}.pin2 -- {b}.pin1\n{b}.pin2 -- GND\n");
        expected.insert(set(&[&format!("{a}.2"), &format!("{b}.1")]));
        top.insert(format!("{a}.1"));
        bottom.insert(format!("{b}.2"));
    }
    expected.extend([top, bottom]);
    let start = std::time::Instant::now();
    let sheet = lowered(&code).schematic;
    let took = start.elapsed();
    assert_eq!(nets(&sheet), expected);
    let slanted = wires(&sheet).iter().any(|wire| {
        wire.points.windows(2).any(|p| p[0].x.0 != p[1].x.0 && p[0].y.0 != p[1].y.0)
    });
    assert!(!slanted);
    assert!(took.as_millis() < 3000, "{took:?}, unoptimised");
    // Another value moves nothing.
    let again = lowered(&code.replacen("1k", "2k", 1)).schematic;
    assert_eq!(nets(&again), expected);
    let places = |sheet: &Schematic| symbols(sheet).iter().map(|s| s.at).collect::<Vec<_>>();
    assert_eq!(places(&again), places(&sheet));
    println!("laid out 80 parts in {took:?}");
}

#[test]
fn a_track_from_the_code_never_crosses_the_pads_of_another_net() {
    let board = lowered(
        "VCC = rail(\"VCC\", 5V)
GND = gnd()
R1 = res \"10k\"
R2 = res \"20k\"
VCC -- R1.pin1
R1.pin2 -- R2.pin1
R2.pin2 -- GND
net n1 { R1.pin2 }
board \"b\" {
    place R1 at (10, 10) on F.Cu rot = 90
    place R2 at (30, 10) on F.Cu rot = 90
    route { n1 width = 250um }
}
",
    )
    .board
    .expect("a board");
    assert!(!board.segments.is_empty(), "the net is routed");
    let shorts: Vec<_> = cw_pcb::run_drc(&board, 0.1, 0.1)
        .into_iter()
        .flat_map(|check| check.violations)
        .collect();
    assert!(shorts.is_empty(), "{shorts:?}");
    let n1 = board.nets.iter().find(|net| net.name == "n1").unwrap().index;
    assert!(cw_pcb::ratsnest(&board).iter().all(|rat| rat.net != n1), "n1 is complete");
}

/// Wires that are slanted or run through the middle of a part: what is drawn
/// when no way was found.
fn forced(sheet: &Schematic) -> Vec<(Point, Point)> {
    let within = |v: f64, a: f64, b: f64| v >= a.min(b) - 1e-6 && v <= a.max(b) + 1e-6;
    let parts: Vec<Point> = sheet
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Symbol(symbol) if !symbol.lib_id.contains("power:") => Some(symbol.at.position),
            _ => None,
        })
        .collect();
    let wires = wires(sheet);
    let legs = wires.iter().flat_map(|wire| wire.points.windows(2));
    legs.map(|leg| (leg[0], leg[1]))
        .filter(|(a, b)| {
            let slanted = (a.x.0 - b.x.0).abs() > 1e-6 && (a.y.0 - b.y.0).abs() > 1e-6;
            let through = |at: &Point| within(at.x.0, a.x.0, b.x.0) && within(at.y.0, a.y.0, b.y.0);
            slanted || parts.iter().any(through)
        })
        .collect()
}

#[test]
fn a_wire_reaches_both_pins_of_a_connector() {
    let sheet = lowered("J1 = connector\nR1 = 1k\nJ1.1 -- a -- R1 -- GND\nJ1.2 -- GND\n").schematic;
    assert_eq!(forced(&sheet), []);
}

#[test]
fn a_wire_reaches_the_pins_of_every_kind_of_part() {
    let kinds = [("res", 2), ("cap", 2), ("ind", 2), ("led", 2), ("diode", 2), ("npn", 3), ("connector", 2)];
    for (kind, count) in kinds {
        let mut code = format!("VCC = 5V\nX1 = {kind}\n");
        for pin in 1..=count {
            let from = if pin == 1 { "GND" } else { "VCC" };
            code += &format!("R{pin} = 1k\n{from} -- R{pin} -- X1.{pin}\n");
        }
        assert_eq!(forced(&lowered(&code).schematic), [], "{kind}");
    }
}

/// Current runs down the sheet through a diode, as through a resistor.
#[test]
fn a_diode_stands_with_its_anode_towards_the_supply() {
    for kind in ["led", "diode"] {
        let code = format!("VCC = 5V\nR1 = 470\nD1 = {kind}\nVCC -- R1 -- D1 -- GND\n");
        let lowered = lowered(&code);
        let diode = named(&lowered.schematic, "D1");
        let pin = |number| cw_netlist::pin_at(diode, &lowered.library, number).unwrap();
        assert_eq!(pin("1").x, pin("2").x, "{kind} lies");
        assert!(pin("2").y.0 < pin("1").y.0, "{kind} is upside down");
    }
}

#[test]
fn a_connector_is_a_narrow_box_with_all_its_pins_on_one_side() {
    let lowered = lowered("J1 = connector 4\nJ2 = connector\nJ1.1 -- J2.1\n");
    for (name, count) in [("J1", 4), ("J2", 2)] {
        let symbol = named(&lowered.schematic, name);
        let lib = lowered.library.iter().find(|lib| lib.lib_id == symbol.lib_id).unwrap();
        assert_eq!(lib.pins.len(), count);
        assert!(lib.pins.iter().all(|pin| pin.at.position.x == lib.pins[0].at.position.x));
        assert_eq!(lib.graphics.len(), 1 + count, "the box and a contact for each pin");
    }
}

fn labels(sheet: &Schematic) -> Vec<&Label> {
    let labels = sheet.items.iter().filter_map(|item| match item {
        Item::Label(label) => Some(label),
        _ => None,
    });
    labels.collect()
}

/// A chip with a pin on each side for every one of `count` signals.
fn chip(count: usize) -> String {
    let pins = |from: usize, letter: &str| {
        let pins: Vec<String> = (0..count).map(|i| format!("{} {letter}{i}", from + i)).collect();
        pins.join(", ")
    };
    format!("part chip {{ left {} right {} }}\n", pins(1, "A"), pins(1 + count, "B"))
}

#[test]
fn supplies_are_signs_and_not_wires() {
    let sheet = lowered("VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- a -- C1 -- GND\nVCC -- R2 -- C2 -- GND\nC1, C2 = 1uF\n").schematic;
    let signs = labels(&sheet).into_iter().filter(|label| label.kind == LabelKind::Power);
    let signs: Vec<&str> = signs.map(|label| label.text.as_str()).collect();
    for name in ["VCC", "GND"] {
        assert_eq!(signs.iter().filter(|sign| **sign == name).count(), 2, "{signs:?}");
    }
    assert_eq!(nets(&sheet).len(), 4, "of the same name they are one net");
}

#[test]
fn capacitors_between_the_same_supplies_share_a_sign() {
    let mut code = String::from("VCC = 5V\n");
    for i in 1..=5 {
        code += &format!("C{i} = 100nF\nVCC -- C{i} -- GND\n");
    }
    let sheet = lowered(&code).schematic;
    assert_eq!(labels(&sheet).len(), 2);
    let row: BTreeSet<_> = symbols(&sheet)
        .iter()
        .filter(|s| reference(s).starts_with('C'))
        .map(|s| s.at.position.y.0.to_bits())
        .collect();
    assert_eq!(row.len(), 1, "side by side");
}

#[test]
fn a_net_that_goes_far_has_its_name_at_every_end() {
    // Each chip has more to do with the next than there is room for.
    let mut code = chip(12);
    code += "U1, U2, U3, U4, U5, U6 = chip\n";
    for i in 0..12 {
        code += &format!("bus{i} -- (U1.B{i}, U2.A{i}, U3.A{i}, U4.A{i}, U5.A{i}, U6.A{i})\n");
    }
    let sheet = lowered(&code).schematic;
    let named = labels(&sheet).into_iter().filter(|label| label.text == "bus3").count();
    assert!(named >= 2, "{named}");
    let expected: BTreeSet<_> = (0..12)
        .map(|i| {
            let mut pins = set(&[&format!("U1.{}", 13 + i)]);
            pins.extend((2..=6).map(|chip| format!("U{chip}.{}", 1 + i)));
            pins
        })
        .collect();
    let lowered = lowered(&code);
    let found: BTreeSet<BTreeSet<String>> = lowered
        .netlist
        .nets
        .iter()
        .map(|net| {
            let name = |uuid| {
                let symbol = lowered.netlist.symbols.iter().find(|s| s.uuid == uuid);
                reference(symbol.unwrap()).to_string()
            };
            net.pins.iter().map(|pin| format!("{}.{}", name(pin.symbol), pin.number)).collect()
        })
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn small_parts_are_beside_the_pin_they_are_on() {
    let code = chip(4) + "U1, U2 = chip\nR1 = 1k\nC1 = 1nF\nU1.B1 -- R1 -- U2.A1\nU1.A2 -- C1 -- GND\n";
    let lowered = lowered(&code);
    let pin = |part: &str, number: &str| {
        cw_netlist::pin_at(named(&lowered.schematic, part), &lowered.library, number).unwrap()
    };
    let far = |a: Point, b: Point| (a.x.0 - b.x.0).abs() + (a.y.0 - b.y.0).abs();
    assert!(far(pin("U1", "6"), pin("R1", "1")) < 12.0);
    assert!(far(pin("U1", "3"), pin("C1", "1")) < 20.0);
    assert!(pin("C1", "1").y.0 < pin("C1", "2").y.0, "ground is below");
}

/// Nothing is drawn where a name is, nor two names in one place.
#[test]
fn names_do_not_cover_each_other() {
    let mut code = chip(16) + "U1, U2 = chip\n";
    for i in 0..16 {
        code += &format!("signal_{i} -- (U1.B{i}, U2.B{})\n", 15 - i);
    }
    let sheet = lowered(&code).schematic;
    let boxes: Vec<[f64; 4]> = labels(&sheet)
        .iter()
        .filter(|label| [0.0, 180.0].contains(&label.rotation.0))
        .map(|label| {
            let long = label.text.len() as f64 * 0.8;
            let (x, y) = (label.at.x.0, label.at.y.0);
            let left = if label.rotation.0 == 0.0 { x } else { x - long };
            [left, y - 0.9, left + long, y + 0.9]
        })
        .collect();
    for (index, a) in boxes.iter().enumerate() {
        for b in &boxes[index + 1..] {
            assert!(a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1], "{a:?} {b:?}");
        }
    }
}

/// What a regulator puts out is a supply, though the code only names it.
#[test]
fn a_named_net_that_feeds_chips_is_drawn_as_a_supply() {
    if cw_kicad::installed::symbol("Regulator_Linear:AP2112K-3.3").is_err() {
        return;
    }
    let lowered = lowered(
        "VCC = 5V\nU1 = \"Regulator_Linear:AP2112K-3.3\"\nC1, C2, C3 = 1uF\nVCC -- (U1.VIN, U1.EN)\n\
         U1.GND -- GND\nU1.VOUT -- v3 -- (C1, C2, C3) -- GND\n",
    );
    let v3: Vec<_> = labels(&lowered.schematic).into_iter().filter(|l| l.text == "v3").collect();
    assert!(v3.len() >= 2 && v3.iter().all(|label| label.kind == LabelKind::Power), "{v3:?}");
    assert!(lowered.netlist.nets.iter().any(|net| net.name == "v3" && net.pins.len() == 4));
}
