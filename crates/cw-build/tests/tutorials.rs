//! The tutorials, done as they are written: their code, their files, and the
//! tests in them. Without KiCad's symbols, ngspice and the tools to build
//! with they return early.

use std::path::{Path, PathBuf};

use cw_build::program::{self, chips};
use cw_build::sim::run_all;
use cw_build::{Design, Settings, edit::Editor};
use cw_core::tools;
use cw_doc::TestResult;

/// The blocks of one language in a guide, in their order.
fn blocks(guide: &str, language: &str) -> Vec<String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs").join(guide);
    let text = std::fs::read_to_string(path).unwrap();
    let start = format!("```{language}\n");
    text.split(&start).skip(1).map(|rest| rest.split("```").next().unwrap().to_string()).collect()
}

fn has(ids: &[&str], symbol: &str) -> bool {
    ids.iter().all(|id| tools::place(id).is_some()) && cw_kicad::installed::symbol(symbol).is_ok()
}

/// A project of the circuit, whose chip gets a program as the window does it.
fn begin(name: &str, circuit: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cw-tutorial-{name}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&root).unwrap();
    let entry = root.join("main.ecl");
    std::fs::write(&entry, circuit).unwrap();
    let design = Design::open_unrouted(&entry);
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    let added = program::add(lowered, &chips(lowered)[0], &root, None).unwrap();
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let mut editor = Editor::new(&design.files.document, &texts);
    editor.append(added.code);
    program::write(&root, &added.files).unwrap();
    for (_, text) in editor.finish() {
        std::fs::write(&entry, text).unwrap();
    }
    root
}

/// Whether all checks pass.
fn passes(root: &Path) -> Result<(), String> {
    let design = Design::open_unrouted(&root.join("main.ecl"));
    let run = run_all(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems)), &[], &Settings::default());
    assert!(run.error.is_none() && !run.outcomes.is_empty(), "{:?}", run.error);
    match run.outcomes.iter().find(|outcome| !matches!(outcome.result, TestResult::Pass(_))) {
        Some(outcome) => Err(format!("{outcome:?}")),
        None => Ok(()),
    }
}

/// What is left of the linter's warnings.
fn warnings(root: &Path) -> Vec<String> {
    Design::open_unrouted(&root.join("main.ecl")).problems.into_iter().map(|problem| problem.message).collect()
}

fn append(root: &Path, text: &str) {
    let entry = root.join("main.ecl");
    let code = std::fs::read_to_string(&entry).unwrap();
    std::fs::write(entry, format!("{code}\n{text}")).unwrap();
}

#[test]
fn the_tutorial_for_firmware() {
    if !has(&[tools::NGSPICE, tools::CMAKE, tools::ARM, tools::PICO_SDK], "MCU_Module:RaspberryPi_Pico") {
        return;
    }
    let code = blocks("tutorial-firmware.md", "ecl");
    let root = begin("firmware", &code[0].replace("RaspberryPi_Pico\"", "RaspberryPi_Pico\"   # allow: unconnected"));
    append(&root, &code[1]);
    let design = Design::open_unrouted(&root.join("main.ecl"));
    let recipe = cw_build::toolchain::recipe(&design.lowered.as_ref().unwrap().firmware[0].file).unwrap();
    let source = &blocks("tutorial-firmware.md", "c")[0];
    let build = |source: &str| {
        std::fs::write(root.join("firmware/main.c"), source).unwrap();
        cw_build::toolchain::build(&recipe).told.unwrap();
        passes(&root)
    };
    build(source).unwrap();
    assert_eq!(warnings(&root), [""; 0]);
    assert!(build(&source.replace("sleep_ms(10)", "sleep_ms(1)")).is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_tutorial_for_an_fpga() {
    if !has(&[tools::NGSPICE, tools::VERILATOR, tools::MAKE, tools::COMPILER], "FPGA_Lattice:ICE40UP5K-SG48ITR") {
        return;
    }
    let code = blocks("tutorial-fpga.md", "ecl");
    let root = begin("fpga", &code[0]);
    // The guide shows what is written for it.
    let entry = root.join("main.ecl");
    let written = std::fs::read_to_string(&entry).unwrap();
    let shown = blocks("tutorial-fpga.md", "text");
    assert!(written.contains(&shown[0]), "{written}");
    std::fs::write(&entry, written.replace("    port clk = clk\n", &shown[1])).unwrap();
    append(&root, &code[1]);
    let source = &blocks("tutorial-fpga.md", "verilog")[0];
    let run = |source: &str| {
        std::fs::write(root.join("gateware/top.v"), source).unwrap();
        passes(&root)
    };
    run(source).unwrap();
    assert_eq!(warnings(&root), [""; 0]);
    assert!(run(&source.replace("== 60000", "== 60")).is_err());
    std::fs::remove_dir_all(root).unwrap();
}
