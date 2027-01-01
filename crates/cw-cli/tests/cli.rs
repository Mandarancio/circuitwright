//! End-to-end runs of the `circuitwright-cli` binary: the files it writes and the JSON
//! it prints.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cw_kicad::project as files;
use cw_kicad::sch::read_schematic;
use serde_json::{Value, json};
use uuid::Uuid;

/// A scratch directory that exists and is removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("cw-cli-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    /// What `circuitwright-cli` printed when run here with `args`.
    fn run(&self, args: &[&str]) -> Run {
        self.run_with_stdin(args, "")
    }

    /// What `circuitwright-cli` printed when run here with `args` and `input` on stdin.
    fn run_with_stdin(&self, args: &[&str], input: &str) -> Run {
        let mut child = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
            .args(args)
            .current_dir(self.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("runs circuitwright-cli");
        child
            .stdin
            .take()
            .expect("stdin is piped")
            .write_all(input.as_bytes())
            .expect("writes stdin");
        let output = child.wait_with_output().expect("runs circuitwright-cli");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
            raw_stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: serde_json::from_slice(&output.stderr).unwrap_or(Value::Null),
            raw_stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

/// One run of the binary: exit code and the JSON documents it printed.
struct Run {
    code: i32,
    stdout: Value,
    raw_stdout: String,
    stderr: Value,
    raw_stderr: String,
}

impl Run {
    /// A successful run prints its result on stdout and nothing else.
    fn success(self) -> Value {
        assert_eq!(self.code, 0, "{}", self.raw_stderr);
        assert_eq!(self.stdout["status"], "ok", "{}", self.raw_stdout);
        assert_eq!(self.raw_stderr, "");
        self.stdout
    }

    /// A failed command prints a structured error on stderr, exit code 1.
    fn failure(self) -> Value {
        assert_eq!(self.code, 1, "{}", self.raw_stdout);
        assert_eq!(self.raw_stdout, "", "nothing on stdout");
        assert_eq!(self.stderr["status"], "error", "{}", self.raw_stderr);
        self.stderr
    }

    /// A malformed command line prints a usage error, exit code 2.
    fn usage_error(self) {
        assert_eq!(self.code, 2, "{}", self.raw_stdout);
        assert_eq!(self.raw_stdout, "");
        assert_eq!(self.stderr["status"], "error", "{}", self.raw_stderr);
        assert_eq!(self.stderr["code"], "usage");
        assert!(self.stderr["message"].is_string());
        assert!(self.stderr["usage"].is_string());
    }
}

fn scratch_init(name: &str) -> Scratch {
    let scratch = Scratch::new();
    scratch.run(&["project", "init", name]).success();
    scratch
}

#[test]
fn project_init_creates_the_files_and_prints_them() {
    let scratch = Scratch::new();
    let out = scratch.run(&["project", "init", "robot"]).success();
    assert_eq!(out["command"], "project init");
    assert_eq!(
        out["project"]["kicad_pro"],
        json!(scratch.path().join("robot.kicad_pro"))
    );
    assert_eq!(
        out["project"]["root_schematic"],
        json!(scratch.path().join("robot.kicad_sch"))
    );
    assert_eq!(
        out["project"]["sidecar"],
        json!(scratch.path().join(".elec/project.toml"))
    );
    assert_eq!(out["project"]["boards"], json!([]));
    for file in ["robot.kicad_pro", "robot.kicad_sch", ".elec/project.toml"] {
        assert!(scratch.path().join(file).is_file(), "{file}");
    }
    let document =
        read_schematic(&std::fs::read_to_string(scratch.path().join("robot.kicad_sch")).unwrap());
    assert!(document.is_ok());
}

#[test]
fn project_init_twice_fails_with_already_exists() {
    let scratch = scratch_init("robot");
    let error = scratch.run(&["project", "init", "robot"]).failure();
    assert_eq!(error["code"], "already_exists");
    assert_eq!(error["command"], "project init");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("robot.kicad_pro")
    );
}

#[test]
fn board_add_list_and_remove_the_last_board_leave_a_valid_project() {
    let scratch = scratch_init("robot");

    let out = scratch.run(&["board", "add", "main"]).success();
    assert_eq!(out["command"], "board add");
    assert_eq!(out["board"]["name"], "main");
    assert_eq!(
        out["board"]["file"],
        json!(scratch.path().join("robot-main.kicad_pcb"))
    );
    assert_eq!(out["board"]["sheets"], json!(["/"]));
    assert_eq!(out["project"]["boards"].as_array().unwrap().len(), 1);

    let out = scratch
        .run(&["board", "add", "power", "--sheet", "/", "--sheet", "/psu/"])
        .success();
    assert_eq!(out["board"]["sheets"], json!(["/", "/psu/"]));

    let out = scratch.run(&["board", "list"]).success();
    assert_eq!(out["command"], "board list");
    let boards = out["project"]["boards"].as_array().unwrap();
    assert_eq!(boards.len(), 2);
    assert_eq!(boards[0]["name"], "main");
    assert_eq!(boards[1]["name"], "power");

    // What the sidecar holds is what a fresh process sees.
    let project = files::open(&scratch.path().join("robot.kicad_pro")).unwrap();
    assert_eq!(project.boards.len(), 2);

    let out = scratch.run(&["board", "remove", "main"]).success();
    assert_eq!(out["command"], "board remove");
    assert_eq!(out["board"]["name"], "main");
    assert_eq!(out["project"]["boards"].as_array().unwrap().len(), 1);

    scratch.run(&["board", "remove", "power"]).success();
    let out = scratch.run(&["board", "list"]).success();
    assert_eq!(out["project"]["boards"], json!([]));

    // No boards is a valid project: the KiCad files are untouched and the
    // sidecar still reads back.
    let project = files::open(&scratch.path().join("robot.kicad_pro")).unwrap();
    assert!(project.boards.is_empty());
    let pro: Value = serde_json::from_str(
        &std::fs::read_to_string(scratch.path().join("robot.kicad_pro")).unwrap(),
    )
    .unwrap();
    assert_eq!(pro["meta"]["filename"], "robot.kicad_pro");
    assert!(
        read_schematic(&std::fs::read_to_string(scratch.path().join("robot.kicad_sch")).unwrap())
            .is_ok()
    );
}

#[test]
fn board_add_rejects_a_duplicate_name() {
    let scratch = scratch_init("robot");
    scratch.run(&["board", "add", "main"]).success();
    let error = scratch.run(&["board", "add", "main"]).failure();
    assert_eq!(error["code"], "duplicate_board");
    assert_eq!(error["command"], "board add");
    let out = scratch.run(&["board", "list"]).success();
    assert_eq!(out["project"]["boards"].as_array().unwrap().len(), 1);
}

#[test]
fn board_add_rejects_a_name_that_cannot_be_a_file_name() {
    let scratch = scratch_init("robot");
    let error = scratch.run(&["board", "add", "a/b"]).failure();
    assert_eq!(error["code"], "invalid_board_name");
}

#[test]
fn board_remove_of_an_unknown_board_fails() {
    let scratch = scratch_init("robot");
    let error = scratch.run(&["board", "remove", "ghost"]).failure();
    assert_eq!(error["code"], "no_board");
    assert_eq!(error["command"], "board remove");
    assert!(error["message"].as_str().unwrap().contains("ghost"));
}

#[test]
fn board_commands_work_on_a_kicad_project_without_a_sidecar() {
    let scratch = Scratch::new();
    std::fs::write(scratch.path().join("robot.kicad_pro"), "{}").unwrap();

    let out = scratch.run(&["board", "list"]).success();
    assert_eq!(out["project"]["boards"], json!([]));
    assert!(
        !scratch.path().join(".elec").exists(),
        "list writes nothing"
    );

    scratch.run(&["board", "add", "main"]).success();
    assert!(scratch.path().join(".elec/project.toml").is_file());
}

#[test]
fn the_project_option_selects_the_directory_or_the_project_file() {
    let scratch = Scratch::new();
    scratch.run(&["project", "init", "a/robot"]).success();
    assert!(scratch.path().join("a/.elec/project.toml").is_file());

    let out = scratch
        .run(&["--project", "a", "board", "add", "main"])
        .success();
    assert_eq!(
        out["board"]["file"],
        json!(scratch.path().join("a/robot-main.kicad_pcb"))
    );

    let out = scratch
        .run(&["--project", "a/robot.kicad_pro", "board", "list"])
        .success();
    assert_eq!(out["project"]["boards"].as_array().unwrap().len(), 1);
    assert_eq!(
        out["project"]["kicad_pro"],
        json!(scratch.path().join("a/robot.kicad_pro"))
    );
}

#[test]
fn a_directory_without_a_project_is_an_error() {
    let scratch = Scratch::new();
    let error = scratch.run(&["board", "list"]).failure();
    assert_eq!(error["code"], "no_project");
    let error = scratch
        .run(&["--project", "missing", "board", "list"])
        .failure();
    assert_eq!(error["code"], "no_project");
}

#[test]
fn a_malformed_command_line_is_a_usage_error() {
    let scratch = scratch_init("robot");
    let cases: &[&[&str]] = &[
        &[],
        &["project"],
        &["project", "init"],
        &["project", "init", ""],
        &["project", "init", "x", "y"],
        &["project", "init", "x", "--project", "y"],
        &["board"],
        &["board", "add"],
        &["board", "add", "main", "--sheet"],
        &["board", "add", "main", "extra"],
        &["board", "remove"],
        &["board", "remove", "a", "b"],
        &["board", "list", "extra"],
        &["board", "frobnicate"],
        &["apply"],
        &["apply", "--sheet", "a.kicad_sch"],
        &["apply", "a.json", "-"],
        &["frobnicate"],
        &["--project"],
        &["--nope", "board", "list"],
    ];
    for args in cases {
        scratch.run(args).usage_error();
    }
}

const TEXT_UUID: &str = "0f1e2d3c-4b5a-4968-8777-66554433aabb";

/// A change set that adds one text item at the top of the sheet.
fn add_text() -> Value {
    json!({
        "operations": [{
            "op": "add",
            "index": 0,
            "item": {
                "type": "text",
                "uuid": TEXT_UUID,
                "text": "Hello",
                "at": { "x": 10.0, "y": 20.0 },
                "rotation": 0.0,
            }
        }]
    })
}

fn read_sheet(scratch: &Scratch, file: &str) -> cw_kicad::sch::SchematicFile {
    read_schematic(&std::fs::read_to_string(scratch.path().join(file)).unwrap()).unwrap()
}

#[test]
fn apply_adds_an_item_from_a_file_and_reports_the_document() {
    let scratch = scratch_init("robot");
    std::fs::write(
        scratch.path().join("changes.json"),
        serde_json::to_string_pretty(&add_text()).unwrap(),
    )
    .unwrap();

    let out = scratch.run(&["apply", "changes.json"]).success();

    assert_eq!(out["command"], "apply");
    assert_eq!(out["sheet"], json!(scratch.path().join("robot.kicad_sch")));
    assert_eq!(out["document"]["generator"], "circuitwright");
    assert_eq!(out["document"]["items"]["text"], json!(1));
    assert_eq!(out["document"]["items"]["wire"], json!(0));
    assert_eq!(out["undo"]["operations"][0]["op"], "remove");
    assert_eq!(out["undo"]["operations"][0]["uuid"], TEXT_UUID);
    assert_eq!(
        out["project"]["kicad_pro"],
        json!(scratch.path().join("robot.kicad_pro"))
    );

    let sheet = read_sheet(&scratch, "robot.kicad_sch");
    assert_eq!(sheet.document.items.len(), 1);
    assert_eq!(
        out["document"]["uuid"],
        json!(sheet.document.uuid.to_string())
    );
}

#[test]
fn apply_reads_the_change_set_from_stdin_and_the_undo_undoes() {
    let scratch = scratch_init("robot");
    let out = scratch
        .run_with_stdin(&["apply", "-"], &add_text().to_string())
        .success();
    assert_eq!(out["document"]["items"]["text"], json!(1));
    let undo = out["undo"].to_string();

    let out = scratch.run_with_stdin(&["apply", "-"], &undo).success();

    assert_eq!(out["document"]["items"]["text"], json!(0));
    assert!(
        read_sheet(&scratch, "robot.kicad_sch")
            .document
            .items
            .is_empty()
    );
}

#[test]
fn apply_changes_only_the_sheet_it_names() {
    let scratch = scratch_init("robot");
    let fixture = include_str!("../../cw-kicad/fixtures/kicad-10/divider.kicad_sch");
    std::fs::write(scratch.path().join("psu.kicad_sch"), fixture).unwrap();
    std::fs::write(scratch.path().join("changes.json"), add_text().to_string()).unwrap();

    let out = scratch
        .run(&["apply", "--sheet", "psu.kicad_sch", "changes.json"])
        .success();

    assert_eq!(out["sheet"], json!(scratch.path().join("psu.kicad_sch")));
    let before = read_schematic(fixture).unwrap();
    // The fixture already holds one text note; the change set adds another.
    assert_eq!(
        out["document"]["items"]["text"],
        json!(before.document.summary().items.text + 1)
    );
    assert_eq!(
        out["document"]["items"]["wire"],
        json!(before.document.summary().items.wire)
    );
    assert!(
        read_sheet(&scratch, "robot.kicad_sch")
            .document
            .items
            .is_empty(),
        "the root sheet is untouched"
    );
}

#[test]
fn an_invalid_change_set_is_rejected_and_leaves_the_sheet_untouched() {
    let scratch = scratch_init("robot");
    scratch.run(&["apply", "-"]);
    let sheet = scratch.path().join("robot.kicad_sch");
    let original = std::fs::read_to_string(&sheet).unwrap();

    let write = |text: &str| {
        std::fs::write(scratch.path().join("bad.json"), text).unwrap();
    };

    // Not JSON at all.
    write("nope");
    let error = scratch.run(&["apply", "bad.json"]).failure();
    assert_eq!(error["code"], "invalid_change_set");
    assert_eq!(error["command"], "apply");

    // JSON that is not a change set.
    write(r#"{ "operations": [{ "op": "drop_all" }] }"#);
    let error = scratch.run(&["apply", "bad.json"]).failure();
    assert_eq!(error["code"], "invalid_change_set");

    // A change set that does not apply: the document keeps no such item.
    write(
        r#"{"operations": [
            {"op": "add", "index": 0, "item": {"type": "text", "uuid": "11111111-1111-4111-8111-111111111111", "text": "x", "at": {"x": 0, "y": 0}, "rotation": 0}},
            {"op": "remove", "uuid": "22222222-2222-4222-8222-222222222222"}
        ]}"#,
    );
    let error = scratch.run(&["apply", "bad.json"]).failure();
    assert_eq!(error["code"], "no_item");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("does not apply")
    );

    // Nothing valid was written, not even the part of the change set that
    // would have applied.
    assert_eq!(std::fs::read_to_string(&sheet).unwrap(), original);
}

