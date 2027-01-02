//! What names mean, what can be written, and renaming. A `|` in the code is
//! where the cursor is.

use std::path::{Path, PathBuf};

use cw_lsp::{Kind, Place, Project, apply, references, rename};

/// A project's folder, gone when dropped.
struct Files(PathBuf);

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Files {
    /// The files, and where the one `|` in them is.
    fn new(files: &[(&str, &str)]) -> (Self, PathBuf, usize) {
        let dir = std::env::temp_dir().join(format!("cw-lsp-{}", uuid::Uuid::new_v4()));
        let mut cursor = (dir.join("main.ecl"), 0);
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            if let Some(at) = text.find('|') {
                cursor = (path.clone(), at);
            }
            std::fs::write(path, text.replace('|', "")).unwrap();
        }
        (Self(dir), cursor.0, cursor.1)
    }

    fn open(&self) -> Project {
        Project::open(&self.0.join("main.ecl"), &self.0, &|_| None)
    }
}

const NONE: &dyn Fn(&Path) -> Option<String> = &|_| None;

/// The place as `file:line text`.
fn shown(place: &Place) -> String {
    let text = std::fs::read_to_string(&place.path).unwrap();
    let line = text[..place.start].matches('\n').count() + 1;
    let name = place.path.file_name().unwrap().to_str().unwrap();
    format!("{name}:{line} {}", &text[place.start..place.end])
}

fn definition(files: &[(&str, &str)]) -> String {
    let (files, path, at) = Files::new(files);
    let project = files.open();
    let place = project.definition(project.file(&path).unwrap(), at);
    place.map_or("none".into(), |place| shown(&place))
}

fn labels(files: &[(&str, &str)]) -> Vec<String> {
    let (files, path, at) = Files::new(files);
    let project = files.open();
    let text = std::fs::read_to_string(&path).unwrap();
    let (_, found) = project.complete(project.file(&path).unwrap(), &text, at);
    found.into_iter().map(|completion| completion.label).collect()
}

fn hover(files: &[(&str, &str)]) -> String {
    let (files, path, at) = Files::new(files);
    let project = files.open();
    project.hover(project.file(&path).unwrap(), at).map_or("none".into(), |hover| hover.text)
}

/// The texts of all files after a rename, or why there is none.
fn renamed(files: &[(&str, &str)], new: &str) -> Result<Vec<String>, String> {
    let (dir, path, at) = Files::new(files);
    let edits = rename(&dir.0, &path, at, new, NONE)?;
    let text = |name: &str| {
        let path = dir.0.join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        edits.get(&path).map_or(text.clone(), |edits| apply(&text, edits))
    };
    Ok(files.iter().map(|file| text(file.0)).collect())
}

const FILTERS: &str = "circuit lowpass {
    input in
    output out
    param r = 1k
    R1 = r
    C1 = 100nF
    in -- R1 -- out -- C1 -- GND
}
";

// ---------------------------------------------------------------- definitions

#[test]
fn a_name_leads_to_where_it_is_given() {
    let code = "VCC = 5V\nR1 = 10k\nVCC -- R|1 -- out -- C1 -- GND\nC1 = 1uF\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:2 R1");
    let code = "VCC = 5V\nR1 = 10k\nVCC -- R1 -- out -- C1 -- GND\nC1 = 1uF\ntest \"t\" { voltage o|ut > 1V }\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:3 out");
}

#[test]
fn a_path_leads_into_circuits_and_other_files() {
    let main = |cursor: &str| {
        let code = "import \"lib/f.ecl\" as f\nVCC = 5V\nF1 = f.lowpass { in = VCC, r = 2k }\nF1.out -- R9 -- GND\nR9 = 1k\nF1.R1.2 -- x\nboard { place F1.R1 at 1, 2 }\n";
        code.replacen(&cursor.replace('|', ""), cursor, 1)
    };
    let go = |cursor| definition(&[("main.ecl", &main(cursor)), ("lib/f.ecl", FILTERS)]);
    assert_eq!(go("f.low|pass"), "f.ecl:1 lowpass");
    assert_eq!(go("F1.o|ut"), "f.ecl:3 out");
    assert_eq!(go("{ i|n"), "f.ecl:2 in");
    assert_eq!(go("r| = 2k"), "f.ecl:4 r");
    assert_eq!(go("place F1.R|1"), "f.ecl:5 R1");
    assert_eq!(go("F|1.out"), "main.ecl:3 F1");
    assert_eq!(go("= |f.lowpass"), "main.ecl:1 f");
    assert_eq!(go("\"lib/|f.ecl"), "f.ecl:1 ");
}

