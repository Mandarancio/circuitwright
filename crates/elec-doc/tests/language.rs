//! What `.ecl` code means, read off the nets and the parts it makes.

use elec_core::schematic::{Item, Schematic, SymbolInstance};
use elec_doc::Lowered;
use std::collections::BTreeMap;

fn lower(code: &str) -> Result<Lowered, String> {
    let (document, problems, _) = elec_lang::parse(code);
    if let Some(problem) = problems.first() {
        return Err(problem.message.clone());
    }
    elec_doc::lower(&document).map_err(|error| error.to_string())
}

fn lowered(code: &str) -> Lowered {
    lower(code).unwrap_or_else(|error| panic!("{error}\n{code}"))
}

fn error(code: &str) -> String {
    match lower(code) {
        Ok(_) => panic!("accepted:\n{code}"),
        Err(error) => error,
    }
}

fn field<'a>(symbol: &'a SymbolInstance, name: &str) -> &'a str {
    symbol.properties.iter().find(|p| p.name == name).map_or("", |p| &p.value)
}

fn symbols(sheet: &Schematic) -> impl Iterator<Item = &SymbolInstance> {
    sheet.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    })
}

/// Every part as `R1: R 10k`.
fn parts(code: &str) -> Vec<String> {
    let sheet = lowered(code).schematic;
    let mut parts: Vec<String> = symbols(&sheet)
        .filter(|symbol| !field(symbol, "Reference").is_empty())
        .map(|symbol| {
            let kind = symbol.lib_id.rsplit(':').next().unwrap();
            format!("{}: {kind} {}", field(symbol, "Reference"), field(symbol, "Value"))
        })
        .collect();
    parts.sort();
    parts
}

/// The pins of every net that has any, by the net's name; a net without a
/// name is called after its first pin.
fn nets(code: &str) -> BTreeMap<String, String> {
    let sheet = lowered(code).schematic;
    let library = elec_kicad::seed_symbols::prefixed_symbols();
    let mut nets = BTreeMap::new();
    for net in elec_netlist::resolve(&sheet, &library).nets {
        let mut pins: Vec<String> = net
            .pins
            .iter()
            .filter_map(|pin| {
                let symbol = symbols(&sheet).find(|s| s.uuid == pin.symbol)?;
                let reference = field(symbol, "Reference");
                (!reference.is_empty()).then(|| format!("{reference}.{}", pin.number))
            })
            .collect();
        pins.sort();
        let Some(first) = pins.first() else { continue };
        let unnamed = net.name.len() == 36 && net.name.matches('-').count() == 4;
        let name = if unnamed { format!("({first})") } else { net.name.clone() };
        assert!(nets.insert(name.clone(), pins.join(" ")).is_none(), "two nets named {name}");
    }
    nets
}

fn net_list(code: &str) -> Vec<String> {
    nets(code).into_iter().map(|(name, pins)| format!("{name}: {pins}")).collect()
}

const OLD: &str = "VCC = rail(\"VCC\", 5V)
GND = gnd()
R1 = res \"10k\"
R2 = res \"20k\"
C1 = cap \"100nF\"
VCC -- R1.pin1
R1.pin2 -- R2.pin1
R1.pin2 -- C1.pin1
R2.pin2 -- GND
C1.pin2 -- GND
net out { R1.pin2 }
";

// ------------------------------------------------------------------ parts

#[test]
fn a_part_needs_neither_quotes_nor_a_kind_its_value_tells() {
    let code = "R1 = 10k\nC1 = 100nF\nL1 = 10uH\nCload = 1uF\nR2 = resistor 4k7\nD1 = led red\nD2 = diode\n";
    assert_eq!(
        parts(code),
        [
            "C1: C 100nF",
            "Cload: C 1uF",
            "D1: LED red",
            "D2: D_Schottky ",
            "L1: L 10uH",
            "R1: R 10k",
            "R2: R 4k7",
        ]
    );
}

#[test]
fn several_alike_parts_are_one_line() {
    assert_eq!(parts("R1, R2, R3 = 10k\n"), ["R1: R 10k", "R2: R 10k", "R3: R 10k"]);
}

