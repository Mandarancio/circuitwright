//! KiCad reads what `build` writes, and finds the same nets in it. Without
//! `kicad-cli` these tests return early.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

use cw_build::Design;
use cw_build::export::{self, Extras};
use cw_netlist::parity::{KiCadNet, ParityError, kicad_netlist, parse_nets};

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("kicad-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Builds the project of `entry` and compares its nets with KiCad's.
fn agrees(name: &str, entry: &Path) {
    let design = Design::open_unrouted(entry);
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    let dir = scratch(&format!("{name}-out"));
    export::build(lowered, &dir, name, Extras::default()).unwrap();
    let theirs = match kicad_netlist(&dir.join(format!("{name}.kicad_sch"))) {
        Ok(nets) => nets,
        Err(ParityError::MissingBinary(_)) => return eprintln!("skipped: no kicad-cli"),
        Err(error) => panic!("{name}: KiCad does not read the sheet: {error:?}"),
    };
    let ours = parse_nets(&std::fs::read_to_string(dir.join(format!("{name}.net"))).unwrap());
    // KiCad puts the sheet's path before a local name.
    let plain = |nets: Vec<KiCadNet>| -> BTreeSet<(String, BTreeSet<(String, String)>)> {
        nets.into_iter()
            .map(|net| (net.name.trim_start_matches('/').to_string(), net.pins))
            .collect()
    };
    assert_eq!(plain(ours.unwrap()), plain(theirs), "{name}");
}

fn code_agrees(name: &str, code: &str) {
    let entry = scratch(name).join("main.ecl");
    std::fs::write(&entry, code).unwrap();
    agrees(name, &entry);
}

#[test]
fn kicad_reads_small_designs() {
    code_agrees("bent", "R1 = 1k\nR2 = 1k\na -- R1 -- b -- R2 -- a\n");
    code_agrees("rail", "VCC = 5V\nR1 = 1k\nVCC -- R1 -- GND\n");
    code_agrees("names", "part ne { left 1 A, 2 A, 3 B }\nU1 = ne\nU2 = ne\nU1.1 -- U2.1\nU1.3 -- U2.3\n");
    code_agrees("part", "part ne { left 1 A, 2 B }\nU1 = ne\nU1.A -- out -- U1.B\n");
}

/// Symbols right from KiCad's libraries: with several units, with pins at one
/// point, with bars over names and with pins off the grid.
#[test]
fn kicad_reads_parts_of_its_libraries() {
    if cw_kicad::installed::symbol("Timer:NE555P").is_err() {
        return;
    }
    code_agrees(
        "timer",
        "VCC = 5V\nU1 = \"Timer:NE555P\"\nR1 = 1k\nR2 = 10k\nC1 = 1uF\nVCC -- (U1.VCC, U1.RST)\nU1.GND -- GND\n\
         VCC -- R1 -- U1.DISCH -- R2 -- cap -- C1 -- GND\ncap -- (U1.THRES, U1.TRIG)\nU1.OUT -- out\n",
    );
    code_agrees(
        "units",
        "VCC = 5V\nU1 = \"Amplifier_Operational:LM358\"\nR1 = 1k\nVCC -- U1.8\nU1.4 -- GND\nU1.1 -- U1.2\n\
         in -- U1.3\nU1.7 -- R1 -- U1.6\nU1.5 -- in\n",
    );
    code_agrees(
        "stacked",
        "VCC = 3.3V\nU1 = \"RF_Module:ESP32-WROOM-32E\"\nR1 = 10k\nVCC -- U1.VDD\nU1.GND -- GND\nVCC -- R1 -- U1.EN\n",
    );
}

#[test]
fn kicad_reads_the_examples() {
    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    for name in ["blinker", "sensor"] {
        agrees(name, &examples.join(name).join("main.ecl"));
    }
    // Its parts are from KiCad's libraries.
    if cw_kicad::installed::symbol("MCU_RaspberryPi:RP2354A").is_ok() {
        agrees("daq", &examples.join("daq/main.ecl"));
        agrees("quad", &examples.join("quad/main.ecl"));
    }
}

/// The errors that KiCad's rules find in the schematic of `code`.
fn errors(name: &str, code: &str) -> Option<String> {
    let dir = scratch(name);
    let entry = dir.join("main.ecl");
    std::fs::write(&entry, code).unwrap();
    let design = Design::open_unrouted(&entry);
    export::build(design.lowered.as_ref().unwrap(), &dir, "p", Extras::default()).unwrap();
    let report = dir.join("erc.json");
    let run = Command::new("kicad-cli")
        .args(["sch", "erc", "--format", "json", "--severity-error", "--output"])
        .arg(&report)
        .arg(dir.join("p.kicad_sch"))
        .output();
    let Ok(run) = run else {
        eprintln!("skipped: no kicad-cli");
        return None;
    };
    let told = String::from_utf8_lossy(&run.stderr).to_string();
    Some(std::fs::read_to_string(&report).unwrap_or_else(|_| panic!("no report: {told}")))
}

/// The supplies are driven: no error of KiCad's rules is about power.
#[test]
fn supplies_have_power_flags() {
    let Some(report) = errors("flags", "VCC = 5V\nR1 = 1k\nVCC -- R1 -- GND\n") else { return };
    assert!(!report.contains("power_pin_not_driven"), "{report}");
}

/// A supply that a regulator feeds has one output on it, not two.
#[test]
fn a_regulator_drives_its_supply_alone() {
    if !cw_pcb::library::installed() {
        return eprintln!("skipped: no KiCad");
    }
    let code = "V5 = 5V\nV3 = 3.3V\nU1 = \"Regulator_Linear:AP2112K-3.3\"\nR1 = 1k\nV5 -- (U1.VIN, U1.EN)\nU1.GND -- GND\nU1.VOUT -- V3 -- R1 -- GND\n";
    let Some(report) = errors("regulator", code) else { return };
    for wrong in ["pin_to_pin", "power_pin_not_driven", "duplicate"] {
        assert!(!report.contains(wrong), "{wrong}: {report}");
    }
}