#[test]
fn names_in_a_circuit_are_its_own() {
    let code = "R1 = 1k\nr = 5\ncircuit a {\n    input in\n    R1 = 2k\n    in -- R|1 -- GND\n}\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:5 R1");
}

#[test]
fn a_pin_leads_to_the_definition_of_its_part() {
    let code = "part amp {\n    left 1 IN, 2 \"IN-\"\n    right 3 OUT\n}\nU1 = amp\nU1.O|UT -- x\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:3 OUT");
    let code = code.replace("O|UT", "3|");
    assert_eq!(definition(&[("main.ecl", &code)]), "main.ecl:3 OUT");
    let code = "D1 = led red\nD1.an|ode -- x\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:1 D1");
}

#[test]
fn a_line_that_is_not_finished_does_not_hide_the_others() {
    let code = "VCC = 5V\nR1 = 10k\nVCC -- R|1 -- GND\nR2 = \nboard {\n  place\n}\nR1.\n";
    assert_eq!(definition(&[("main.ecl", code)]), "main.ecl:2 R1");
}

#[test]
fn uses_are_found_in_every_design_of_the_folder() {
    let one = "import lowpass from \"f.ecl\"\nVCC = 1V\nA = lowpass { in = VCC }\n";
    let two = "import \"f.ecl\" as f\nVCC = 2V\nB = f.lowpass { in = VCC }\n";
    let filters = FILTERS.replacen("lowpass", "low|pass", 1);
    let (dir, path, at) = Files::new(&[("main.ecl", one), ("two.ecl", two), ("f.ecl", &filters)]);
    let found: Vec<String> = references(&dir.0, &path, at, NONE).iter().map(shown).collect();
    assert_eq!(
        found,
        ["f.ecl:1 lowpass", "main.ecl:1 lowpass", "main.ecl:3 lowpass", "two.ecl:3 lowpass"]
    );
}

// ---------------------------------------------------------------- completion

#[test]
fn after_a_dot_come_pins_ports_and_what_a_module_has() {
    let code = "part amp {\n    left 1 IN, 2 \"IN-\"\n    right 3 OUT\n}\nU1 = amp\nU1.|\n";
    assert_eq!(labels(&[("main.ecl", code)]), ["2", "IN", "OUT"]);
    let code = "D1 = led\nD1.a| -- x\n";
    assert_eq!(labels(&[("main.ecl", code)]), ["A", "K"]);
    let code = format!("{FILTERS}F1 = lowpass\nx -- F1.|");
    assert_eq!(labels(&[("main.ecl", &code)]), ["in", "out", "C1", "R1"]);
    let code = "import \"f.ecl\" as f\nF1 = f.|\n";
    assert_eq!(labels(&[("main.ecl", code), ("f.ecl", FILTERS)]), ["lowpass"]);
}

#[test]
fn after_an_equals_sign_come_the_kinds() {
    let code = format!("param pull = 10k\n{FILTERS}F1 = |\n");
    let found = labels(&[("main.ecl", &code)]);
    for wanted in ["lowpass", "pull", "resistor", "led", "connector"] {
        assert!(found.contains(&wanted.to_string()), "{wanted} in {found:?}");
    }
    assert!(!found.contains(&"circuit".into()) && !found.contains(&"res".into()));
    let code = "param pull = 10k\nR1 = resistor p|\n";
    assert_eq!(labels(&[("main.ecl", code)]), ["pull", "fitted", "model", "pkg"]);
}

#[test]
fn in_a_chain_come_the_things_of_its_circuit() {
    let code = "VCC = 5V\nR9 = 1k\ncircuit a {\n    input in\n    R1 = 1k\n    in -- |\n}\n";
    assert_eq!(labels(&[("main.ecl", code)]), ["in", "GND", "R1", "VCC"]);
    let code = "R9 = 1k\nn -- R9 -- GND\nn -- (R9,\n  |\n";
    assert_eq!(labels(&[("main.ecl", code)]), ["GND", "n", "R9"]);
}