#[test]
fn a_voltage_makes_a_supply_and_ground_needs_no_line() {
    let old = net_list("VCC = rail(\"VCC\", 5V)\nGND = gnd()\nR1 = res \"1k\"\nVCC -- R1.pin1\nR1.pin2 -- GND\n");
    assert_eq!(net_list("VCC = 5V\nR1 = 1k\nVCC -- R1.1\nR1.2 -- GND\n"), old);
    let sheet = lowered("VCC = 3V3\nR1 = 1k\nVCC -- R1 -- GND\n").schematic;
    let supply = symbols(&sheet).find(|s| s.lib_id.ends_with("PWR_FLAG")).expect("a supply");
    assert_eq!(field(supply, "Voltage"), "3.3");
}

#[test]
fn a_supply_is_found_by_its_name_in_the_code_and_on_the_sheet() {
    let code = "V5 = rail(\"USB\", 5V)\nR1, R2 = 1k\nV5 -- R1 -- GND\nUSB -- R2 -- GND\n";
    assert_eq!(net_list(code), ["GND: R1.2 R2.2", "USB: R1.1 R2.1"]);
}

#[test]
fn what_is_not_a_part_is_said_to_be_none() {
    assert!(error("U1 = opamp 1k\n").contains("unknown part kind `opamp`"));
    let error_of = error("R1 = resistr 1k\n");
    assert!(error_of.contains("did you mean `resistor`"), "{error_of}");
    let error_of = error("R1 = 100nF\n");
    assert!(error_of.contains("R1") && error_of.contains("100nF"), "{error_of}");
    let error_of = error("load = 10\n");
    assert!(error_of.contains("load = resistor 10"), "{error_of}");
    assert!(error("R1 = 1k\nR1 = 2k\n").contains("already"));
}

// ----------------------------------------------------------------- chains

#[test]
fn a_chain_runs_through_two_pin_parts() {
    let code = "VCC = 5V\nR1 = 10k\nR2 = 20k\nC1 = 100nF\nVCC -- R1 -- out -- R2 -- GND\nout -- C1 -- GND\n";
    assert_eq!(net_list(code), net_list(OLD));
    assert_eq!(net_list(code), ["GND: C1.2 R2.2", "VCC: R1.1", "out: C1.1 R1.2 R2.1"]);
}

#[test]
fn parts_in_brackets_are_side_by_side() {
    let code = "VCC = 5V\nR1, R2 = 1k\nC1, C2 = 1uF\nVCC -- R1 -- out -- (R2, C1, C2) -- GND\n";
    assert_eq!(net_list(code), ["GND: C1.2 C2.2 R2.2", "VCC: R1.1", "out: C1.1 C2.1 R1.2 R2.1"]);
    // A branch may be a chain of its own.
    let code = "R1, R2 = 1k\nC1 = 1uF\na -- (R1 -- C1, R2) -- GND\n";
    assert_eq!(net_list(code), ["(C1.1): C1.1 R1.2", "GND: C1.2 R2.2", "a: R1.1 R2.1"]);
}

#[test]
fn a_diode_in_a_chain_conducts_along_it() {
    let code = "VCC = 5V\nR1 = 330\nD1 = led red\nVCC -- R1 -- D1 -- GND\n";
    // Pin 2 is the anode.
    assert_eq!(net_list(code), ["(D1.2): D1.2 R1.2", "GND: D1.1", "VCC: R1.1"]);
}

#[test]
fn pins_are_named_as_people_name_them() {
    let code = "Q1 = npn\nD1 = led\na -- Q1.collector\nb -- Q1.base\nc -- Q1.E\nd -- D1.anode\ne -- D1.k\n";
    assert_eq!(net_list(code), ["a: Q1.1", "b: Q1.2", "c: Q1.3", "d: D1.2", "e: D1.1"]);
}

#[test]
fn a_chain_may_go_on_in_the_next_line() {
    let code = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1\n  -- out   // the middle\n  -- R2 -- GND\n";
    assert_eq!(net_list(code), ["GND: R2.2", "VCC: R1.1", "out: R1.2 R2.1"]);
}

