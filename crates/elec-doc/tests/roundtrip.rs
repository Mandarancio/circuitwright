//! elec-doc: lowering a parsed `.ecl` document into a typed schematic,
//! and serialising that schematic back to `.ecl` text (the round trip).

use elec_doc::{lower, serialize};
use elec_lang::parse;

const SKETCH: &str = r#"
project "sketch" {
    simulate {
        analysis dc
        analysis tran { t0 = 0  t1 = 2m  steps = 1000 }
    }
}

VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402
C1 = cap "100n" ref=C1 pkg=C_0402

VCC -- R1.pin1
R1.pin2 -- C1.pin1 -- R2.pin1
R2.pin2 -- GND

net n1 { R1.pin2  C1.pin1 }
net n2 { R2.pin2 }
"#;

#[test]
fn lower_produces_schematic_with_parts_and_nets() {
    let (doc, diags, _lm) = parse(SKETCH);
    assert!(diags.is_empty(), "sketch parses: {diags:?}");
    let lowered = lower(&doc).expect("lowers");

    let sch = &lowered.schematic;
    // Three resistors + one capacitor + amplifier placed.
    let symbols: Vec<_> = sch
        .items
        .iter()
        .filter_map(|i| match i {
            elec_core::schematic::Item::Symbol(s) => Some(s),
            _ => None,
        })
        .collect();
    assert!(symbols.len() >= 4, "at least 4 symbols placed");

    // The resistor carries its value and footprint as fields.
    let r1 = symbols.iter().find(|s| {
        s.properties
            .iter()
            .any(|p| p.name == "Reference" && p.value == "R1")
    });
    assert!(r1.is_some(), "R1 placed");
    let r1 = r1.unwrap();
    assert!(
        r1.properties
            .iter()
            .any(|p| p.name == "Value" && p.value == "10k"),
        "R1 value field: {:?}",
        r1.properties
    );

    // Net labels present for n1 and n2.
    let labels: Vec<_> = sch
        .items
        .iter()
        .filter_map(|i| match i {
            elec_core::schematic::Item::Label(l) => Some(&l.text),
            _ => None,
        })
        .collect();
    assert!(labels.iter().any(|t| t.as_str() == "n1"), "n1 label");
    assert!(labels.iter().any(|t| t.as_str() == "n2"), "n2 label");
}

#[test]
fn round_trip_is_stable() {
    let (doc, diags, _lm) = parse(SKETCH);
    assert!(diags.is_empty(), "sketch parses: {diags:?}");
    let lowered = lower(&doc).expect("lowers");
    let ecl1 = serialize(&lowered.schematic, &lowered.library);
    let (doc2, diags2, _lm2) = parse(&ecl1);
    assert!(diags2.is_empty(), "serialised sketch parses: {diags2:?}");
    let lowered2 = lower(&doc2).expect("serialised sketch lowers");
    // The round trip is stable at the schematic level: re-lowering the
    // serialised text produces a schematic with the same parts and nets.
    let parts1: Vec<_> = lowered.schematic.items.iter().filter_map(|i| match i {
        elec_core::schematic::Item::Symbol(s) => Some((s.lib_id.clone(),
            s.properties.iter().find(|p| p.name == "Reference").map(|p| p.value.clone()))),
        _ => None,
    }).collect();
    let parts2: Vec<_> = lowered2.schematic.items.iter().filter_map(|i| match i {
        elec_core::schematic::Item::Symbol(s) => Some((s.lib_id.clone(),
            s.properties.iter().find(|p| p.name == "Reference").map(|p| p.value.clone()))),
        _ => None,
    }).collect();
    assert_eq!(parts1, parts2, "parts survive the round trip");
    let nets1: Vec<_> = lowered.schematic.items.iter().filter_map(|i| match i {
        elec_core::schematic::Item::Label(l) => Some(l.text.clone()),
        _ => None,
    }).collect();
    let nets2: Vec<_> = lowered2.schematic.items.iter().filter_map(|i| match i {
        elec_core::schematic::Item::Label(l) => Some(l.text.clone()),
        _ => None,
    }).collect();
    assert_eq!(nets1, nets2, "nets survive the round trip");
}