#[test]
fn in_the_braces_come_the_ports_not_given_yet() {
    let code = format!("{FILTERS}VCC = 5V\nF1 = lowpass {{ in = VCC, | }}\n");
    assert_eq!(labels(&[("main.ecl", &code)]), ["out", "r"]);
    let code = format!("{FILTERS}VCC = 5V\nF1 = lowpass {{\n    in = |\n}}\n");
    assert!(labels(&[("main.ecl", &code)]).contains(&"VCC".to_string()));
}

#[test]
fn each_block_has_its_own_words() {
    let at = |code: &str| labels(&[("main.ecl", code)]);
    assert_eq!(at("simulate {\n    |\n}\n"), ["ac", "analog", "dc", "op", "tran"]);
    let steps = at("test \"t\" {\n    |\n}\n");
    assert!(["voltage", "temperature", "press", "run"].iter().all(|step| steps.contains(&step.to_string())), "{steps:?}");
    assert!(at("test \"t\" {\n    drive in |\n}\n").contains(&"pwm".to_string()));
    assert_eq!(at("test \"t\" {\n    count in |\n}\n"), ["falling", "rising"]);
    assert_eq!(at("test \"t\" {\n    level in = |\n}\n"), ["high", "low"]);
    assert_eq!(at("test \"t\" {\n    level in = low |\n}\n"), ["for", "within"]);
    assert_eq!(at("VCC = 5V\nR1 = 1k\nsimulate {\n    dc |\n}\n"), ["VCC"]);
    assert!(at("board {\n    |\n}\n").contains(&"place".to_string()));
    assert_eq!(at("board {\n    rules {\n        |\n    }\n}\n"), ["clearance", "track_width", "via"]);
    assert_eq!(at("R1 = 1k\nR2 = 1k\nboard {\n    place R1 at 1, 2\n    place |\n}\n"), ["R2"]);
    assert_eq!(at("R1 = 1k\nboard {\n    place R1 at 1, 2 |\n}\n"), ["on", "rotated"]);
    assert_eq!(at("R1 = 1k\nboard {\n    place R1 at 1, 2 on |\n}\n"), ["bottom", "inner1", "inner2", "top"]);
    assert!(at("circuit a {\n    |\n}\n").contains(&"input".to_string()));
    assert!(at("R1 = 1k\nR1 -- out -- GND\nboard {\n    route |\n}\n").contains(&"all".to_string()));
    let code = format!("{FILTERS}F1 = lowpass\nboard {{\n    place |\n}}\n");
    assert_eq!(at(&code), ["F1.C1", "F1.R1"]);
}

#[test]
fn stackups_and_areas_without_copper_are_offered() {
    let ours = "layers = [\"copper 35um\", \"core 1.5mm 4.5\", \"copper 35um\"]\n";
    let found = labels(&[("main.ecl", "board {\n    stackup |\n}\n"), ("stackups/House-2.toml", ours)]);
    assert!(["house_2", "jlc04161h_7628"].iter().all(|name| found.iter().any(|label| label == name)), "{found:?}");
    let found = labels(&[("main.ecl", "board {\n    keepout |\n}\n")]);
    assert_eq!(found, ["planes", "tracks", "vias"]);
}

#[test]
fn distances_classes_and_areas_are_offered() {
    let at = |line: &str| labels(&[("main.ecl", &format!("board {{\n    {line}|\n}}\n"))]);
    assert!(at("").contains(&"area".to_string()));
    assert_eq!(at("route HV 0.5mm "), ["at", "class", "clearance", "off"]);
    assert_eq!(at("pair P, N 0.2mm "), ["class", "clearance", "gap", "off"]);
    assert!(at("area HV 1, 2 to 9, 9 ").contains(&"clearance".to_string()));
}

#[test]
fn nothing_comes_in_comments_strings_and_numbers() {
    let at = |code: &str| labels(&[("main.ecl", code)]);
    assert_eq!(at("R1 = 1k  # a|\n"), [""; 0]);
    assert_eq!(at("R1 = 1k mpn=\"R|\n"), [""; 0]);
    assert_eq!(at("R1 = 1|\n"), [""; 0]);
    let files = [("main.ecl", "import \"|\n"), ("lib/f.ecl", ""), ("d.lib", ""), ("notes.txt", "")];
    assert_eq!(labels(&files), ["d.lib", "lib/f.ecl"]);
}