#[test]
fn apply_reports_a_missing_change_set_or_sheet() {
    let scratch = scratch_init("robot");
    let error = scratch.run(&["apply", "missing.json"]).failure();
    assert_eq!(error["code"], "io_error");
    assert!(error["message"].as_str().unwrap().contains("missing.json"));

    let error = scratch
        .run_with_stdin(
            &["apply", "--sheet", "missing.kicad_sch", "-"],
            &add_text().to_string(),
        )
        .failure();
    assert_eq!(error["code"], "io_error");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("missing.kicad_sch")
    );
}

#[test]
fn apply_reports_a_sheet_kicad_cannot_be_read() {
    let scratch = scratch_init("robot");
    std::fs::write(scratch.path().join("robot.kicad_sch"), "(kicad_sch)").unwrap();
    let error = scratch
        .run_with_stdin(&["apply", "-"], &add_text().to_string())
        .failure();
    assert_eq!(error["code"], "invalid_schematic");
    assert_eq!(
        std::fs::read_to_string(scratch.path().join("robot.kicad_sch")).unwrap(),
        "(kicad_sch)"
    );
}

// ---------------------------------------------------------------------
// symbol show / symbol search

/// A project with a `sym-lib-table` naming two scratch libraries, and a
/// scratch global table, so the test needs no KiCad installation.
fn scratch_with_libraries() -> Scratch {
    let scratch = scratch_init("robot");
    std::fs::write(
        scratch.path().join("robot.kicad_sym"),
        r##"(kicad_symbol_lib
	(version 20241209)
	(symbol "R"
		(property "Reference" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "ki_fp_filters" "R_* R_*M_*" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "R_1_1"
			(pin passive line (at 0 3.81 270) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
			(pin passive line (at 0 -3.81 90) (length 1.27) (name "~" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))
		)
	)
	(symbol "R_Small"
		(property "Reference" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "R_Small" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "R_Small_1_1"
			(pin passive line (at 0 2.54 270) (length 0.762) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
		)
	)
)
"##,
    )
    .unwrap();
    std::fs::write(
        scratch.path().join("global.kicad_sym"),
        r##"(kicad_symbol_lib
	(symbol "+5V"
		(power)
		(property "Reference" "#PWR" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "Value" "+5V" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "Description" "Power symbol" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "+5V_1_1"
			(pin power_in line (at 0 0 90) (length 0) (name "+5V" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
		)
	)
)
"##,
    )
    .unwrap();
    std::fs::create_dir_all(scratch.path().join("config")).unwrap();
    std::fs::write(
        scratch.path().join("config/sym-lib-table"),
        r#"(sym_lib_table
	(version 7)
	(lib (name "power") (type "KiCad") (uri "../global.kicad_sym") (options "") (descr "Global power"))
)"#,
    )
    .unwrap();
    std::fs::write(
        scratch.path().join("sym-lib-table"),
        r#"(sym_lib_table
	(version 7)
	(lib (name "Device") (type "KiCad") (uri "${KIPRJMOD}/robot.kicad_sym") (options "") (descr "Project devices"))
)"#,
    )
    .unwrap();
    scratch
}