#[test]
fn lower_is_deterministic() {
    let (doc, diags, _lm) = parse(SKETCH);
    assert!(diags.is_empty(), "sketch parses: {diags:?}");
    let a = lower(&doc).expect("lowers");
    let b = lower(&doc).expect("lowers");
    assert_eq!(serialize(&a.schematic, &a.library), serialize(&b.schematic, &b.library));
}

#[test]
fn kicad_export_writes_readable_file() {
    let (doc, diags, _lm) = parse(SKETCH);
    assert!(diags.is_empty(), "sketch parses: {diags:?}");
    let lowered = lower(&doc).expect("lowers");
    let file = elec_kicad::sch::SchematicFile {
        document: lowered.schematic.clone(),
        lib_symbols: Vec::new(),
        power_references: Vec::new(),
    };
    let text = elec_kicad::sch::write_schematic(&file);
    assert!(text.contains("kicad_sch"), "has kicad_sch header");
    assert!(text.contains("R1"), "contains R1 reference");
}

#[test]
fn board_block_lowers_to_a_typed_board() {
    let sketch = format!("{SKETCH}\n{}\n", r#"
board "demo" {
    stackup 2 {
        layer F.Cu { thickness = 35um }
        layer B.Cu { thickness = 35um }
    }
    rules { clearance 199um  track_width 250um }
    place R1 at (10, 10) on F.Cu rot = 90
    place R2 at (30, 10) on F.Cu rot = 90
    place C1 at (50, 10) on F.Cu rot = 90
    route {
        n1 width = 250um
    }
}
"#);
    let (doc, diags, _lm) = parse(&sketch);
    assert!(diags.is_empty(), "sketch+board parses: {diags:?}");
    let lowered = lower(&doc).expect("lowers with board");
    let board = lowered.board.expect("board block lowers to a board");

    // Net table: index 0 unconnected, then the document's nets.
    assert!(board.nets.iter().any(|n| n.index == 0), "net 0 present");
    let n1 = board.nets.iter().find(|n| n.name == "n1").expect("n1 in table");
    assert!(n1.index > 0, "n1 is a real net");

    // Three placed footprints with the right references.
    assert_eq!(board.footprints.len(), 3, "three footprints placed");
    let refs: Vec<_> = board.footprints.iter().map(|f| f.reference.as_str()).collect();
    assert!(refs.contains(&"R1") && refs.contains(&"R2") && refs.contains(&"C1"),
        "placed references: {refs:?}");

    // R1 sits where the place statement says, rotated 90.
    let r1 = board.footprints.iter().find(|f| f.reference == "R1").unwrap();
    assert!((r1.at[0] - 10.0).abs() < 1e-9 && (r1.at[1] - 10.0).abs() < 1e-9,
        "R1 at (10,10): {:?}", r1.at);
    assert!((r1.rotation - 90.0).abs() < 1e-9, "R1 rotated 90: {}", r1.rotation);

    // Every footprint carries two SMD pads with net references.
    for fp in &board.footprints {
        assert_eq!(fp.pads.len(), 2, "R footprint has 2 pads: {}", fp.reference);
        assert!(fp.pads.iter().all(|p| p.smd), "pads are SMD");
    }

    // The route entry produced a stub track on the named net.
    assert!(!board.segments.is_empty(), "route stub produced");
    let seg = &board.segments[0];
    assert_eq!(seg.net, n1.index, "stub on net n1");
    assert!(seg.width > 0.0, "stub has width");

    // The board passes DRC at 0.2mm rules.
    let drc = elec_pcb::run_drc(&board, 0.2, 0.2);
    let violations: Vec<_> = drc.iter().flat_map(|c| &c.violations).collect();
    assert!(violations.is_empty(), "DRC clean: {violations:?}");
}

#[test]
fn copper_thickness_is_not_the_board_thickness() {
    let (doc, diags, _) = elec_lang::parse(
        "board \"b\" {\n    stackup 2 {\n        layer F.Cu { thickness = 35um }\n    }\n}\n",
    );
    assert!(diags.is_empty(), "{diags:?}");
    let board = elec_doc::lower(&doc).unwrap().board.expect("board");
    assert_eq!(board.thickness, 1.6);
}