// ---------------------------------------------------------------- hover

#[test]
fn a_part_is_told_with_its_nets() {
    let code = "VCC = 5V\n# The upper half.\nR1 = 10k\nR2 = 20k\nVCC -- R|1 -- out -- R2 -- GND\n";
    let text = hover(&[("main.ecl", code)]);
    for wanted in ["R1 = 10k", "Resistor", "1 → `VCC`", "2 → `out`", "The upper half."] {
        assert!(text.contains(wanted), "{wanted} in {text}");
    }
    let text = hover(&[("main.ecl", &code.replace("R|1", "R1").replace("out", "o|ut"))]);
    assert!(text.contains("net") && text.contains("R1.2, R2.1"), "{text}");
}

#[test]
fn a_circuit_is_told_by_its_ports() {
    let code = format!("# Takes the high tones.\n{FILTERS}F1 = low|pass\n");
    let text = hover(&[("main.ecl", &code)]);
    for wanted in ["input in", "output out", "param r = 1k", "Takes the high tones."] {
        assert!(text.contains(wanted), "{wanted} in {text}");
    }
}

#[test]
fn the_words_of_the_language_say_what_they_do() {
    assert!(hover(&[("main.ecl", "R1 = 1k\nboard {\n    pla|ce R1 at 1, 2\n}\n")]).contains("in mm"));
    assert!(hover(&[("main.ecl", "D1 = l|ed red\n")]).contains("kind of part"));
    assert_eq!(hover(&[("main.ecl", "R1 = 1k # pla|ce\n")]), "none");
}

// ---------------------------------------------------------------- rename

#[test]
fn a_rename_reaches_every_file() {
    let main = "import \"f.ecl\" as f\nVCC = 5V\nF1 = f.low|pass { in = VCC }\nF1.out -- R9 -- GND\nR9 = 1k\n";
    let other = "import lowpass from \"f.ecl\"\nVCC = 5V\nX = lowpass { in = VCC }\n";
    let files = [("main.ecl", main), ("f.ecl", FILTERS), ("other.ecl", other)];
    let after = renamed(&files, "rc").unwrap();
    assert!(after[0].contains("F1 = f.rc {") && after[1].contains("circuit rc {"));
    assert_eq!(after[2], "import rc from \"f.ecl\"\nVCC = 5V\nX = rc { in = VCC }\n");
    // From the other end, and a port.
    let filters = FILTERS.replacen("output out", "output o|ut", 1);
    let main = main.replace('|', "");
    let after = renamed(&[("main.ecl", &main), ("f.ecl", &filters)], "smooth").unwrap();
    assert!(after[0].contains("F1.smooth -- R9"));
    assert!(after[1].contains("output smooth") && after[1].contains("-- smooth -- C1"));
}

#[test]
fn a_part_is_renamed_on_the_board_and_in_the_tests() {
    let code = "VCC = 5V\nD|1 = led\nR1 = 1k\nVCC -- R1 -- D1 -- GND\nD1.1 -- x\nx -- R1.2\ntest \"t\" { current D1 < 20mA }\nboard { place D1 at 1, 2 }\n";
    let after = renamed(&[("main.ecl", code)], "Power").unwrap();
    assert!(!after[0].contains("D1"), "{}", after[0]);
    assert_eq!(after[0].matches("Power").count(), 5);
}

/// An area is no part, so what names it stays as it is.
#[test]
fn a_rename_leaves_an_area_alone() {
    let code = "R|1 = 1k\nR1 -- a -- GND\nboard {\n    place R1 at 1, 2\n    area fine 0, 0 to 9, 9\n    route a 0.2mm at fine\n    route a 0.3mm at R1\n}\n";
    let after = renamed(&[("main.ecl", code)], "R7").unwrap();
    assert!(after[0].contains("0.2mm at fine") && after[0].contains("0.3mm at R7"), "{}", after[0]);
}

