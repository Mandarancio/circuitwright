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
    let ecl1 = serialize(&lowered.schematic);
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
    assert_eq!(serialize(&a.schematic), serialize(&b.schematic));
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