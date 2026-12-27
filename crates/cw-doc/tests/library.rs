//! Parts taken from KiCad's symbol libraries. Nothing here runs where those
//! are not installed.

use std::collections::BTreeSet;

use cw_core::schematic::Item;
use cw_doc::{Lowered, lower, serialize};

fn there() -> bool {
    cw_kicad::installed::symbol("Timer:NE555P").is_ok()
}

fn lowered(code: &str) -> Lowered {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    lower(&document).unwrap_or_else(|error| panic!("{error}\n{code}"))
}

fn error(code: &str) -> (String, String) {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}");
    let error = lower(&document).map(|_| ()).expect_err("an error");
    (code[error.span.start..error.span.end].to_string(), error.message)
}

/// The nets with more than one pin, each as its pins: `U1.8`.
fn nets(lowered: &Lowered) -> BTreeSet<BTreeSet<String>> {
    let netlist = cw_netlist::resolve(&lowered.schematic, &lowered.library);
    let reference = |uuid| {
        let symbol = netlist.symbols.iter().find(|symbol| symbol.uuid == uuid).unwrap();
        let property = symbol.properties.iter().find(|p| p.name == "Reference");
        property.map(|p| p.value.clone()).unwrap_or_default()
    };
    let pins = |net: &cw_netlist::Net| {
        let pins = net.pins.iter().map(|pin| (reference(pin.symbol), &pin.number));
        pins.filter(|pin| !pin.0.is_empty()).map(|(part, pin)| format!("{part}.{pin}")).collect()
    };
    netlist.nets.iter().map(pins).filter(|net: &BTreeSet<String>| net.len() > 1).collect()
}

fn property(lowered: &Lowered, part: &str, name: &str) -> Option<String> {
    lowered.schematic.items.iter().find_map(|item| {
        let Item::Symbol(symbol) = item else { return None };
        let get = |name: &str| symbol.properties.iter().find(|p| p.name == name).map(|p| p.value.clone());
        (get("Reference")? == part).then(|| get(name)).flatten()
    })
}

fn slanted(lowered: &Lowered) -> bool {
    lowered.schematic.items.iter().any(|item| match item {
        Item::Wire(wire) => {
            wire.points.windows(2).any(|p| p[0].x.0 != p[1].x.0 && p[0].y.0 != p[1].y.0)
        }
        _ => false,
    })
}

const TIMER: &str = "\
VCC = 5V
U1 = \"Timer:NE555P\"
R1, R2 = 10k
C1 = 1uF
VCC -- (U1.VCC, U1.RST)
U1.GND -- GND
VCC -- R1 -- U1.DISCH -- R2 -- t -- C1 -- GND
t -- (U1.THRES, U1.TRIG)
U1.OUT -- out
board { place U1 at 10, 10 }
";

#[test]
fn a_library_symbol_is_a_part_with_its_pins_and_its_footprint() {
    if !there() {
        return;
    }
    let sheet = lowered(TIMER);
    let net = |pins: &str| pins.split(' ').map(String::from).collect::<BTreeSet<_>>();
    let nets = nets(&sheet);
    assert!(nets.contains(&net("U1.8 U1.4 R1.1")), "{nets:?}");
    assert!(nets.contains(&net("U1.7 R1.2 R2.1")), "{nets:?}");
    assert!(nets.contains(&net("U1.6 U1.2 R2.2 C1.1")), "{nets:?}");
    assert_eq!(property(&sheet, "U1", "Value").as_deref(), Some("NE555P"));
    assert_eq!(property(&sheet, "U1", "Footprint").as_deref(), Some("Package_DIP:DIP-8_W7.62mm"));
    assert!(!slanted(&sheet), "every wire has found a way");
    let board = sheet.board.as_ref().unwrap();
    assert_eq!(board.footprints[0].pads.len(), 8);
    let own = |id: &str| sheet.library.iter().any(|symbol| symbol.lib_id == id);
    assert!(own("Timer:NE555P"));
}

#[test]
fn a_part_of_ones_own_can_have_a_library_symbol() {
    if !there() {
        return;
    }
    let sheet = lowered(
        "part timer {\n  symbol \"Timer:NE555P\"\n  footprint \"Package_SO:SOIC-8_3.9x4.9mm_P1.27mm\"\n}\n\
         VCC = 5V\nU1 = timer\nU2 = timer pkg=\"Package_DIP:DIP-8_W7.62mm\"\n\
         VCC -- (U1.VCC, U2.VCC)\nGND -- (U1.GND, U2.GND)\n",
    );
    assert_eq!(property(&sheet, "U1", "Value").as_deref(), Some("timer"));
    let footprint = property(&sheet, "U1", "Footprint").unwrap();
    assert!(footprint.starts_with("Package_SO"), "{footprint}");
    assert!(property(&sheet, "U2", "Footprint").unwrap().starts_with("Package_DIP"));
}

