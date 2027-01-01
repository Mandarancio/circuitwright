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
    let files = kicad::write(lowered, dir, name, &Default::default(), false).unwrap();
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

/// The antenna of a Pico W wants no copper below it, whichever side and way
/// the module lies.
#[test]
fn copper_keeps_off_what_a_footprint_keeps_free() {
    const MODULE: &str = "Module:RaspberryPi_Pico_Common_THT";
    if !cw_pcb::library::footprint(MODULE).is_ok_and(|part| !part.keepouts.is_empty()) {
        eprintln!("skipped: no footprint with an antenna");
        return;
    }
    let dir = common::scratch("bare");
    let entry = dir.join("main.ecl");
    let code = format!(
        "part pico {{\n    left 1 A, 3 GND, 20 B\n    right 40 C, 21 D\n    footprint \"{MODULE}\"\n}}\n\
         U1, U2 = pico\nU1.GND -- GND\nU2.GND -- GND\nU1.A -- a -- U2.B\nU1.C -- c -- U2.D\nU1.D -- d -- U2.C\n\
         board \"p\" {{\n    size 140, 70\n    place U1 at 10, 8\n    place U2 at 70, 30 rotated 90 on bottom\n    \
         plane GND on top\n    plane GND on bottom\n    route all 0.3mm\n}}\n"
    );
    std::fs::write(&entry, code).unwrap();
    let design = exported(&entry, &dir.join("out"), "p");
    let lowered = design.lowered.as_ref().unwrap();
    let board = lowered.board.as_ref().unwrap();
    assert!(cw_pcb::ratsnest(board).is_empty());
    assert_eq!(cw_build::violations(board), Vec::<String>::new());
    // Where we have them is where KiCad's file does.
    let text = std::fs::read_to_string(dir.join("out/p.kicad_pcb")).unwrap();
    let theirs = cw_pcb::load::load(&text).unwrap();
    for part in &board.footprints {
        let other = theirs.footprint_by_reference(&part.reference).unwrap();
        assert!(!part.keepouts.is_empty() && part.keepouts.len() == other.keepouts.len());
        for (ours, theirs) in part.keepouts.iter().zip(&other.keepouts) {
            let (ours, theirs) = (&ours.polygon, &theirs.polygon);
            let same = ours.len() == theirs.len() && ours.iter().zip(theirs).all(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-3);
            assert!(same, "{}: {ours:?} {theirs:?}", part.reference);
            let middle = [0, 1].map(|axis| ours.iter().map(|at| at[axis]).sum::<f64>() / ours.len() as f64);
            assert!(board.plane_at(part.layer, middle).is_none(), "{}", part.reference);
        }
        // Nor does the edge of a plane cut a corner.
        for (area, fill) in part.keepouts.iter().flat_map(|area| board.zones.iter().flat_map(|zone| &zone.fill).map(move |fill| (area, fill))) {
            let sides = fill.iter().zip(fill.iter().cycle().skip(1));
            let least = sides.map(|(from, to)| area.off(*from, *to)).fold(f64::INFINITY, f64::min);
            assert!(least > 0.0, "{}: {least}", part.reference);
        }
    }
    if let Some(found) = report(["pcb", "drc"], &dir.join("out/p.kicad_pcb"), &[]) {
        let found = found["violations"].as_array().unwrap();
        let barred: Vec<&Value> = found.iter().filter(|one| one["type"] == "items_not_allowed").collect();
        assert!(barred.is_empty(), "{barred:#?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn what_was_changed_in_kicad_stays() {
    let dir = common::scratch("project-again");
    let entry = dir.join("main.ecl");
    std::fs::write(&entry, "VCC = 5V\nR1 = 1k\nVCC -- R1 -- GND\n").unwrap();
    let design = exported(&entry, &dir.join("out"), "p");
    let lowered = design.lowered.as_ref().unwrap();
    // As it was, it is only written anew.
    kicad::write(lowered, &dir.join("out"), "p", &Default::default(), false).unwrap();
    let sheet = dir.join("out/p.kicad_sch");
    let changed = format!("{}\n", std::fs::read_to_string(&sheet).unwrap());
    std::fs::write(&sheet, &changed).unwrap();
    let error = kicad::write(lowered, &dir.join("out"), "p", &Default::default(), false).unwrap_err();
    assert!(error.contains("changed in KiCad"), "{error}");
    assert_eq!(std::fs::read_to_string(&sheet).unwrap(), changed);
    kicad::write(lowered, &dir.join("out"), "p", &Default::default(), true).unwrap();
    assert_ne!(std::fs::read_to_string(&sheet).unwrap(), changed);
}

/// Net classes, areas and KiCad's own rules: KiCad finds the board made by
/// them sound, and they are there again after an import.
#[test]
fn rules_and_classes() {
    if !cw_pcb::library::installed() || !common::kicad() {
        return eprintln!("skipped: no KiCad");
    }
    let dir = common::scratch("project-rules");
    let entry = dir.join("main.ecl");
    let code = "R1 = 1k pkg=0603\nR2 = 1k pkg=0603\nR3 = 1k pkg=0603\nJ1 = connector 4\nHV -- (R1.1, R2.1, J1.1)\nLV -- (R1.2, R3.1)\n\
                D_P -- (J1.2, R2.2)\nD_N -- (J1.3, R3.2)\nGND -- J1.4\nboard \"b\" {\n    size 40, 30\n    place R1 at 20, 8\n    place R2 at 20, 16\n\
                place R3 at 30, 16\n    place J1 at 8, 12\n    plane GND\n    area tight 17, 5 to 26, 12 clearance 0.15mm\n\
                route all 0.15mm at tight\n    route HV 0.5mm clearance 0.6mm class \"High V\"\n    pair D_P, D_N 0.25mm gap 0.2mm class USB\n    route all\n}\n";
    std::fs::write(&entry, code).unwrap();
    let rules = "(version 1)\n(rule \"wide\"\n    (condition \"A.NetName == '/LV'\")\n    (constraint track_width (min 0.3mm)))\n(rule \"holes\"\n    (constraint hole_size (min 0.2mm)))\n";
    std::fs::write(dir.join("kicad.kicad_dru"), rules).unwrap();
    std::fs::write(dir.join("kicad.toml"), "[board]\nsilk_overlap = \"ignore\"\n[[excluded]]\ncheck = \"clearance\"\nof = [\"R1\"]\n").unwrap();
    let design = Design::open(&entry);
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    assert!(cw_pcb::ratsnest(lowered.board.as_ref().unwrap()).is_empty());
    assert_eq!(cw_build::violations(lowered.board.as_ref().unwrap()), Vec::<String>::new());
    let carried = cw_build::Carried::of(&dir).unwrap();
    kicad::write(lowered, &dir.join("out"), "p", &carried, false).unwrap();
    let written = std::fs::read_to_string(dir.join("out/p.kicad_dru")).unwrap();
    assert!(written.starts_with("(version 1)\n(rule \"area tight\"") && written.contains("(rule \"wide\""), "{written}");
    sound(&dir.join("out"), "p");

    let made = cw_build::import::import(&dir.join("out"), &dir.join("back")).unwrap();
    let back = Design::open_unrouted(&made.entry);
    let again = back.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", back.problems));
    let named = |lowered: &cw_doc::Lowered| -> BTreeSet<(String, String)> {
        let board = lowered.board.as_ref().unwrap();
        lowered.routing.classes.iter().map(|(net, class)| (board.net_name(*net).to_string(), class.clone())).collect()
    };
    assert!(named(lowered).is_subset(&named(again)), "{:?} {:?}", named(lowered), named(again));
    let boards = [lowered, again].map(|lowered| lowered.board.as_ref().unwrap());
    assert_eq!(boards[0].areas, boards[1].areas);
    assert_eq!(again.routing.asked.pairs.iter().map(|pair| (pair.width, pair.gap)).collect::<Vec<_>>(), [(0.25, 0.2)]);
    // All of it is laid, so the router has nothing to do.
    assert!(again.routing.plan.orders.is_empty() && again.routing.plan.pairs.is_empty());
    let found = common::differences(boards[0], boards[1]);
    assert!(found.is_empty(), "{found:#?}");
    let kept = cw_build::Carried::of(&dir.join("back")).unwrap();
    assert_eq!(kept.settings.board, carried.settings.board);
    assert!(kept.rules.unwrap().contains("(rule \"holes\""));
    let [told] = &made.notes[..] else { panic!("{:#?}", made.notes) };
    assert!(told.contains("a rule of kicad.kicad_dru") && told.contains("hole_size"), "{told}");
}

/// What KiCad finds leads to the code, which can say that it is meant so.
#[test]
fn findings_of_kicad_lead_to_the_code() {
    if !cw_pcb::library::installed() || !common::kicad() {
        return eprintln!("skipped: no KiCad");
    }
    let dir = common::scratch("project-checks");
    let entry = dir.join("main.ecl");
    let run = |second: &str, settings: &str| {
        // Two parts so near that their courtyards overlap.
        let code = format!("VCC = 5V\nR1 = 1k pkg=0603\nR2 = 1k pkg=0603{second}\nVCC -- (R1.1, R2.1)\n(R1.2, R2.2) -- GND\nboard {{\n    size 30, 20\n    place R1 at 10, 10\n    place R2 at 10, 11.2\n    route all\n}}\n");
        std::fs::write(&entry, code).unwrap();
        std::fs::write(dir.join("kicad.toml"), settings).unwrap();
        let design = Design::open(&entry);
        let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
        let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
        let report = cw_build::checks::run(lowered, &texts, "p", &cw_build::Carried::of(&dir).unwrap()).unwrap();
        let found = report.findings.iter().find(|finding| finding.kind == "courtyards_overlap").cloned();
        let lines = found.as_ref().map(|found| found.places.iter().map(|place| design.place(*place).1).collect::<BTreeSet<_>>());
        (report, found, lines)
    };
    let (_, found, lines) = run("", "");
    let mut about = found.unwrap().about;
    about.sort();
    assert_eq!(about, ["R1", "R2"]);
    assert_eq!(lines.unwrap(), BTreeSet::from([2, 3]));
    let (report, found, _) = run("   # allow: courtyards_overlap", "");
    assert!(found.is_none() && report.excluded > 0);
    let (report, found, _) = run("", "[[excluded]]\ncheck = \"courtyards_overlap\"\nof = [\"R2\", \"R1\"]\n");
    assert!(found.is_none() && report.excluded > 0);
    let (_, found, _) = run("", "[board]\ncourtyards_overlap = \"warning\"\n");
    assert_eq!(found.unwrap().severity, cw_lang::Severity::Warning);
}