impl Scratch {
    /// Runs `circuitwright-cli` here with KiCad's config directory pointed at the
    /// scratch `config/`, as a user's `KICAD_CONFIG_DIR` would.
    fn run_with_kicad_config(&self, args: &[&str]) -> Run {
        let child = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
            .args(args)
            .current_dir(self.path())
            .env("KICAD_CONFIG_DIR", self.path().join("config"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("runs circuitwright-cli");
        let output = child.wait_with_output().expect("runs circuitwright-cli");
        Run {
            code: output.status.code().unwrap_or(-1),
            stdout: serde_json::from_slice(&output.stdout).unwrap_or(Value::Null),
            raw_stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: serde_json::from_slice(&output.stderr).unwrap_or(Value::Null),
            raw_stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

#[test]
fn symbol_show_looks_up_a_symbol_by_library_and_nickname() {
    let scratch = scratch_with_libraries();
    let out = scratch
        .run_with_kicad_config(&["symbol", "show", "Device:R"])
        .success();
    assert_eq!(out["command"], "symbol show");
    let symbol = &out["symbol"];
    assert_eq!(symbol["lib_id"], "Device:R");
    assert_eq!(symbol["reference_prefix"], "R");
    assert_eq!(symbol["description"], "Resistor");
    assert_eq!(symbol["footprint_filters"], json!(["R_*", "R_*M_*"]));
    assert_eq!(symbol["power"], false);
    assert_eq!(symbol["units"], 1);
    let pins = symbol["pins"].as_array().unwrap();
    assert_eq!(pins.len(), 2);
    assert_eq!(pins[0]["number"], "1");
    assert_eq!(pins[0]["name"], "~");
    assert_eq!(pins[0]["type"], "passive");
    assert_eq!(pins[0]["at"], json!([0.0, 3.81, 270.0]));
    assert_eq!(pins[0]["length"], 1.27);
    assert_eq!(pins[0]["unit"], 1);
}

#[test]
fn symbol_show_finds_a_global_library() {
    let scratch = scratch_with_libraries();
    let out = scratch
        .run_with_kicad_config(&["symbol", "show", "power:+5V"])
        .success();
    assert_eq!(out["symbol"]["power"], true);
    assert_eq!(out["symbol"]["reference_prefix"], "#PWR");
    assert_eq!(out["symbol"]["pins"][0]["type"], "power_in");
}

#[test]
fn symbol_show_distinguishes_unknown_library_unknown_symbol_and_unqualified_ids() {
    let scratch = scratch_with_libraries();
    let error = scratch
        .run_with_kicad_config(&["symbol", "show", "Nope:R"])
        .failure();
    assert_eq!(error["code"], "no_library");
    assert_eq!(error["command"], "symbol show");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("no library `Nope`")
    );

    let error = scratch
        .run_with_kicad_config(&["symbol", "show", "Device:LED"])
        .failure();
    assert_eq!(error["code"], "no_symbol");

    let error = scratch
        .run_with_kicad_config(&["symbol", "show", "R"])
        .failure();
    assert_eq!(error["code"], "not_qualified");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("library:nickname")
    );
}

#[test]
fn symbol_list_names_the_libraries_of_both_tables() {
    let scratch = scratch_with_libraries();
    let out = scratch.run_with_kicad_config(&["symbol", "list"]).success();
    assert_eq!(out["command"], "symbol list");
    let names: Vec<&str> = out["libraries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Device", "power"]);
    assert_eq!(out["libraries"][0]["description"], "Project devices");
}

#[test]
fn symbol_search_finds_symbols_by_name_fragment_across_libraries() {
    let scratch = scratch_with_libraries();
    let out = scratch
        .run_with_kicad_config(&["symbol", "search", "5v"])
        .success();
    let found: Vec<&str> = out["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["lib_id"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["power:+5V"]);

    let out = scratch
        .run_with_kicad_config(&["symbol", "search", "r_"])
        .success();
    let found: Vec<&str> = out["symbols"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["lib_id"].as_str().unwrap())
        .collect();
    assert_eq!(found, ["Device:R_Small"]);
}

#[test]
fn symbol_search_without_a_query_is_a_usage_error() {
    let scratch = scratch_with_libraries();
    scratch
        .run_with_kicad_config(&["symbol", "search"])
        .usage_error();
    scratch
        .run_with_kicad_config(&["symbol", "frobnicate", "Device:R"])
        .usage_error();
}

// ---------------------------------------------------------------------
// netlist / nets / components

/// The project's sheet replaced by the divider fixture, so the netlist
/// commands have a sheet with real connectivity to resolve.
fn scratch_with_divider_sheet() -> Scratch {
    let scratch = scratch_init("robot");
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../cw-kicad/fixtures/kicad-10/divider.kicad_sch");
    std::fs::copy(fixture, scratch.path().join("robot.kicad_sch")).unwrap();
    scratch
}

#[test]
fn netlist_json_lists_the_resolved_nets_and_components() {
    let scratch = scratch_with_divider_sheet();
    let out = scratch.run(&["netlist"]).success();

    assert_eq!(out["command"], "netlist");
    // The JSON document names the project and carries the s-expression too.
    assert_eq!(
        out["project"]["kicad_pro"],
        json!(scratch.path().join("robot.kicad_pro"))
    );

    // Both resistors are unconnected in the divider fixture, so every pin
    // lands on its own net, named as KiCad names it.
    let nets = out["nets"].as_array().unwrap();
    assert_eq!(nets.len(), 4);
    let names: Vec<&str> = nets
        .iter()
        .map(|net| net["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "unconnected-(R1-Pad1)",
            "unconnected-(R1-Pad2)",
            "unconnected-(R2-Pad1)",
            "unconnected-(R2-Pad2)"
        ]
    );
    assert_eq!(nets[0]["pins"][0]["reference"], "R1");
    assert_eq!(nets[0]["pins"][0]["pin"], "1");

    let components = out["components"].as_array().unwrap();
    assert_eq!(components.len(), 2);
    assert_eq!(components[0]["reference"], "R1");
    assert_eq!(components[0]["value"], "10k");
    assert_eq!(components[0]["lib_id"], "Device:R");
    assert_eq!(components[0]["footprint"], "Resistor_SMD:R_0805_2012Metric");
    assert_eq!(components[1]["reference"], "R2");
    assert_eq!(components[1]["value"], "20k");

    let unconnected = out["unconnected"].as_array().unwrap();
    assert_eq!(unconnected.len(), 4);
    assert_eq!(unconnected[0]["reference"], "R1");
    assert_eq!(unconnected[0]["pin"], "1");

    // The same s-expression the `sexpr` format writes is carried along.
    let sexpr = out["sexpr"].as_str().unwrap();
    assert!(sexpr.contains("(name \"unconnected-(R1-Pad1)\")"));
    assert!(sexpr.contains("(ref \"R2\")"));
}

#[test]
fn nets_lists_the_resolved_nets_with_their_pins() {
    let scratch = scratch_with_divider_sheet();
    let out = scratch.run(&["nets"]).success();

    assert_eq!(out["command"], "nets");
    let nets = out["nets"].as_array().unwrap();
    assert_eq!(nets.len(), 4);
    assert_eq!(nets[0]["name"], "unconnected-(R1-Pad1)");
    assert_eq!(nets[0]["pins"], json!([{ "reference": "R1", "pin": "1" }]));
    // Nets sort by name; every entry is one unconnected pin of the fixture.
    for net in nets {
        assert!(net["name"].as_str().unwrap().starts_with("unconnected-("));
        assert_eq!(net["pins"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn components_lists_the_sheets_symbols() {
    let scratch = scratch_with_divider_sheet();
    let out = scratch.run(&["components"]).success();

    assert_eq!(out["command"], "components");
    let components = out["components"].as_array().unwrap();
    assert_eq!(components.len(), 2);
    assert_eq!(components[0]["reference"], "R1");
    assert_eq!(components[0]["value"], "10k");
    assert_eq!(components[0]["lib_id"], "Device:R");
    assert_eq!(components[0]["footprint"], "Resistor_SMD:R_0805_2012Metric");
    assert_eq!(components[0]["dnp"], false);
    assert_eq!(components[0]["on_board"], true);
    assert_eq!(components[1]["reference"], "R2");
    assert_eq!(components[1]["value"], "20k");
    assert_eq!(components[1]["footprint"], "");
}

#[test]
fn netlist_sexpr_writes_the_kicad_document_shape() {
    let scratch = scratch_with_divider_sheet();
    let out = scratch.run(&["netlist", "--format", "sexpr"]).success();

    assert_eq!(out["command"], "netlist");
    assert_eq!(out["sheet"], json!(scratch.path().join("robot.kicad_sch")));
    let sexpr = out["sexpr"].as_str().unwrap();
    // The export opens with the version and design nodes, and every net the
    // resolver reports is written as a `(net (name ...) (node ...))` pair.
    assert!(sexpr.starts_with("(export\n\t(version \"E\")"));
    assert!(sexpr.contains("(design"));
    assert!(sexpr.contains("(source \"circuitwright\")"));
    assert!(sexpr.contains("(nets"));
    assert!(sexpr.contains("(net\n\t\t\t(name \"unconnected-(R1-Pad1)\")"));
    assert!(sexpr.contains("(node\n\t\t\t\t(ref \"R1\")\n\t\t\t\t(pin \"1\")"));
    // The nets are the fixture's four unconnected pins.
    assert_eq!(sexpr.matches("(net\n").count(), 4);
    assert_eq!(sexpr.matches("(ref \"R1\")").count(), 2);
    assert_eq!(sexpr.matches("(ref \"R2\")").count(), 2);
}

#[test]
fn netlist_sexpr_nets_match_kicad_clis_own_export() {
    // The parity tests already compare the resolver against `kicad-cli`
    // over the fixture set; this check compares the CLI's own exported
    // s-expression to the same ground truth, end to end.
    let scratch = scratch_with_divider_sheet();
    let out = scratch.run(&["netlist", "--format", "sexpr"]).success();
    let sexpr = out["sexpr"].as_str().unwrap().to_string();

    // What our export groups: `(name, [(ref, pin)])` per net.
    let ours = cw_netlist::parity::parse_nets(&sexpr).unwrap();

    // What `kicad-cli` says about the same sheet; skipped when absent.
    let sheet = scratch.path().join("robot.kicad_sch");
    let theirs = match cw_netlist::parity::kicad_netlist(&sheet) {
        Ok(nets) => nets,
        Err(error) => {
            eprintln!("skipping CLI parity: {error}");
            return;
        }
    };

    assert_eq!(theirs, ours, "netlist parity against kicad-cli");
}

#[test]
fn netlist_without_a_project_or_sheet_is_an_error() {
    // A directory with no project file.
    let scratch = Scratch::new();
    let error = scratch.run(&["netlist"]).failure();
    assert_eq!(error["code"], "no_project");
    assert_eq!(error["command"], "netlist");

    // A project whose sheet cannot be read.
    let scratch = scratch_init("robot");
    std::fs::remove_file(scratch.path().join("robot.kicad_sch")).unwrap();
    let error = scratch.run(&["netlist"]).failure();
    assert_eq!(error["code"], "io_error");
}

#[test]
fn netlist_format_accepts_json_and_sexpr_only() {
    let scratch = scratch_init("robot");
    scratch.run(&["netlist", "--format", "json"]).success();
    scratch.run(&["netlist", "--format", "sexpr"]).success();
    scratch.run(&["netlist", "--format"]).usage_error();
    scratch.run(&["netlist", "--format", "nope"]).usage_error();
    scratch.run(&["netlist", "--colour"]).usage_error();
}

#[test]
fn fmt_lays_out_files_and_check_only_looks() {
    let scratch = Scratch::new();
    let (good, bad) = ("R1 = 1k\n", "circuit a {\ninput in\n}\n");
    std::fs::write(scratch.path().join("good.ecl"), good).unwrap();
    std::fs::write(scratch.path().join("bad.ecl"), bad).unwrap();
    let read = |name: &str| std::fs::read_to_string(scratch.path().join(name)).unwrap();

    let error = scratch.run(&["fmt", "--check", "good.ecl", "bad.ecl"]).failure();
    assert_eq!(error["code"], "not_formatted");
    assert!(error["message"].as_str().unwrap().contains("bad.ecl"));
    assert_eq!(read("bad.ecl"), bad);

    let done = scratch.run(&["fmt", "good.ecl", "bad.ecl"]).success();
    assert_eq!(done["changed"], json!(["bad.ecl"]));
    assert_eq!(read("bad.ecl"), "circuit a {\n    input in\n}\n");
    scratch.run(&["fmt", "--check", "good.ecl", "bad.ecl"]).success();

    scratch.run(&["fmt", "missing.ecl"]).failure();
    scratch.run(&["fmt"]).usage_error();
    scratch.run(&["fmt", "--wrong", "good.ecl"]).usage_error();
}

#[test]
fn lsp_speaks_the_protocol_and_nothing_else() {
    let scratch = Scratch::new();
    let message = |body: Value| {
        let body = body.to_string();
        format!("Content-Length: {}\r\n\r\n{body}", body.len())
    };
    let input = [
        json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "capabilities": {} } }),
        json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 2, "method": "shutdown" }),
        json!({ "jsonrpc": "2.0", "method": "exit" }),
    ];
    let input: String = input.into_iter().map(message).collect();
    let run = scratch.run_with_stdin(&["lsp"], &input);
    assert_eq!((run.code, run.raw_stderr.as_str()), (0, ""));
    assert!(run.raw_stdout.starts_with("Content-Length: "), "{}", run.raw_stdout);
    assert!(run.raw_stdout.contains("\"completionProvider\""));
}

// ----- circuit code ---------------------------------------------------------

const DIVIDER: &str = "VCC = 5V
R1 = 10k
R2 = 20k
C1 = 100nF
VCC -- R1 -- out -- (R2, C1) -- GND
simulate {
    op
    tran 1ms
}
test \"divider\" { voltage out = 3.33V +- 1% }
board \"divider\" {
    place R1 at 5, 5
    place R2 at 15, 5
    place C1 at 25, 5
    route all
}
";

/// A project of code in the scratch directory.
fn code(text: &str) -> Scratch {
    let scratch = Scratch::new();
    std::fs::write(scratch.path().join("main.ecl"), text).unwrap();
    scratch
}

fn has(program: &str) -> bool {
    Command::new(program).arg("--version").output().is_ok()
}

#[test]
fn check_finds_what_is_wrong_and_where() {
    let scratch = code(DIVIDER);
    let good = scratch.run(&["check"]).success();
    assert_eq!(good["problems"], json!([]));
    assert_eq!(good["board"]["unrouted"], 0);
    assert!(good["entry"].as_str().unwrap().ends_with("main.ecl"));

    std::fs::write(scratch.path().join("power.ecl"), "VCC = 5V\nR1 = \n").unwrap();
    std::fs::write(scratch.path().join("main.ecl"), "import \"power.ecl\"\nR2 = 1k\nVCC -- R2 -- GND\n").unwrap();
    let bad = scratch.run(&["check"]).failure();
    assert_eq!(bad["code"], "problems");
    let first = &bad["problems"][0];
    assert_eq!((&first["severity"], &first["line"]), (&json!("error"), &json!(2)));
    assert!(first["file"].as_str().unwrap().ends_with("power.ecl"), "{first}");
    // A file named is the entry.
    let alone = scratch.run(&["--project", "power.ecl", "check"]).failure();
    assert!(alone["entry"].as_str().unwrap().ends_with("power.ecl"));
}

#[test]
fn a_directory_without_code_has_nothing_to_check() {
    let error = Scratch::new().run(&["check"]).failure();
    assert_eq!(error["code"], "no_project");
}

#[test]
fn nets_and_components_come_from_code_too() {
    let scratch = code(&DIVIDER.replace("-- out --", "--"));
    let nets = scratch.run(&["nets"]).success();
    let names: Vec<&str> =
        nets["nets"].as_array().unwrap().iter().map(|net| net["name"].as_str().unwrap()).collect();
    // The one without a name is called as KiCad calls it.
    assert!(names.contains(&"VCC") && names.contains(&"GND"), "{names:?}");
    assert!(names.iter().any(|name| name.starts_with("Net-(")), "{names:?}");
    let parts = scratch.run(&["components"]).success();
    assert_eq!(parts["components"].as_array().unwrap().len(), 3);
    let netlist = scratch.run(&["--project", "main.ecl", "netlist", "--format", "sexpr"]).success();
    assert!(netlist["sexpr"].as_str().unwrap().contains("(ref \"R1\")"));
}

#[test]
fn sim_gives_the_operating_point_and_the_curves() {
    if !has("ngspice") {
        return;
    }
    let scratch = code(DIVIDER);
    let run = scratch.run(&["sim", "--csv", "out"]).success();
    let out = run["operating_point"]["out"].as_f64().unwrap();
    assert!((out - 3.333).abs() < 0.01, "{out}");
    assert_eq!(run["tests"][0]["result"], "pass");
    let curve = &run["curves"].as_array().unwrap().iter().find(|c| c["name"] == "v(out)").unwrap()
        .clone();
    assert!(curve["points"].as_u64().unwrap() > 2 && curve["unit"] == "V", "{curve}");
    let r1 = run["thermal"]["parts"].as_array().unwrap().iter().find(|p| p["reference"] == "R1");
    assert!(r1.unwrap()["power_w"].as_f64().unwrap() > 0.0);
    let file = run["csv"][0].as_str().unwrap();
    let table = std::fs::read_to_string(scratch.path().join(file)).unwrap();
    assert!(table.starts_with("x,") && table.contains("v(out)"), "{table}");
    let last = table.lines().last().unwrap().split(',').next().unwrap();
    assert!((last.parse::<f64>().unwrap() - 1e-3).abs() < 1e-5, "{last}");
}

#[test]
fn test_fails_when_a_test_does() {
    if !has("ngspice") {
        return;
    }
    let scratch = code(DIVIDER);
    let good = scratch.run(&["test"]).success();
    assert_eq!((&good["passed"], &good["failed"]), (&json!(1), &json!(0)));
    let scratch = code(&DIVIDER.replace("3.33V", "2V"));
    let bad = scratch.run(&["test"]).failure();
    assert_eq!(bad["code"], "tests_failed");
    assert_eq!(bad["tests"][0]["result"], "fail");
    assert!((bad["tests"][0]["value"].as_f64().unwrap() - 3.333).abs() < 0.01);
}

#[test]
fn a_simulator_that_is_not_there_is_an_error() {
    let scratch = code(DIVIDER);
    let run = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
        .arg("sim")
        .current_dir(scratch.path())
        .env("XDG_CONFIG_HOME", scratch.path().join("config"))
        .output()
        .unwrap();
    assert!(run.status.success() || !has("ngspice"));
    let config = scratch.path().join("config/circuitwright");
    std::fs::create_dir_all(&config).unwrap();
    std::fs::write(config.join("settings.toml"), "ngspice_path = \"/no/such/thing\"\n").unwrap();
    let run = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
        .arg("sim")
        .current_dir(scratch.path())
        .env("XDG_CONFIG_HOME", scratch.path().join("config"))
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1), "the application's settings count here as well");
    let error: Value = serde_json::from_slice(&run.stderr).unwrap();
    assert_eq!(error["code"], "simulation_failed");
}