/// All sorts of symbols: several units, stacked pins, bars over names, two
/// pins in a chain, and hundreds of pins.
#[test]
fn symbols_of_every_shape_are_drawn_as_the_code_says() {
    if !there() {
        return;
    }
    let sheet = lowered(
        "VCC = 5V\nU1 = \"Amplifier_Operational:LM358\"\nY1 = \"Device:Crystal\" 16MHz\nC1, C2 = 22pF\n\
         VCC -- U1.8\nGND -- U1.4\nin -- U1.3\nU1.1 -- (U1.2, U1.5)\nU1.7 -- U1.6\nin -- C1 -- GND\n\
         in -- Y1 -- b -- C2 -- GND\n",
    );
    let found = nets(&sheet);
    let net = |pins: &str| pins.split(' ').map(String::from).collect::<BTreeSet<_>>();
    assert!(found.contains(&net("U1.1 U1.2 U1.5")), "{found:?}");
    assert!(found.contains(&net("U1.6 U1.7")), "{found:?}");
    assert!(found.contains(&net("Y1.2 C2.1")), "{found:?}");
    assert_eq!(property(&sheet, "Y1", "Value").as_deref(), Some("16MHz"));

    let mcu = lowered(
        "VCC = 3.3V\nU1 = \"MCU_ST_STM32F1:STM32F103C8Tx\"\nVCC -- (U1.VDD, U1.VDDA, U1.VBAT)\n\
         GND -- (U1.VSS, U1.VSSA)\nU1.PA9 -- R1 -- GND\nR1 = 1k\nU1.NRST -- C1 -- GND\nC1 = 100nF\n",
    );
    let found = nets(&mcu);
    assert!(found.iter().any(|net| net.contains("U1.23") && net.contains("U1.47")), "{found:?}");
}

/// Some of each library, in a circuit of its own, must be drawn as the code
/// says: `lower` refuses a sheet that joins other pins.
#[test]
fn any_symbol_can_be_used() {
    if !there() {
        return;
    }
    let mut ids = Vec::new();
    for (_, folder) in cw_kicad::installed::symbol_folders() {
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let path = file.path();
            let library = path.file_stem().unwrap().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let found = cw_kicad::installed::index_symbols(&library, &text);
            let fit = found.into_iter().filter(|s| !s.power && s.pins > 1 && s.pins < 150 && !s.id.contains('"'));
            ids.extend(fit.map(|symbol| symbol.id).step_by(23));
        }
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failures = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(id) = ids.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let Some(pins) = cw_doc::kind_pins(id, None) else {
                        failures.lock().unwrap().push(format!("{id}: no pins"));
                        continue;
                    };
                    let (first, last) = (&pins[0].0, &pins[pins.len() - 1].0);
                    let code = format!(
                        "VCC = 5V\nR1 = 1k\nU1 = \"{id}\"\nVCC -- R1 -- U1.pin{first}\nU1.pin{last} -- GND\n"
                    );
                    let (document, problems, _) = cw_lang::parse(&code);
                    if !problems.is_empty() {
                        failures.lock().unwrap().push(format!("{id}: {problems:?}"));
                    } else if let Err(error) = lower(&document) {
                        // First and last may be stacked, which is a short.
                        if !error.message.contains("shorts") {
                            failures.lock().unwrap().push(format!("{id}: {}", error.message));
                        }
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{} of {}: {:#?}", failures.len(), ids.len(), &failures[..failures.len().min(12)]);
}

#[test]
fn it_is_written_back_by_its_name() {
    if !there() {
        return;
    }
    let sheet = lowered(TIMER);
    let code = serialize(&sheet.schematic, &sheet.library);
    assert!(code.contains("U1 = \"Timer:NE555P\" pkg="), "{code}");
    assert!(!code.contains("part NE555P"), "{code}");
    assert_eq!(nets(&lowered(&code)), nets(&sheet));
}

#[test]
fn mistakes_are_told_where_they_are() {
    if !there() {
        return;
    }
    let (at, message) = error("U1 = \"Timer:NE999\"\n");
    assert_eq!(at, "\"Timer:NE999\"");
    assert!(message.contains("no symbol `NE999`"), "{message}");
    let (_, message) = error("U1 = \"Nowhere:NE555\"\n");
    assert!(message.contains("no symbol library `Nowhere`"), "{message}");
    let (_, message) = error("U1 = \"power:VCC\"\n");
    assert!(message.contains("VCC = 5V"), "{message}");
    let (at, message) = error("part x {\n symbol \"Timer:NE555P\"\n left 1 A\n}\n");
    assert_eq!((at.as_str(), message.contains("its own pins")), ("1 A", true), "{message}");
}

/// The pins between the units of a symbol are inside of the box around it:
/// wires reach them from the gaps.
#[test]
fn wires_reach_the_pins_between_units() {
    if !there() {
        return;
    }
    let dual = lowered(
        "VCC = 5V\nU1 = \"Amplifier_Operational:LM358\"\nR1 = 1k\nR2 = 1k\nVCC -- U1.8\nU1.4 -- GND\n\
         U1.1 -- R1 -- U1.2\nU1.7 -- R2 -- U1.6\nin -- (U1.3, U1.5)\n",
    );
    assert!(!slanted(&dual), "a wire found no way");
    let quad = lowered(
        "VCC = 5V\nU1 = \"Amplifier_Operational:LM324\"\nVCC -- U1.4\nU1.11 -- GND\n\
         U1.1 -- U1.2\nU1.7 -- U1.6\nU1.8 -- U1.9\nU1.14 -- U1.13\nU1.1 -- U1.5\nU1.7 -- U1.10\nU1.8 -- U1.12\n",
    );
    assert!(!slanted(&quad), "a wire found no way");
    assert_eq!(nets(&quad).len(), 4, "{:?}", nets(&quad));
}
