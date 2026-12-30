//! What `kicad::write` makes is a KiCad project whose schematic and board
//! agree, and which becomes the same design when it is imported again.
//! Without `kicad-cli` these tests return early.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use cw_build::{Design, kicad};
use serde_json::Value;

fn example(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name).join("main.ecl")
}

fn exported(entry: &Path, dir: &Path, name: &str) -> Design {
    let design = Design::open(entry);
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    let files = kicad::write(lowered, dir, name, false).unwrap();
    assert_eq!(files[0], dir.join(format!("{name}.kicad_pro")));
    design
}

/// A report of KiCad's checks; `None` without KiCad.
fn report(kind: [&str; 2], file: &Path, more: &[&str]) -> Option<Value> {
    let out = file.with_extension(format!("{}.json", kind[1]));
    let mut told = String::new();
    // Several at once may be in each other's way as they start.
    for _ in 0..3 {
        let run = Command::new("kicad-cli")
            .args(kind)
            .args(["--format", "json", "--severity-all"])
            .args(more)
            .arg("--output")
            .arg(&out)
            .arg(file)
            .output()
            .ok()?;
        if let Ok(text) = std::fs::read_to_string(&out) {
            return Some(serde_json::from_str(&text).unwrap());
        }
        told = String::from_utf8_lossy(&run.stderr).to_string();
    }
    // What it stumbles over.
    let line = told.split("line ").nth(1).and_then(|rest| rest.split(',').next()?.parse::<usize>().ok());
    let text = std::fs::read_to_string(file).unwrap();
    let lines: Vec<&str> = text.lines().skip(line.unwrap_or(1).saturating_sub(6)).take(8).collect();
    panic!("no report: {told}\n{}", lines.join("\n"))
}

/// The kinds of what KiCad finds, each with its number and the first one.
fn kinds(found: &[Value]) -> BTreeMap<String, (usize, String)> {
    let mut kinds: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for one in found {
        let items: Vec<&str> =
            one["items"].as_array().into_iter().flatten().filter_map(|item| item["description"].as_str()).collect();
        let told = format!("{}: {items:?}", one["description"].as_str().unwrap_or_default());
        kinds.entry(one["type"].as_str().unwrap_or_default().into()).or_insert((0, told)).0 += 1;
    }
    kinds
}

/// KiCad finds the schematic and the board of the project alike, the parts
/// in their libraries, and nothing about nets that is wrong.
fn sound(dir: &Path, name: &str) {
    let board = dir.join(format!("{name}.kicad_pcb"));
    let Some(found) = report(["pcb", "drc"], &board, &["--schematic-parity"]) else {
        return eprintln!("skipped: no kicad-cli");
    };
    let list = |name: &str| found[name].as_array().cloned().unwrap_or_default();
    let parity = kinds(&list("schematic_parity"));
    assert!(parity.is_empty(), "{name}: {parity:#?}");
    let unconnected = kinds(&list("unconnected_items"));
    assert!(unconnected.is_empty(), "{name}: {unconnected:#?}");
    let violations = kinds(&list("violations"));
    println!("{name}: {violations:#?}");
    for wrong in ["shorting_items", "clearance", "track_width", "tracks_crossing", "via_diameter", "annular_width",
        "drill_out_of_range", "lib_footprint_issues", "lib_footprint_mismatch", "invalid_outline"] {
        assert!(!violations.contains_key(wrong), "{name}: {:?}", violations[wrong]);
    }
    let erc = report(["sch", "erc"], &dir.join(format!("{name}.kicad_sch")), &[]).unwrap();
    let found: Vec<Value> = erc["sheets"].as_array().into_iter().flatten()
        .flat_map(|sheet| sheet["violations"].as_array().cloned().unwrap_or_default()).collect();
    let found = kinds(&found);
    println!("{name}: {found:#?}");
    for wrong in ["lib_symbol_issues", "lib_symbol_mismatch", "footprint_link_issues", "multiple_net_names"] {
        assert!(!found.contains_key(wrong), "{name}: {:?}", found[wrong]);
    }
    // Of a chip that makes a supply of its own by a filter this is right, but
    // not of a supply.
    let dead = found.get("power_pin_not_driven");
    assert!(dead.is_none_or(|dead| dead.0 == 1 && !dead.1.contains("#PWR")), "{name}: {dead:?}");
}

