//! Projects of several files: what an import brings in, and where a
//! mistake in another file is reported.

use elec_core::schematic::Item;
use elec_lang::project::{ProjectFiles, resolve};
use std::path::PathBuf;

struct Project(PathBuf);

impl Project {
    fn new(files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("elec-modules-{}", uuid::Uuid::new_v4()));
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        Self(dir)
    }

    fn files(&self) -> ProjectFiles {
        resolve(&self.0.join("main.ecl"), &self.0)
    }

    fn parts(&self) -> Vec<String> {
        let files = self.files();
        assert!(files.diagnostics.is_empty(), "{:?}", files.diagnostics);
        let sheet = elec_doc::lower(&files.document).unwrap_or_else(|e| panic!("{e}")).schematic;
        let mut parts: Vec<String> = sheet
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Symbol(symbol) => Some(symbol),
                _ => None,
            })
            .filter_map(|symbol| {
                let field = |name| symbol.properties.iter().find(|p| p.name == name).map(|p| &p.value);
                Some(format!("{} {}", field("Reference")?, field("Value")?))
            })
            .collect();
        parts.sort();
        parts
    }

    /// The error of a project that has one: the file, the text it is at,
    /// and what it says.
    fn error(&self) -> (String, String, String) {
        let files = self.files();
        let (span, message) = match files.diagnostics.first() {
            Some(problem) => (problem.span, problem.message.clone()),
            None => {
                let error = elec_doc::lower(&files.document).expect_err("an error");
                (error.span, error.to_string())
            }
        };
        let file = span.file as usize;
        let name = files.files[file].file_name().unwrap().to_string_lossy().into_owned();
        (name, files.texts[file][span.start..span.end].to_string(), message)
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const FILTERS: &str = "// Filters, and a bench to try them on.
param stock = 1k

circuit lowpass {
    input in
    output out
    param r = stock
    param c = 100nF
    R1 = r
    C1 = c
    in -- R1 -- out -- C1 -- GND
}

circuit second_order {
    input in
    output out
    A = lowpass { in = in }
    B = lowpass { in = A.out  out = out  r = 10k }
}

VCC = 5V
Bench = lowpass { in = VCC }
";

#[test]
fn a_module_gives_its_circuits_under_its_name_and_nothing_else() {
    let project = Project::new(&[
        ("main.ecl", "import \"lib/filters.ecl\" as filters\nVCC = 3.3V\nU1 = filters.second_order { in = VCC }\nR1 = filters.stock\n"),
        ("lib/filters.ecl", FILTERS),
    ]);
    assert_eq!(project.parts(), ["R1 1k", "U1_A_C1 100nF", "U1_A_R1 1k", "U1_B_C1 100nF", "U1_B_R1 10k"]);
}

#[test]
fn names_are_taken_out_of_a_module_one_by_one() {
    let project = Project::new(&[
        ("main.ecl", "import lowpass, stock from \"filters\"\nU1 = lowpass { in = x }\nR1 = stock\n"),
        ("filters.ecl", FILTERS),
    ]);
    assert_eq!(project.parts(), ["R1 1k", "U1_C1 100nF", "U1_R1 1k"]);

    let project = Project::new(&[
        ("main.ecl", "import lowpas from \"filters.ecl\"\n"),
        ("filters.ecl", FILTERS),
    ]);
    let (file, at, message) = project.error();
    assert_eq!((file.as_str(), at.as_str()), ("main.ecl", "lowpas"));
    assert!(message.contains("did you mean `lowpass`"), "{message}");
}

#[test]
fn two_modules_may_use_the_same_names_and_the_same_module() {
    let block = |value: &str| {
        format!("import \"base.ecl\" as base\ncircuit stage {{\n input in\n R1 = {value}\n P = base.pull\n in -- R1 -- P.pin\n}}\n")
    };
    let project = Project::new(&[
        ("main.ecl", "import \"a.ecl\" as a\nimport \"b.ecl\" as b\nU1 = a.stage\nU2 = b.stage\n"),
        ("a.ecl", &block("1k")),
        ("b.ecl", &block("2k")),
        ("base.ecl", "circuit pull {\n bidir pin\n R1 = 9k\n pin -- R1 -- GND\n}\n"),
    ]);
    assert_eq!(project.parts(), ["U1_P_R1 9k", "U1_R1 1k", "U2_P_R1 9k", "U2_R1 2k"]);
}

#[test]
fn a_plain_import_is_one_sheet_over_several_files() {
    let project = Project::new(&[
        ("main.ecl", "import \"power.ecl\"\nR1 = 1k\nVCC -- R1 -- GND\n"),
        ("power.ecl", "VCC = 5V\nC1 = 10uF\nVCC -- C1 -- GND\n"),
    ]);
    assert_eq!(project.parts(), ["C1 10uF", "R1 1k"]);
}

#[test]
fn a_mistake_is_reported_in_the_file_it_is_in() {
    let project = Project::new(&[
        ("main.ecl", "import \"filters.ecl\" as f\nU1 = f.bad\n"),
        ("filters.ecl", "circuit bad {\n R1 = resistr 1k\n}\n"),
    ]);
    let (file, at, message) = project.error();
    assert_eq!((file.as_str(), at.as_str()), ("filters.ecl", "resistr"), "{message}");

    let project = Project::new(&[
        ("main.ecl", "import \"power.ecl\"\n"),
        ("power.ecl", "VCC = 5V\nR1 = = 1k\n"),
    ]);
    assert_eq!(project.error().0, "power.ecl");

    let project = Project::new(&[("main.ecl", "R1 = 1k\nimport \"nope.ecl\" as n\n")]);
    let (file, at, message) = project.error();
    assert_eq!((file.as_str(), at.as_str()), ("main.ecl", "\"nope.ecl\""), "{message}");
}

#[test]
fn an_unknown_member_of_a_module_is_named() {
    let project = Project::new(&[
        ("main.ecl", "import \"filters.ecl\" as filters\nU1 = filters.lowpas\n"),
        ("filters.ecl", FILTERS),
    ]);
    let (_, _, message) = project.error();
    assert!(message.contains("did you mean `filters.lowpass`"), "{message}");
}