#[test]
fn a_name_that_would_change_the_meaning_is_refused() {
    let code = "VCC = 5V\nR1 = 1k\nR2 = 1k\nVCC -- R1 -- a|a -- R2 -- bb -- C1 -- GND\nC1 = 1uF\n";
    let refused = |new: &str| renamed(&[("main.ecl", code)], new).unwrap_err();
    assert!(refused("bb").contains("already"), "it would join the two nets");
    assert!(refused("VCC").contains("already"), "it would short the resistor");
    assert!(refused("C1").contains("already"));
    assert!(refused("a b").contains("not a name") && refused("1a").contains("not a name"));
    assert!(renamed(&[("main.ecl", code)], "cc").is_ok());
    // It is a resistor for its name.
    let code = "V = 5V\nR|1 = 10\nV -- R1 -- GND\n";
    let why = renamed(&[("main.ecl", code)], "Load").unwrap_err();
    assert!(why.contains("Load"), "{why}");
}

#[test]
fn what_the_language_names_stays() {
    let refused = |code: &str| renamed(&[("main.ecl", code)], "x").unwrap_err();
    assert!(refused("R1 = 1k\nR1.1 -- G|ND\n").contains("GND"));
    assert!(refused("D1 = l|ed red\n").contains("language"));
    assert!(refused("part a {\n    pins 1 IN, 2 OUT\n}\nU1 = a\nU1.1| -- y\n").contains("number"));
}

#[test]
fn a_supply_is_one_in_all_the_design() {
    let main = "V|CC = 5V\nF1 = load\nimport load from \"f.ecl\"\n";
    let load = "circuit load {\n    R1 = 1k\n    VCC -- R1 -- GND\n}\n";
    let after = renamed(&[("main.ecl", main), ("f.ecl", load)], "V5").unwrap();
    assert!(after[1].contains("V5 -- R1"));
}

// ---------------------------------------------------------------- outline

#[test]
fn an_outline_has_the_parts_under_their_circuits() {
    let code = format!("{FILTERS}VCC = 5V\nF1 = lowpass {{ in = VCC }}\ntest \"t\" {{ voltage F1.out > 1V }}\n");
    let (files, _, _) = Files::new(&[("main.ecl", &code)]);
    let outline = files.open().outline(0);
    let names: Vec<&str> = outline.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["lowpass", "VCC", "F1", "test \"t\""]);
    assert_eq!(outline[0].kind, Some(Kind::Circuit));
    let names: Vec<&str> = outline[0].children.iter().map(|entry| entry.name.as_str()).collect();
    assert_eq!(names, ["in", "out", "r", "R1", "C1"]);
}

#[test]
fn every_name_in_the_examples_is_known() {
    let mut examples = vec!["blinker", "sensor"];
    // Its parts are from KiCad's libraries.
    if cw_kicad::installed::symbol("MCU_RaspberryPi:RP2354A").is_ok() {
        examples.extend(["daq", "quad"]);
    }
    for example in examples {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(example);
        let project = Project::open(&dir.join("main.ecl"), &dir, NONE);
        for (file, text) in project.files.texts.iter().enumerate() {
            if project.files.files[file].extension().is_none_or(|e| e != "ecl") {
                continue;
            }
            // Every connection is of names only.
            let mut at = 0;
            for line in text.split_inclusive('\n') {
                let code = line.split('#').next().unwrap();
                if code.contains("--") {
                    for (start, c) in code.char_indices().filter(|(_, c)| c.is_alphanumeric()) {
                        let known = project.index.at(file as u32, at + start);
                        assert!(known.is_some(), "`{c}` at {start} in {line}");
                    }
                }
                at += line.len();
            }
        }
    }
}

/// What the views show for the cursor: `part`, `part.pin` and `~net`.
fn focus(files: &[(&str, &str)]) -> Vec<String> {
    let (files, path, at) = Files::new(files);
    let project = files.open();
    let (lowered, problems) = cw_doc::lower_project(&project.files);
    let lowered = lowered.unwrap_or_else(|| panic!("{problems:?}"));
    let references: Vec<String> =
        lowered.netlist.symbols.iter().map(cw_thermal::reference_of).collect();
    let found = project.focus(project.file(&path).unwrap(), at, &lowered.meanings, &references);
    let mut all: Vec<String> = found.parts.into_iter().collect();
    all.extend(found.pins.into_iter().map(|(part, pin)| format!("{part}.{pin}")));
    // A net nobody named goes by its number of pins.
    all.extend(found.nets.into_iter().map(|net| {
        let known = lowered.netlist.nets.iter().find(|other| other.name == net).expect("a net");
        match uuid::Uuid::parse_str(&net) {
            Ok(_) => format!("~{}", known.pins.iter().filter(|p| !references.is_empty() && !p.number.is_empty()).count()),
            Err(_) => format!("~{net}"),
        }
    }));
    all
}