#[test]
fn build_writes_what_other_tools_read() {
    let scratch = code(DIVIDER);
    let built = scratch.run(&["build", "--out", "made"]).success();
    let files: Vec<&str> =
        built["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert_eq!(files.len(), 4, "{files:?}");
    let read = |ending: &str| {
        let file = files.iter().find(|file| file.ends_with(ending)).unwrap();
        assert!(file.contains("made"));
        std::fs::read_to_string(scratch.path().join(file)).unwrap()
    };
    let sheet = read(".kicad_sch");
    assert!(!read_schematic(&sheet).unwrap().document.items.is_empty());
    let board = read(".kicad_pcb");
    assert!(board.contains("Edge.Cuts") && board.contains("\"R1\""));
    assert!(read(".net").contains("(name \"out\")"));
    let parts = read(".csv");
    assert_eq!(parts.lines().next(), Some("References,Quantity,Value,Footprint"));
    assert_eq!(parts.lines().count(), 4, "{parts}");
    // Nothing is written for code that is wrong.
    let scratch = code("R1 = \n");
    assert_eq!(scratch.run(&["build"]).failure()["code"], "problems");
    assert!(!scratch.path().join("build").exists());
}

#[test]
fn build_makes_gerbers_and_a_model_when_asked() {
    if !has("kicad-cli") {
        return;
    }
    let scratch = code(DIVIDER);
    let built = scratch.run(&["build", "--gerbers", "--glb"]).success();
    let files = built["files"].as_array().unwrap();
    let ends = |ending: &str| files.iter().any(|file| file.as_str().unwrap().ends_with(ending));
    assert!(ends(".gtl") && ends(".gbl") && ends(".glb"), "{files:?}");
    // A maker needs the mask, the legend, the edge and the holes as well.
    for ending in [".gts", ".gbs", ".gtp", ".gto", ".gm1", ".drl"] {
        assert!(ends(ending), "{ending}: {files:?}");
    }
}

/// To KiCad and back again, by the two commands.
#[test]
fn a_kicad_project_is_written_and_read() {
    let scratch = code(DIVIDER);
    let made = scratch.run(&["export", "--out", "there"]).success();
    let project = made["project"].as_str().unwrap();
    assert!(project.ends_with(".kicad_pro") && Path::new(project).is_file(), "{made}");
    // Written again it is replaced, but not once it is someone's work.
    scratch.run(&["export", "--out", "there"]).success();
    let sheet = Path::new(project).with_extension("kicad_sch");
    let changed = format!("{}\n", std::fs::read_to_string(&sheet).unwrap());
    std::fs::write(&sheet, &changed).unwrap();
    assert_eq!(scratch.run(&["export", "--out", "there"]).failure()["code"], "export_failed");
    assert_eq!(std::fs::read_to_string(&sheet).unwrap(), changed);
    scratch.run(&["export", "--out", "there", "--force"]).success();
    scratch.run(&["export", "--wrong"]).usage_error();
    scratch.run(&["import", project]).usage_error();
    assert_eq!(scratch.run(&["import", "none.kicad_pro", "back"]).failure()["code"], "import_failed");
    assert!(!scratch.path().join("back").exists());
    if has("kicad-cli") {
        let back = scratch.run(&["import", project, "back"]).success();
        assert!(back["entry"].as_str().unwrap().ends_with("back/main.ecl"), "{back}");
        scratch.run(&["--project", "back", "check"]).success();
    }
}

#[test]
fn a_project_with_firmware_can_be_made_and_unmade() {
    let scratch = Scratch::new();
    let made = scratch.run(&["new", "lamp", "--firmware"]).success();
    assert_eq!(made["kind"], "mixed");
    let program = |words: &[&str]| scratch.run(&[&["--project", "lamp", "program"], words].concat());
    let told = program(&[]).success();
    assert_eq!((&told["kind"], &told["chips"][0]["family"], &told["chips"][0]["programmed"]), (&json!("mixed"), &json!("RP2040"), &json!(true)));
    let told = program(&["remove", "U1"]).success();
    assert_eq!(told["kind"], "electronics");
    assert!(told["next"].as_str().unwrap().contains("Tests that need the program"), "{told}");
    let told = program(&["add", "U1", "--file", "lamp/firmware/lamp.elf"]).success();
    assert_eq!((&told["kind"], &told["problems"]), (&json!("mixed"), &json!([])));
    assert_eq!(program(&["add", "U1"]).failure()["code"], "program_failed");
    assert!(program(&["add", "R1"]).failure()["message"].as_str().unwrap().contains("those that do: U1"));
}

#[test]
fn new_starts_a_project_that_checks_and_never_goes_over_one() {
    let scratch = Scratch::new();
    let made = scratch.run(&["new", "blink"]).success();
    assert!(made["entry"].as_str().unwrap().ends_with("blink/main.ecl"));
    scratch.run(&["--project", "blink", "check"]).success();
    assert_eq!(scratch.run(&["new", "blink"]).failure()["code"], "exists");
    scratch.run(&["build", "--wrong"]).usage_error();
    scratch.run(&["sim", "--csv"]).usage_error();
    scratch.run(&["check", "extra"]).usage_error();
}

#[test]
fn help_is_no_error() {
    let scratch = Scratch::new();
    for args in [["--help"], ["help"]] {
        let help = scratch.run(&args).success();
        assert!(help["usage"].as_str().unwrap().contains("circuitwright-cli [--project"), "{help}");
    }
}

/// A file in the user's configuration is for all projects, and one in the
/// project goes before it.
#[test]
fn a_stackup_of_ones_own_is_used() {
    let scratch = code("R1, R2 = 1k\nR1 -- a -- R2\nboard { place R1 at 5, 5 place R2 at 15, 5 stackup House-4 }\n");
    let run = |command: &str| {
        let run = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
            .arg(command)
            .current_dir(scratch.path())
            .env("XDG_CONFIG_HOME", scratch.path().join("config"))
            .output()
            .unwrap();
        let text = if run.stdout.is_empty() { run.stderr } else { run.stdout };
        String::from_utf8(text).unwrap()
    };
    assert!(run("check").contains("there is no stackup `House-4`"));
    let write = |folder: &str, core: &str| {
        let folder = scratch.path().join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        let text = format!("title = \"Ours\"\nlayers = [\"copper 35um\", \"prepreg 0.2mm 4.4\", \"copper 17um\", \"core {core} 4.6\", \"copper 17um\", \"prepreg 0.2mm 4.4\", \"copper 35um\"]\n");
        std::fs::write(folder.join("house_4.toml"), text).unwrap();
    };
    let listed = || {
        let all: Value = serde_json::from_str(&run("stackups")).unwrap();
        all["stackups"].as_array().unwrap().iter().find(|one| one["name"] == "house_4").cloned().unwrap()
    };
    write("config/circuitwright/stackups", "1mm");
    assert_eq!((&listed()["from"], &listed()["layers"]), (&json!("user"), &json!(4)));
    let checked = run("check");
    assert!(checked.contains("house_4") && !checked.contains("there is no stackup"), "{checked}");
    write("stackups", "0.5mm");
    let own = listed();
    assert_eq!((&own["from"], own["thickness"].as_f64().unwrap() < 1.1), (&json!("project"), true), "{own}");
    std::fs::write(scratch.path().join("stackups/house_4.toml"), "layers = [\"brass 1mm\"]").unwrap();
    assert!(run("check").contains("house_4.toml: in `layers`"), "{}", run("check"));
}

#[test]
fn the_standard_boards_are_listed() {
    let run = Scratch::new().run(&["formats"]);
    assert_eq!(run.code, 0);
    let formats = run.stdout["formats"].as_array().unwrap();
    let four = formats.iter().find(|format| format["name"] == "din_4").unwrap();
    assert_eq!((&four["group"], &four["size"]), (&json!("DIN rail"), &json!([68.0, 86.5])));
}

/// As a client talks to it: a line for each message, and only answers back.
#[test]
fn an_assistant_is_served_over_standard_input() {
    let ask = |id: u32, method: &str, params: Value| {
        json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string() + "\n"
    };
    let input = ask(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {} }))
        + "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n"
        + &ask(2, "tools/list", json!({}))
        + &ask(3, "tools/call", json!({ "name": "language_guide" }))
        + &ask(4, "tools/call", json!({ "name": "check", "arguments": { "project": "/nowhere" } }));
    let run = Scratch::new().run_with_stdin(&["mcp"], &input);
    assert_eq!((run.code, run.raw_stderr.as_str()), (0, ""));
    let answers: Vec<Value> =
        run.raw_stdout.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(answers.iter().map(|answer| answer["id"].as_u64()).collect::<Vec<_>>(), [1, 2, 3, 4].map(Some));
    assert_eq!(answers[0]["result"]["protocolVersion"], "2025-06-18");
    let tools = answers[1]["result"]["tools"].as_array().unwrap();
    // The guide for people names them all.
    let guide = include_str!("../../../docs/assistants.md");
    for tool in tools {
        let name = format!("`{}`", tool["name"].as_str().unwrap());
        assert!(guide.contains(&name), "{name}");
    }
    let text = |answer: &Value| answer["result"]["content"][0]["text"].as_str().unwrap().to_string();
    assert!(text(&answers[2]).contains("The `.ecl` language"));
    assert_eq!(answers[3]["result"]["isError"], true);
    assert!(text(&answers[3]).contains("no_project"));
}

