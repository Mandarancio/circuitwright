//! Programs of AVRs on a board of code. Without simavr and a compiler for
//! what calls it they do not run, and the rest is still checked.

use std::path::{Path, PathBuf};

use cw_build::program::{self, Takes};
use cw_build::{Design, firmware};
use cw_core::tools;

const BOARD: &str = "part atmega328p {
    left   1 RESET, 2 PD0, 3 PD1, 19 PB5, 28 PC5
    right  7 VCC, 8 GND, 9 XTAL1, 10 XTAL2, 20 AVCC, 21 AREF
}
V5 = 5V
U1 = atmega328p
V5 -- U1.VCC
V5 -- U1.AVCC
U1.GND -- GND
R1 = 1k
D1 = led
U1.PB5 -- lamp -- R1 -- D1.A
D1.K -- GND
";

fn elf(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cw-cosim/tests/firmware/avr").join(format!("{name}.elf"))
}

fn design(name: &str, code: &str) -> (PathBuf, Design) {
    let folder = std::env::temp_dir().join(format!("cw-avr-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let entry = folder.join("main.ecl");
    std::fs::write(&entry, code).unwrap();
    (folder, Design::open_unrouted(&entry))
}

fn has_simavr() -> bool {
    [tools::SIMAVR, tools::COMPILER].iter().all(|tool| tools::place(tool).is_some())
}

#[test]
fn what_says_its_clock() {
    let line = format!("firmware U1 \"{}\"", elf("atmega328p").display());
    let warnings = |name: &str, more: &str| {
        let (folder, design) = design(name, &format!("{BOARD}{more}"));
        std::fs::remove_dir_all(folder).unwrap();
        firmware::problems(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems)))
    };
    let told = warnings("none", &line);
    assert!(told.len() == 1 && told[0].message.contains("at 1 MHz"), "{told:?}");
    assert_eq!(warnings("stated", &format!("{line} clock 8MHz")), []);
    let crystal = "part crystal { left 1 A\n right 2 B }\nY1 = crystal \"16MHz\"\nY1.A -- U1.XTAL1\nY1.B -- U1.XTAL2\n";
    assert_eq!(warnings("crystal", &format!("{crystal}{line}")), []);
    // An RP2040 sets its own.
    let (folder, design) = design("rp", "part rp2040 { left 1 GPIO0, 2 GPIO1, 3 GPIO2, 4 GPIO3\n right 5 IOVDD, 6 GND }\nU1 = rp2040\nfirmware U1 \"a.elf\" clock 8MHz\n");
    std::fs::remove_dir_all(folder).unwrap();
    assert!(firmware::problems(design.lowered.as_ref().unwrap())[0].message.contains("sets its clock itself"));
}

#[test]
fn a_program_for_another_chip_is_refused() {
    for (program, wanted) in [("atmega2560", "is for an atmega2560, and `U1` is an ATmega328"), ("../rp2040/blink", "is for an RP2040, and `U1` is an ATmega328")] {
        let (folder, design) = design(&program.replace(['/', '.'], ""), &format!("{BOARD}firmware U1 \"{}\" clock 8MHz\n", elf(program).display()));
        std::fs::remove_dir_all(folder).unwrap();
        let lowered = design.lowered.as_ref().unwrap();
        let why = firmware::boards(lowered, &lowered.netlist).err().unwrap();
        assert!(why.contains(wanted), "{why}");
    }
}

#[test]
fn a_test_runs_it() {
    if !has_simavr() {
        return;
    }
    // The same program, as it is and with a clock of half the speed.
    for (clock, baud) in [("8MHz", "is right"), ("4MHz", "is half")] {
        let code = format!(
            "{BOARD}firmware U1 \"{}\" clock {clock}\ntest \"it starts, and {baud}\" {{\n    console U1 contains \"ready\" within 50ms\n    \
             send U1 \"x\"\n    console U1 contains \"x\" within 10ms\n    running U1\n}}\n",
            elf("atmega328p").display()
        );
        let (folder, design) = design(clock, &code);
        let lowered = design.lowered.as_ref().unwrap();
        let run = cw_build::sim::run_all(lowered, &[], &Default::default());
        std::fs::remove_dir_all(folder).unwrap();
        assert!(run.error.is_none(), "{:?}", run.error);
        assert!(run.outcomes.iter().all(|outcome| matches!(outcome.result, cw_doc::TestResult::Pass(_))) && run.outcomes.len() == 3, "{:?}", run.outcomes);
    }
}

#[test]
fn a_chip_gets_a_program_to_start_from() {
    let (folder, mut design) = design("start", BOARD);
    let chips = program::chips(design.lowered.as_ref().unwrap());
    assert!(chips.len() == 1 && matches!(chips[0].takes, Takes::Micro(_)) && chips[0].family() == "ATmega328", "{chips:?}");
    let added = program::add(design.lowered.as_ref().unwrap(), &chips[0], &folder, None).unwrap();
    assert_eq!(added.code, "firmware U1 \"firmware/build/app.elf\" clock 1MHz");
    let pins = &added.files.iter().find(|(file, _)| file.ends_with("pins.h")).unwrap().1;
    assert!(pins.contains("// lamp, PB5\n#define PIN_LAMP 5\n#define PIN_LAMP_DDR DDRB\n"), "{pins}");
    std::fs::write(folder.join("main.ecl"), format!("{BOARD}{}\n", added.code)).unwrap();
    design = Design::open_unrouted(&folder.join("main.ecl"));
    assert!(program::chips(design.lowered.as_ref().unwrap())[0].programmed);
    assert_eq!(firmware::problems(design.lowered.as_ref().unwrap()), []);
    std::fs::remove_dir_all(folder).unwrap();
}

/// On the board of an Arduino from KiCad's library, with names of its own.
#[test]
fn an_arduino_is_an_atmega328() {
    if !has_simavr() || cw_kicad::installed::symbol("MCU_Module:Arduino_UNO_R3").is_err() {
        return;
    }
    let code = format!(
        "U1 = \"MCU_Module:Arduino_UNO_R3\"\nR1 = 1k\nD1 = led\nU1.D6 -- dimmed -- R1 -- D1.A\nD1.K -- GND\nU1.GND -- GND\n\
         firmware U1 \"{}\"\ntest \"a quarter\" {{\n    run 20ms\n    duty dimmed = 25% +- 1%\n    frequency dimmed = 977Hz +- 1%\n    running U1\n}}\n",
        elf("pwm").display()
    );
    let (folder, design) = design("uno", &code);
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    assert_eq!(firmware::problems(lowered), []);
    let run = cw_build::sim::run_all(lowered, &[], &Default::default());
    std::fs::remove_dir_all(folder).unwrap();
    assert!(run.error.is_none() && run.outcomes.len() == 3, "{:?}", run.error);
    assert!(run.outcomes.iter().all(|outcome| matches!(outcome.result, cw_doc::TestResult::Pass(_))), "{:?}", run.outcomes);
}