#[test]
fn the_cursor_is_on_a_part_a_pin_or_a_net() {
    let at = |code: &str| focus(&[("main.ecl", code)]);
    assert_eq!(at("VCC = 5V\nR|1 = 10k\nD1 = led\nVCC -- R1 -- mid -- D1 -- GND\n"), ["R1"]);
    assert_eq!(at("VCC = 5V\nR1 = 10k\nD1 = led\nVCC -- R1 -- mid -- D|1 -- GND\n"), ["D1"]);
    assert_eq!(at("VCC = 5V\nR1 = 10k\nD1 = led\nVCC -- R1 -- mi|d -- D1 -- GND\n"), ["~mid"]);
    assert_eq!(at("V|CC = 5V\nR1 = 10k\nVCC -- R1 -- GND\n"), ["~VCC"]);
    assert_eq!(at("VCC = 5V\nR1 = 10k\nVCC -- R1.|1\nR1.2 -- GND\n"), ["R1.1"]);
    assert_eq!(at("VCC = 5V\nR1, |R2 = 10k\nVCC -- R1 -- R2 -- GND\n"), ["R2"]);
    // The wire between two parts.
    assert_eq!(at("VCC = 5V\nR1, R2 = 10k\nVCC -- R1 -|- R2 -- GND\n"), ["~2"]);
    assert_eq!(at("VCC = 5V\nR1, R2 = 10k\nVCC -- R1 -- R2 -|- GND\n"), ["~GND"]);
    assert_eq!(at("VCC = 5V # su|pply\nR1 = 10k\nVCC -- R1 -- GND\n"), [""; 0]);
}

const CHIP: &str = "part chip { pins 1 IN, 2 OUT }\n";

#[test]
fn the_cursor_is_on_the_pins_of_a_kind_of_ones_own() {
    let at = |code: &str| focus(&[("main.ecl", &format!("{CHIP}{code}"))]);
    assert_eq!(at("U1, U2 = chip\nU1.O|UT -- U2.IN\nU1.IN -- U2.OUT\n"), ["U1.2"]);
    assert_eq!(at("U1, U2 = ch|ip\nU1.OUT -- U2.IN\nU1.IN -- U2.OUT\n"), ["U1", "U2"]);
}

/// A circuit's code is there once, and its parts as often as it is used.
#[test]
fn the_cursor_in_a_circuit_is_on_all_its_uses() {
    let circuit = "circuit low {\n input a\n output b\n R1 = 1k\n C1 = 1n\n a -- R1 -- b -- C1 -- GND\n}\n";
    let used = "F1 = low { a = VCC }\nF2 = low { a = F1.b }\nF2.b -- R9 -- GND\nR9 = 1k\nVCC = 5V\n";
    let all = |mark: &str, with: &str| {
        let code = format!("{circuit}{used}");
        assert!(code.contains(mark));
        focus(&[("main.ecl", &code.replacen(mark, with, 1))])
    };
    assert_eq!(all(" R1 = 1k", " R|1 = 1k"), ["F1_R1", "F2_R1"]);
    assert_eq!(all("F1 = low", "F|1 = low"), ["F1_C1", "F1_R1"]);
    assert_eq!(all("circuit low", "circuit l|ow"), ["F1_C1", "F1_R1", "F2_C1", "F2_R1"]);
    assert_eq!(all("F2.b --", "F2.|b --"), all("F2.b -- R9", "F2.b -|- R9"));
    assert_eq!(all(" output b", " output |b").len(), 2);
}

// ---------------------------------------------------------------- libraries

/// Whether KiCad's libraries are here, without which there is none to know.
fn libraries() -> bool {
    cw_kicad::installed::symbol("Timer:NE555P").is_ok()
}