#[test]
fn check_is_strict_about_connections_without_a_track() {
    let scratch = code("R1 = 1k\nR2 = 1k\nA -- (R1.1, R2.1)\nB -- (R1.2, R2.2)\nboard {\n    place R1 at 10, 10\n    place R2 at 20, 10\n    route A\n}\n");
    assert_eq!(scratch.run(&["check"]).success()["board"]["unrouted"], 1);
    assert_eq!(scratch.run(&["check", "--strict"]).failure()["code"], "unrouted");
}

/// The first steps of someone who has not installed KiCad yet.
#[test]
fn without_kicad_the_first_example_works_and_one_message_says_what_is_missing() {
    if cw_pcb::library::installed() {
        return eprintln!("skipped: KiCad is there");
    }
    let blinker = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/blinker");
    let out = Scratch::new().run(&["--project", blinker, "check", "--strict"]).success();
    assert_eq!(out["problems"], json!([]), "{out}");
    let part = "pkg=\"Resistor_SMD:R_2512_6332Metric\"";
    let scratch = code(&format!("R1 = 1k {part}\nR2 = 1k {part}\nA -- (R1.1, R2.1)\nB -- (R1.2, R2.2)\nboard {{\n    place R1 at 10, 10\n    place R2 at 20, 10\n}}\n"));
    let out = scratch.run(&["check"]).success();
    let told: Vec<&str> = out["problems"].as_array().unwrap().iter().filter_map(|p| p["message"].as_str()).collect();
    assert_eq!(told.iter().filter(|message| message.starts_with("install KiCad 10 first")).count(), 1, "{told:?}");
    assert!(told.iter().any(|message| message.contains("R1, R2")), "{told:?}");
}