#[test]
fn two_names_are_two_nets() {
    assert_eq!(net_list("R1 = 1k\nR2 = 2k\nR1.1 -- A\nR2.1 -- B\n"), ["A: R1.1", "B: R2.1"]);
}

#[test]
fn a_name_is_one_net_wherever_it_is_used() {
    let code = "R1, R2, R3 = 1k\nR1.1 -- bus\nR2.1 -- bus\nnet bus { R3.1 }\n";
    assert_eq!(net_list(code), ["bus: R1.1 R2.1 R3.1"]);
}

#[test]
fn a_part_of_three_pins_is_not_run_through() {
    let error = error("Q1 = npn\nR1 = 1k\nR1 -- Q1 -- GND\n");
    assert!(error.contains("Q1.B") && error.contains("Q1.C") && error.contains("Q1.E"), "{error}");
}

#[test]
fn an_unknown_pin_names_those_there_are() {
    let error = error("D1 = led\nD1.gate -- GND\n");
    assert!(error.contains("D1.A") && error.contains("D1.K"), "{error}");
}

// ------------------------------------------------------------ sub-circuits

const DIVIDER: &str = "circuit divider {
    input in
    output out
    param top = 10k
    param bottom = 20k
    R1 = top
    R2 = resistor bottom
    in -- R1 -- out -- R2 -- GND
}
";

#[test]
fn every_use_of_a_circuit_has_parts_and_nets_of_its_own() {
    let code = format!("{DIVIDER}VCC = 5V\nU1 = divider {{ in = VCC }}\nU2 = divider {{ in = U1.out, top = 1k }}\n");
    assert_eq!(
        parts(&code),
        ["U1_R1: R 10k", "U1_R2: R 20k", "U2_R1: R 1k", "U2_R2: R 20k"]
    );
    assert_eq!(
        net_list(&code),
        [
            "GND: U1_R2.2 U2_R2.2",
            "U1_out: U1_R1.2 U1_R2.1 U2_R1.1",
            "U2_out: U2_R1.2 U2_R2.1",
            "VCC: U1_R1.1",
        ]
    );
}

#[test]
fn a_port_and_a_part_inside_are_reached_with_a_dot() {
    let code = format!("{DIVIDER}VCC = 5V\nU1 = divider\nC1 = 1uF\nVCC -- U1.in\nU1.out -- C1 -- GND\nprobe -- U1.R2.1\n");
    assert_eq!(net_list(&code), ["GND: C1.2 U1_R2.2", "VCC: U1_R1.1", "probe: C1.1 U1_R1.2 U1_R2.1"]);
}

#[test]
fn circuits_nest() {
    let code = format!(
        "{DIVIDER}circuit pair {{\n input in\n output out\n A = divider {{ in = in }}\n B = divider {{ in = A.out  out = out }}\n}}\nU1 = pair {{ in = x  out = y }}\n"
    );
    let nets = nets(&code);
    assert_eq!(nets["x"], "U1_A_R1.1");
    assert_eq!(nets["y"], "U1_B_R1.2 U1_B_R2.1");
    assert_eq!(nets["U1_A_out"], "U1_A_R1.2 U1_A_R2.1 U1_B_R1.1");
}

#[test]
fn mistakes_with_circuits_are_named() {
    let error_of = error(&format!("{DIVIDER}U1 = divider {{ inn = GND }}\n"));
    assert!(error_of.contains("`inn`") && error_of.contains("did you mean `in`"), "{error_of}");
    assert!(error(&format!("{DIVIDER}U1 = devider {{ in = GND }}\n")).contains("did you mean `divider`"));
    assert!(error("circuit a {\n X = a\n}\nU = a\n").contains("itself"));
}

#[test]
fn a_parameter_is_used_wherever_a_value_is() {
    assert_eq!(parts("param pull = 4k7\nR1, R2 = pull\nR3 = resistor pull\n"), [
        "R1: R 4k7", "R2: R 4k7", "R3: R 4k7"
    ]);
    assert!(error("R1 = resistor pul\nparam pull = 1k\n").contains("did you mean `pull`"));
}