#[test]
fn library_parts_are_offered_after_an_equals_sign() {
    if !libraries() {
        return;
    }
    let of = |code: &str| labels(&[("main.ecl", code)]);
    assert_eq!(of("U1 = \"ne555p|")[0], "Timer:NE555P");
    assert_eq!(of("U1 = \"Timer:NE555|\"\nR1 = 1k\n")[0], "Timer:NE555D");
    assert_eq!(of("U1 = \"timer:ne555p|")[0], "Timer:NE555P");
    // What it is, not only what it is called.
    assert!(of("U1 = \"dual timer|").iter().any(|label| label.contains("556")));
    // Without the quotes they come after what the design has.
    let plain = of("U1 = ne555|");
    assert!(plain.contains(&"\"Timer:NE555P\"".to_string()), "{plain:?}");
    assert!(of("U1 = |").iter().all(|label| !label.starts_with('"')), "not all there is");
    assert_eq!(of("part t {\n    symbol \"NE555P|")[0], "Timer:NE555P");
    // Text is no part.
    assert!(of("test \"ne555|").is_empty());
}

#[test]
fn footprints_are_offered_and_those_that_fit_come_first() {
    if !libraries() {
        return;
    }
    let of = |code: &str| labels(&[("main.ecl", code)]);
    assert_eq!(of("U1 = \"Timer:NE555P\" pkg=\"|\"")[0], "Package_DIP:DIP-8_W7.62mm");
    let resistors = of("R1 = resistor 10k pkg=\"|\"");
    assert!(resistors.len() > 10 && resistors.iter().all(|label| label.contains(":R_")), "{resistors:?}");
    assert_eq!(of("part t {\n    pins 1 A, 2 B\n    footprint \"soic-8|")[0], "Package_SO:SOIC-8_3.9x4.9mm_P1.27mm");
}

#[test]
fn the_pins_of_a_library_part_are_known() {
    if !libraries() {
        return;
    }
    let pins = labels(&[("main.ecl", "U1 = \"Timer:NE555P\"\nU1.|")]);
    assert!(pins.contains(&"TRIG".to_string()) && pins.contains(&"VCC".to_string()), "{pins:?}");
    let own = "part timer {\n    symbol \"Timer:NE555P\"\n}\nU1 = timer\nU1.|";
    assert_eq!(labels(&[("main.ecl", own)]), pins);
    let code = "part timer { symbol \"Timer:NE555P\" }\nU1 = timer\nU1.TR|IG -- GND\n";
    assert!(hover(&[("main.ecl", code)]).starts_with("Pin 2 `TRIG` of `U1`"));
    // One of the names of a pin with several, without quotes.
    let pins = labels(&[("main.ecl", "U1 = \"RF_Module:ESP32-WROOM-32E\"\nU1.|")]);
    assert!(pins.contains(&"TXD0".to_string()), "{pins:?}");
}

#[test]
fn a_library_name_tells_what_it_is() {
    if !libraries() {
        return;
    }
    let text = hover(&[("main.ecl", "U1 = \"Timer:NE5|55P\"\n")]);
    for part in ["Timer:NE555P", "555 compatible", "TRIG", "DIP-8_W7.62mm", "](http"] {
        assert!(text.contains(part), "{part} in {text}");
    }
    let text = hover(&[("main.ecl", "R1 = resistor 1k pkg=\"Resistor_SMD:R_06|03_1608Metric\"\n")]);
    assert!(text.contains("2 pads") && text.contains("Resistor SMD 0603"), "{text}");
    assert_eq!(hover(&[("main.ecl", "test \"a:|b\" { }\n")]), "none");
}

#[test]
fn a_new_part_gets_a_free_name_and_a_line_among_the_others() {
    let files = Files::new(&[("main.ecl", "|VCC = 5V\nR1 = 1k  # one\nU1 = \"Timer:NE555P\"\n\nVCC -- R1 -- GND\n")]);
    let project = files.0.open();
    assert_eq!(project.free_name("U"), "U2");
    assert_eq!(project.free_name("R"), "R2");
    assert_eq!(project.free_name("SW"), "SW1");
    let text = std::fs::read_to_string(&files.1).unwrap();
    assert_eq!(&text[project.room_for_part(0)..], "\nVCC -- R1 -- GND\n");
    // Without parts it is before what connects them, or at the end.
    let files = Files::new(&[("main.ecl", "|VCC = 5V")]);
    assert_eq!(files.0.open().room_for_part(0), 8);
}

