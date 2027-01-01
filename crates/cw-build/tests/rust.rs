//! Firmware in Rust, built by Cargo and run on its circuit. It needs the
//! library of Rust for the RP2040, `rustup target add thumbv6m-none-eabi`,
//! and returns early without it.

use std::path::{Path, PathBuf};
use std::process::Command;

use cw_build::toolchain::{self, How};
use cw_build::{Design, Settings, sim::run_all};
use cw_core::tools;
use cw_doc::TestResult;

const TARGET: &str = "thumbv6m-none-eabi";

/// Without a crate, for the tests are not to fetch any: the table of vectors
/// and a pin that goes high.
const MAIN: &str = r#"#![no_std]
#![no_main]

use core::ptr::write_volatile;

#[unsafe(link_section = ".boot2")]
#[used]
static BOOT2: [u32; 64] = [0; 64];

#[repr(C)]
struct Vectors(u32, unsafe extern "C" fn() -> !);

#[unsafe(link_section = ".vectors")]
#[used]
static VECTORS: Vectors = Vectors(0x2004_0000, start);

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

unsafe extern "C" fn start() -> ! {
    unsafe {
        // The pins leave reset, and GPIO0 is the program's.
        write_volatile(0x4000_f000 as *mut u32, 1 << 5);
        write_volatile(0x4001_4004 as *mut u32, 5);
        write_volatile(0xd000_0024 as *mut u32, 1);
        write_volatile(0xd000_0014 as *mut u32, 1);
    }
    loop {}
}
"#;

const LAYOUT: &str = "MEMORY { FLASH : ORIGIN = 0x10000000, LENGTH = 2M }
ENTRY(VECTORS)
SECTIONS {
    .boot2 : { KEEP(*(.boot2)) } > FLASH
    .vectors 0x10000100 : { KEEP(*(.vectors)) } > FLASH
    .text : { *(.text*) *(.rodata*) } > FLASH
    /DISCARD/ : { *(.ARM.exidx*) }
}
";

const BOARD: &str = "part rp2040 {
    left 2 GPIO0
    right 1 IOVDD, 57 GND
}
V3 = 3.3V
U1 = rp2040
V3 -- U1.IOVDD
U1.GND -- GND
U1.GPIO0 -- lamp -- R1 -- GND
R1 = 1k
firmware U1 \"PROGRAM\"
test \"it runs\" {
    run 1ms
    running U1
    node lamp > 3
}
";

fn project(program: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("cw-rust-{}", uuid::Uuid::new_v4()));
    let config = format!("[build]\ntarget = \"{TARGET}\"\n[target.{TARGET}]\nrustflags = [\"-C\", \"link-arg=-Tlayout.ld\"]\n");
    for (file, text) in [
        ("main.ecl", BOARD.replace("PROGRAM", program).as_str()),
        ("fw/Cargo.toml", "[package]\nname = \"lamp\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[profile.release]\npanic = \"abort\"\n\n[workspace]\n"),
        ("fw/.cargo/config.toml", config.as_str()),
        ("fw/layout.ld", LAYOUT),
        ("fw/src/main.rs", MAIN),
    ] {
        let path = root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    root
}

fn has_target() -> bool {
    let root = Command::new("rustc").args(["--print", "sysroot"]).output();
    let there = root.is_ok_and(|done| Path::new(String::from_utf8_lossy(&done.stdout).trim()).join("lib/rustlib").join(TARGET).is_dir());
    if !there {
        eprintln!("no Rust for {TARGET}: nothing tested");
    }
    there && tools::place(tools::CARGO).is_some()
}

fn recipe(root: &Path) -> toolchain::Recipe {
    let design = Design::open_unrouted(&root.join("main.ecl"));
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    toolchain::recipes(lowered, root, &[]).remove(0)
}

#[test]
fn a_program_in_rust_is_built_and_runs() {
    if !has_target() {
        return;
    }
    // Where Cargo puts it, and beside the source.
    for program in ["fw/target/thumbv6m-none-eabi/release/lamp", "fw/lamp.elf"] {
        let root = project(program);
        let recipe = recipe(&root);
        assert_eq!(recipe.how, How::Cargo);
        let built = toolchain::build(&recipe);
        assert!(built.told.is_ok() && built.problems.is_empty(), "{built:?}");
        if tools::place(tools::NGSPICE).is_some() {
            let design = Design::open_unrouted(&root.join("main.ecl"));
            let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
            assert!(run.outcomes.len() == 2 && run.outcomes.iter().all(|outcome| matches!(outcome.result, TestResult::Pass(_))), "{:?} {:?}", run.error, run.outcomes);
        }

        let file = root.join("fw/src/main.rs");
        let broken = MAIN.replace("1 << 5);", "one << 5);");
        std::fs::write(&file, &broken).unwrap();
        let built = toolchain::build(&recipe);
        assert!(built.told.unwrap_err().contains("cannot find value `one`"));
        let error = built.problems.iter().find(|problem| problem.is_error).unwrap();
        let (line, text) = broken.lines().enumerate().find(|(_, line)| line.contains("one <<")).unwrap();
        assert!(error.path.ends_with("fw/src/main.rs"), "{error:?}");
        assert_eq!((error.line, error.column), (line + 1, text.find("one").unwrap() + 1));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