#[test]
fn check_has_kicad_check_as_well() {
    if !has("kicad-cli") || !cw_pcb::library::installed() {
        return eprintln!("skipped: no KiCad");
    }
    let scratch = code("VCC = 5V\nR1 = 1k pkg=0603\nR2 = 1k pkg=0603\nVCC -- (R1.1, R2.1)\n(R1.2, R2.2) -- GND\nboard {\n    size 30, 20\n    place R1 at 10, 10\n    place R2 at 10, 11.2\n    route all\n}\n");
    let error = scratch.run(&["check", "--kicad"]).failure();
    assert_eq!(error["code"], "kicad_rules", "{error}");
    let text = error.to_string();
    assert!(text.contains("courtyards_overlap") && text.contains("\"line\":2"), "{text}");
}

/// It goes on until it is stopped, and says at the start where GDB finds the
/// chips.
#[test]
fn a_program_waits_for_a_debugger() {
    use std::io::{BufRead, BufReader, Read};
    let scratch = Scratch::new();
    let lamp = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/lamp");
    let mut child = Command::new(env!("CARGO_BIN_EXE_circuitwright-cli"))
        .args(["--project", lamp, "program", "debug", "--port", "3600"])
        .current_dir(scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut told = String::new();
    for line in BufReader::new(child.stdout.take().unwrap()).lines() {
        let line = line.unwrap();
        told += &line;
        if line == "}" {
            break;
        }
    }
    let told: Value = serde_json::from_str(&told).unwrap();
    let chip = &told["chips"][0];
    let address = chip["address"].as_str().unwrap();
    assert!(chip["gdb"].as_str().unwrap().contains(&format!("target remote {address}")), "{told}");
    let mut stream = std::net::TcpStream::connect(address).unwrap();
    stream.write_all(b"$qC#b4").unwrap();
    let mut answer = [0; 5];
    stream.read_exact(&mut answer).unwrap();
    assert_eq!(&answer, b"+$QC1");
    child.kill().unwrap();
    child.wait().unwrap();

    let run = scratch.run(&["program", "debug", "--port", "none"]);
    assert_eq!(run.code, 2);
}