#[test]
fn the_sizes_of_a_board_are_offered() {
    let of = |code: &str| labels(&[("main.ecl", code)]);
    let words = of("board {\n    |\n}");
    for word in ["size", "format", "outline", "hole", "holes"] {
        assert!(words.contains(&word.to_string()), "{word} in {words:?}");
    }
    assert!(of("board {\n    format din|\n}").contains(&"din_4".to_string()));
    assert!(of("board {\n    holes |\n}").contains(&"m3".to_string()));
}

#[test]
fn names_in_tracks_and_widths_are_names() {
    let code = "VCC = 5V\nR|1, R2 = 1k\nVCC -- R1 -- mid -- R2 -- GND\nboard {\n    track R1.2 to 5, 5 to R2.1\n    route R1 0.5mm\n    route all, mid 0.2mm at R1, R2\n    track mid 1, 2 to 3, 4\n    via mid at 3, 4\n}\n";
    let after = renamed(&[("main.ecl", code)], "R7").unwrap();
    assert!(!after[0].contains("R1") && after[0].matches("R7").count() == 5, "{}", after[0]);
    let code = code.replace("R|1", "R1").replacen("mid", "mi|d", 1);
    let after = renamed(&[("main.ecl", &code)], "tap").unwrap();
    assert_eq!(after[0].matches("tap").count(), 4, "{}", after[0]);

    let of = |line: &str| labels(&[("main.ecl", &format!("R1 = 1k\nboard {{\n    {line}|\n}}"))]);
    let has = |line: &str, word: &str| assert!(of(line).contains(&word.to_string()), "{line}: {:?}", of(line));
    has("", "track");
    has("track ", "R1");
    has("track R1.1 to ", "R1");
    has("track R1.1 to 5, 5 ", "to");
    has("track R1.1 to 5, 5 on ", "bottom");
    has("route all 0.2mm ", "at");
    has("route all 0.2mm at ", "R1");
    has("route ", "power");
    has("layers ", "auto");
}

#[test]
fn a_circuit_has_a_board_of_its_own() {
    let code = "VCC = 5V\nR1 = 1k\ncircuit f {\n    input in\n    R1, C1 = 2k\n    in -- R1 -- mid -- C1 -- GND\n    \
                board {\n        place R1 at 0, 0\n        place C1 at 3, 0\n    }\n}\nF1, F2 = f { in = VCC }\n\
                board {\n    place F1 at 1, 1\n    place R1 at 5, 5\n}\n";
    let at = |from: &str, to: &str| code.replacen(from, to, 1);
    let go = |code: String| definition(&[("main.ecl", &code)]);
    assert_eq!(go(at("place C1", "place C|1")), "main.ecl:5 C1");
    assert_eq!(go(at("place F1", "place F|1")), "main.ecl:12 F1");
    // Without a place are F2, and what is in it.
    let offered = |code: String| labels(&[("main.ecl", &code)]);
    assert_eq!(offered(at("place R1 at 5, 5", "place |")), ["F2", "F2.C1", "F2.R1", "R1"]);
    assert_eq!(offered(at("place C1 at 3, 0", "place |")), ["C1"]);
}

/// What stands there for a moment while someone types is no reason to end.
#[test]
fn slips_of_the_keyboard_do_no_harm() {
    for code in [
        "J1 = J1.1 -- sensor\n",
        "A = B.1\nB = A.1\nA.2 -- GND\n",
        "éC16 = 10nF\nµ = 1k\n",
        "R1 = 1k\nboard {\n    size -6, 56 at 2, 2\n    place R1 at 5, 5\n}\n",
        "R1 = 1k\nboard {\n    size 0, 0\n}\n",
    ] {
        let code = code.to_string();
        let path = Path::new("/nowhere/main.ecl");
        let project = Project::open(path, Path::new("/nowhere"), &|asked| (asked == path).then(|| code.clone()));
        assert!(!project.problems().is_empty() || code.contains("éC16"), "{code}");
        for offset in (0..=code.len()).filter(|offset| code.is_char_boundary(*offset)) {
            project.hover(0, offset);
            project.complete(0, &code, offset);
            project.definition(0, offset);
        }
    }
}