// ------------------------------------------------------------------ board

#[test]
fn a_board_reads_like_a_sentence() {
    let code = format!(
        "{DIVIDER}VCC = 5V\nR1 = 1k\nU1 = divider {{ in = VCC }}\nU1.out -- R1 -- GND\nboard {{\n place R1 at 10mm, 5 on bottom rotated 90\n place U1.R1 at (20, 5)\n route all 0.3mm\n}}\n"
    );
    let board = lowered(&code).board.expect("a board");
    let [r1, inner] = board.footprints.as_slice() else { panic!("{:?}", board.footprints) };
    assert_eq!((r1.at, r1.rotation, r1.layer), ([10.0, 5.0], 90.0, elec_pcb::Layer::Bcu));
    assert_eq!((inner.reference.as_str(), inner.at), ("U1_R1", [20.0, 5.0]));
}

#[test]
fn the_code_written_back_means_the_same() {
    let code = format!("{DIVIDER}VCC = 3V3\nD1 = led red\nU1 = divider {{ in = VCC }}\nU1.out -- D1 -- GND\n");
    let again = elec_doc::serialize(&lowered(&code).schematic);
    assert_eq!(net_list(&again), net_list(&code), "{again}");
    assert_eq!(parts(&again), parts(&code), "{again}");
}

// --------------------------------------------------------------- warnings

fn warnings(code: &str) -> Vec<String> {
    let told = |problem: &elec_lang::Diagnostic| {
        format!("{}: {}", &code[problem.span.start..problem.span.end], problem.message)
    };
    lowered(code).warnings.iter().map(told).collect()
}

#[test]
fn what_is_hardly_meant_is_told() {
    let base = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- out -- R2 -- GND\n";
    assert_eq!(warnings(base), Vec::<String>::new());
    let told = |code: &str| {
        let warnings = warnings(&format!("{base}{code}"));
        let [warning] = warnings.as_slice() else { panic!("{warnings:?}") };
        warning.clone()
    };
    assert_eq!(
        told("C1 = 1uF\notu -- C1 -- GND\n"),
        "otu: nothing else is connected to `otu`; did you mean `out`?"
    );
    assert_eq!(told("C1 = 1uF\nout -- C1\n"), "C1: pin 2 of `C1` is connected to nothing");
    assert_eq!(told("C1 = 1uF\nout -- C1 -- out\n"), "C1: both ends of `C1` are on the same net");
    assert_eq!(told("R3 = 1k ref=R9\n"), "ref=R9: a part is called by its name, here `R3`");
    assert_eq!(told("board { place R7 at 1, 2 }\n"), "R7: there is no `R7`; did you mean `R1`?");
    assert_eq!(told("board { route outt 1mm }\n"), "outt: there is no `outt`; did you mean `out`?");
    assert_eq!(told("test \"t\" { value R8 = 1k }\n"), "value R8 = 1k: there is no `R8`; did you mean `R1`?");
    let circuit = "circuit c {\n input in\n R9 = 1k\n in -- R9 -- GND\n}\nU1 = c\n";
    assert_eq!(told(circuit), "U1: the input `in` of `U1` is not connected");
}

#[test]
fn a_short_between_supplies_is_an_error() {
    assert!(error("VCC = 5V\nR1 = 1k\nVCC -- R1.1\nR1.1 -- GND\n").contains("shorts"));
}

/// The pack's symbol has its pins on top of each other. Whatever the reason,
/// a drawing with other nets than the code's must not pass for the circuit.
#[test]
fn a_drawing_that_differs_from_the_code_is_an_error() {
    let code = "VCC = 5V\nX1 = resistor_pack\nR1, R2 = 1k\nVCC -- R1 -- X1.1\nVCC -- R2 -- X1.2\n";
    let (document, problems, _) = elec_lang::parse(code);
    assert!(problems.is_empty());
    let error = elec_doc::lower(&document).expect_err("an error");
    assert!(error.message.contains("X1.1") && error.message.contains("X1.2"), "{error}");
    assert!(code[error.span.start..error.span.end].starts_with("X1"), "{:?}", error.span);
}
