//! KiCad projects become code that means the same: the nets, the places of
//! the pads and the copper. Without `kicad-cli` these tests return early.

mod common;

use std::path::Path;

use common::{differences, scratch};
use cw_build::Design;
use cw_build::import::import;

/// Imports a project, and tells what is different on its board.
fn faithful(from: &Path, into: &Path) -> (cw_build::import::Imported, Vec<String>) {
    let made = import(from, into).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
    let design = Design::open_unrouted(&made.entry);
    let board = design.lowered.unwrap_or_else(|| panic!("{:?}", design.problems)).board;
    let theirs = std::fs::read_to_string(from.with_extension("kicad_pcb")).ok();
    let theirs = theirs.map(|text| cw_pcb::load(&text).unwrap()).filter(|board| !board.footprints.is_empty());
    let found = match (theirs, board) {
        (Some(theirs), Some(ours)) => differences(&theirs, &ours),
        (theirs, ours) => {
            assert_eq!(theirs.is_some(), ours.is_some());
            Vec::new()
        }
    };
    (made, found)
}

/// `CW_KICAD_PROJECTS=/a/a.kicad_pro:/b/b.kicad_pro` tries these too.
#[test]
fn projects_named_from_outside() {
    let Ok(projects) = std::env::var("CW_KICAD_PROJECTS") else { return };
    let dir = scratch("import-outside");
    for (number, project) in projects.split(':').enumerate() {
        let (made, found) = faithful(Path::new(project), &dir.join(number.to_string()));
        println!("{project}: {}\n  {:?}\n  {found:?}", made.told(), made.notes);
    }
}

/// A resistor of two pins at 0, 3.81 and 0, -3.81.
fn resistor(reference: &str, value: &str, at: [f64; 2], id: &str, paths: &[&str], more: &str) -> String {
    let instances: String =
        paths.iter().map(|path| format!("(path \"{path}\" (reference \"{reference}\") (unit 1))")).collect();
    format!(
        "(symbol (lib_id \"Device:R\") (at {} {} 0) (unit 1) (exclude_from_sim no) (in_bom yes) (on_board yes) {more}
            (uuid \"00000000-0000-4000-8000-0000000000{id}\")
            (property \"Reference\" \"{reference}\" (at 0 0 0)) (property \"Value\" \"{value}\" (at 0 0 0))
            (property \"Footprint\" \"Resistor_SMD:R_0603_1608Metric\" (at 0 0 0))
            (pin \"1\") (pin \"2\") (instances (project \"two\" {instances})))",
        at[0], at[1]
    )
}

const SYMBOL: &str = "(lib_symbols (symbol \"Device:R\" (property \"Reference\" \"R\" (at 0 0 0))
    (symbol \"R_1_1\"
        (pin passive line (at 0 3.81 270) (length 1.27) (name \"~\") (number \"1\"))
        (pin passive line (at 0 -3.81 90) (length 1.27) (name \"~\") (number \"2\")))))";

const ROOT: &str = "00000000-0000-4000-8000-000000000001";
const SHEET: &str = "00000000-0000-4000-8000-000000000002";

fn sheet(uuid: &str, inner: &str) -> String {
    format!("(kicad_sch (version 20250114) (generator \"eeschema\") (uuid \"{uuid}\") (paper \"A4\") {SYMBOL} {inner})")
}

fn label(kind: &str, name: &str, at: [f64; 2]) -> String {
    format!("({kind} \"{name}\" (at {} {} 0) (uuid \"{}\"))", at[0], at[1], uuid::Uuid::new_v4())
}

/// A sheet within the first one becomes a file of its own, and what the
/// language has not is told.
#[test]
fn sheets_become_files() {
    if !common::kicad() || !cw_pcb::library::installed() {
        return eprintln!("skipped: no KiCad");
    }
    let dir = scratch("import-sheets");
    let there = dir.join("two");
    std::fs::create_dir(&there).unwrap();
    let root = [
        resistor("R1", "4.7K 1%", [50.8, 50.8], "11", &[&format!("/{ROOT}")], "(dnp no)"),
        label("label", "USB_D+", [50.8, 46.99]),
        label("global_label", "+3V3", [50.8, 54.61]),
        format!(
            "(sheet (at 101.6 50.8) (size 25.4 12.7) (uuid \"{SHEET}\")
                (property \"Sheetname\" \"Front end\" (at 0 0 0)) (property \"Sheetfile\" \"front.kicad_sch\" (at 0 0 0))
                (pin \"IN\" input (at 101.6 55.88 180) (uuid \"00000000-0000-4000-8000-000000000003\"))
                (instances (project \"two\" (path \"/{ROOT}\" (page \"2\")))))"
        ),
        label("label", "USB_D+", [101.6, 55.88]),
    ];
    let inner = [
        resistor("R2", "10k", [50.8, 50.8], "12", &[&format!("/{ROOT}/{SHEET}")], "(dnp yes)"),
        resistor("R3", "10k", [50.8, 58.42], "13", &[&format!("/{ROOT}/{SHEET}")], "(dnp no)"),
        label("hierarchical_label", "IN", [50.8, 46.99]),
        label("global_label", "GND", [50.8, 62.23]),
    ];
    std::fs::write(there.join("two.kicad_pro"), "{}").unwrap();
    std::fs::write(there.join("two.kicad_sch"), sheet(ROOT, &root.concat())).unwrap();
    std::fs::write(there.join("front.kicad_sch"), sheet("00000000-0000-4000-8000-000000000004", &inner.concat())).unwrap();
    let before = std::fs::read(there.join("two.kicad_sch")).unwrap();

    let made = import(&there, &dir.join("made")).unwrap();
    assert_eq!(made.notes, ["Not to be fitted, which the language cannot say: R2"]);
    assert_eq!((made.parts, made.board), (3, false));
    let read = |file: &str| std::fs::read_to_string(dir.join("made").join(file)).unwrap();
    let (main, front) = (read("main.ecl"), read("front_end.ecl"));
    for line in ["import \"front_end.ecl\"", "V3V3 = rail(\"+3V3\", 3.3V)", "R1 = 4.7k note=\"1%\" pkg=0603"] {
        assert!(main.lines().any(|there| there == line), "{line}: {main}");
    }
    assert!(front.contains("R2, R3 = 10k pkg=0603\n") && front.contains("R3.2 -- GND\n"), "{front}");
    assert!(main.contains("USB_DP -- R1.1") && front.contains("USB_DP -- R2.1"), "{main}{front}");
    // Nothing is written to what is read, and nothing is replaced.
    assert_eq!(std::fs::read(there.join("two.kicad_sch")).unwrap(), before);
    assert_eq!(std::fs::read_dir(&there).unwrap().count(), 3);
    assert!(import(&there, &dir.join("made")).unwrap_err().contains("already"));
    assert!(import(&dir.join("none"), &dir.join("other")).is_err() && !dir.join("other").exists());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2, "nothing is left of it");
}
