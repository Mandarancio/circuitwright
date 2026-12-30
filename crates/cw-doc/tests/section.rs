//! Parts of the circuit on sheets of their own.

use std::collections::BTreeSet;

use cw_core::schematic::{Item, LabelKind, Schematic};
use cw_doc::{Lowered, Subsheet, draw_section, lower_unrouted};
use cw_lang::ast::Document;

const CODE: &str = "VCC = 5V
circuit lowpass {
    input inp
    output outp
    R1 = 1k
    C1 = 100nF
    inp -- R1 -- outp -- C1 -- GND
}
circuit twice {
    input a
    output b
    F1 = lowpass { inp = a }
    F2 = lowpass { inp = F1.outp }
    F2.outp -- b
}
R9 = 1k
VCC -- R9 -- mid
X1 = twice { a = mid }
X2 = twice { a = X1.b }
R8 = 1k
X2.b -- R8 -- GND
";

fn read(code: &str) -> (Document, Lowered) {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    let lowered = lower_unrouted(&document).unwrap();
    (document, lowered)
}

fn parts(schematic: &Schematic) -> BTreeSet<String> {
    let symbols = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => symbol.properties.iter().find(|p| p.name == "Reference"),
        _ => None,
    });
    symbols.map(|p| p.value.clone()).filter(|name| !name.starts_with('#')).collect()
}

#[test]
fn the_circuits_in_use_are_under_their_file() {
    let (_, lowered) = read(CODE);
    let found: Vec<(usize, &str, usize)> =
        lowered.sections.iter().map(|s| (s.depth, s.name.as_str(), s.parts.len())).collect();
    let twice = |name| [(1, name, 4), (2, "F1 (lowpass)", 2), (2, "F2 (lowpass)", 2)];
    let mut wanted = vec![(0, "", 10)];
    wanted.extend(twice("X1 (twice)"));
    wanted.extend(twice("X2 (twice)"));
    assert_eq!(found, wanted);
    assert_eq!(lowered.sections[2].part, Subsheet::Use("X1_F1_".into()));
}

/// A net's name, if it matters, and its pins.
type Joined = (Option<String>, BTreeSet<(String, String)>);

/// Every sheet joins its pins as the whole circuit does, and has no others.
fn agrees(document: &Document, lowered: &Lowered) {
    let library = &lowered.library;
    let whole = cw_netlist::resolve(&lowered.schematic, library);
    let nets = |schematic: &Schematic, netlist: &cw_netlist::Netlist, named: bool| {
        let name = |uuid| {
            schematic.items.iter().find_map(|item| match item {
                Item::Symbol(symbol) if symbol.uuid == uuid => {
                    symbol.properties.iter().find(|p| p.name == "Reference").map(|p| p.value.clone())
                }
                _ => None,
            })
        };
        let pins = |net: &cw_netlist::Net| {
            let pins = net.pins.iter().map(|pin| (name(pin.symbol).unwrap(), pin.number.clone()));
            pins.filter(|pin| !pin.0.starts_with('#')).collect::<BTreeSet<_>>()
        };
        let nets = netlist.nets.iter().map(|net| (named.then(|| net.name.clone()), pins(net)));
        nets.collect::<Vec<_>>()
    };
    let all = nets(&lowered.schematic, &whole, true);
    for section in &lowered.sections {
        let sheet = draw_section(document, &section.part, &section.parts, &whole).unwrap();
        assert_eq!(parts(&sheet.schematic), section.parts.iter().cloned().collect(), "{section:?}");
        let here = |pins: &BTreeSet<(String, String)>| -> BTreeSet<_> {
            pins.iter().filter(|pin| section.parts.contains(&pin.0)).cloned().collect()
        };
        let mut wanted: Vec<_> = all.iter().map(|(name, pins)| (name.clone(), here(pins))).collect();
        wanted.retain(|net| !net.1.is_empty());
        // Drawn anew, from the sheet alone.
        let drawn = cw_netlist::resolve(&sheet.schematic, library);
        let groups = |nets: Vec<Joined>| {
            let mut pins: Vec<_> = nets.into_iter().map(|net| net.1).filter(|pins| !pins.is_empty()).collect();
            pins.sort();
            pins
        };
        assert_eq!(groups(nets(&sheet.schematic, &drawn, false)), groups(wanted.clone()), "{}", section.name);
        for (name, pins) in nets(&sheet.schematic, &sheet.netlist, true) {
            assert!(pins.is_empty() || wanted.contains(&(name, pins)), "{}", section.name);
        }
    }
}

#[test]
fn a_sheet_joins_its_pins_as_the_whole_does() {
    let (document, lowered) = read(CODE);
    agrees(&document, &lowered);
}

#[test]
fn a_net_that_goes_on_elsewhere_says_where() {
    let (document, lowered) = read("VCC = 5V\ncircuit c {\n    input a\n    R1 = 1k\n    a -- R1 -- GND\n}\nR2 = 1k\nX1 = c\nVCC -- R2 -- X1.a\n");
    let whole = cw_netlist::resolve(&lowered.schematic, &lowered.library);
    let sheet = draw_section(&document, &cw_doc::Subsheet::Use("X1_".into()), &["X1_R1".into()], &whole).unwrap();
    let labels: Vec<&str> = sheet.schematic.items.iter().filter_map(|item| match item {
        Item::Label(label) if label.kind != LabelKind::Power => Some(label.text.as_str()),
        _ => None,
    }).collect();
    assert!(!labels.is_empty(), "{:?}", whole.nets);
    // Only the supplies it uses.
    let supplies = sheet.schematic.items.iter().filter(|item| {
        matches!(item, Item::Label(label) if label.kind == LabelKind::Power)
    });
    assert_eq!(supplies.count(), 1);
}

/// One with several files, in which circuits of a file are used in another.
#[test]
fn the_files_of_an_instrument_have_their_own_sheets() {
    if cw_kicad::installed::symbol("Timer:NE555P").is_err() {
        return;
    }
    let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/daq/main.ecl");
    let project = cw_lang::project::resolve(&entry, entry.parent().unwrap());
    let lowered = lower_unrouted(&project.document).unwrap();
    let files: Vec<_> = lowered.sections.iter().filter(|section| section.depth == 0).collect();
    assert!(files.len() >= 4, "{files:?}");
    let count: usize = files.iter().map(|file| file.parts.len()).sum();
    assert_eq!(count, parts(&lowered.schematic).len());
    agrees(&project.document, &lowered);
}