/// The nets by their pins.
fn joined(design: &Design) -> BTreeSet<BTreeSet<(String, String)>> {
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    let sheet = cw_build::export::sheet(lowered, "p");
    let nets = cw_build::export::nets(&sheet, &lowered.netlist);
    nets.into_iter().map(|net| net.1.into_iter().collect::<BTreeSet<_>>()).filter(|pins| pins.len() > 1).collect()
}

/// Exports a project, has KiCad check it, and imports it again.
fn there_and_back(name: &str, entry: &Path) {
    if !cw_pcb::library::installed() || !common::kicad() {
        return eprintln!("skipped: no KiCad");
    }
    let dir = common::scratch(&format!("project-{name}"));
    let design = exported(entry, &dir.join("out"), name);
    sound(&dir.join("out"), name);
    let made = cw_build::import::import(&dir.join("out"), &dir.join("back")).unwrap();
    let back = Design::open_unrouted(&made.entry);
    assert_eq!(joined(&design), joined(&back), "{name}: {:?}", made.notes);
    let boards = [&design, &back].map(|design| design.lowered.as_ref().unwrap().board.as_ref().unwrap());
    let found = common::differences(boards[0], boards[1]);
    assert_eq!(boards[0].unfitted, boards[1].unfitted);
    assert_eq!(boards[0].keepouts, boards[1].keepouts);
    assert!(found.is_empty(), "{name}: {found:#?}");
    assert!(made.notes.is_empty(), "{name}: {:#?}", made.notes);
}

#[test]
fn blinker() {
    there_and_back("blinker", &example("blinker"));
}

#[test]
fn sensor() {
    there_and_back("sensor", &example("sensor"));
}

#[test]
fn quad() {
    there_and_back("quad", &example("quad"));
}

#[test]
fn daq() {
    there_and_back("daq", &example("daq"));
}

/// Parts that the design defines, on both sides of the board.
#[test]
fn parts_of_its_own() {
    let dir = common::scratch("project-own");
    let entry = dir.join("main.ecl");
    let code = "VCC = 3.3V\npart sensor { left 1 VDD, 2 GND right 3 OUT, 4 NC }\nU1 = sensor\nR1 = 10k pkg=0603\n\
                C1 = 100nF pkg=0603\nR2 = 22k pkg=0603 fitted=no\nJ1 = connector 3\nVCC -- (U1.VDD, R1.1, C1.1, R2.1, J1.1)\n(U1.GND, C1.2, J1.3) -- GND\n\
                OUT -- (U1.OUT, R1.2, R2.2, J1.2)\nboard \"b\" {\n    size 40, 30\n    hole 3, 3 3.2mm\n    place U1 at 20, 12\n    place R1 at 30, 12 rotated 90\n\
                    place C1 at 20, 22 rotated 30 on bottom\n    place J1 at 8, 12\n    place R2 at 34, 12 rotated 90\n    plane GND\n\
                    keepout 1, 24 to 12, 29\n    keepout tracks, planes 34, 20 to 39, 20 to 39, 28 on top\n    text \"v1\" at 30, 25\n    route all\n    route VCC 0.4mm\n}\n";
    std::fs::write(&entry, code).unwrap();
    there_and_back("code", &entry);
}

#[test]
fn what_was_changed_in_kicad_stays() {
    let dir = common::scratch("project-again");
    let entry = dir.join("main.ecl");
    std::fs::write(&entry, "VCC = 5V\nR1 = 1k\nVCC -- R1 -- GND\n").unwrap();
    let design = exported(&entry, &dir.join("out"), "p");
    let lowered = design.lowered.as_ref().unwrap();
    // As it was, it is only written anew.
    kicad::write(lowered, &dir.join("out"), "p", false).unwrap();
    let sheet = dir.join("out/p.kicad_sch");
    let changed = format!("{}\n", std::fs::read_to_string(&sheet).unwrap());
    std::fs::write(&sheet, &changed).unwrap();
    let error = kicad::write(lowered, &dir.join("out"), "p", false).unwrap_err();
    assert!(error.contains("changed in KiCad"), "{error}");
    assert_eq!(std::fs::read_to_string(&sheet).unwrap(), changed);
    kicad::write(lowered, &dir.join("out"), "p", true).unwrap();
    assert_ne!(std::fs::read_to_string(&sheet).unwrap(), changed);
}
