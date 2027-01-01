//! Programs of STM32s on a board of code. Without Renode they do not run, and
//! without the Arm compiler the one to start from is not built; the rest is
//! still checked.

use std::path::{Path, PathBuf};

use cw_build::program::{self, Takes};
use cw_build::{Design, firmware, toolchain};
use cw_core::tools;

/// The pins are not where the chips have them: the names are what counts.
fn board(chip: &str) -> String {
    format!(
        "part {chip} {{
    left   1 PB0, 2 PB1, 3 PB5, 4 PA9, 5 PA10, 6 PA0
    right  7 VDD, 8 VDDA, 9 VSS, 10 NRST, 11 PD0, 12 PF0, 13 PH0
}}
V3 = 3.3V
U1 = {chip}
V3 -- U1.VDD
V3 -- U1.VDDA
U1.VSS -- GND
R1, R2 = 1k
D1, D2 = led
U1.PB0 -- lamp -- R1 -- D1.A
D1.K -- GND
U1.PB1 -- light -- R2 -- D2.A
D2.K -- GND
SW1 = button
U1.PB5 -- key -- SW1 -- GND
"
    )
}

fn elf(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../cw-cosim/tests/firmware").join(format!("{name}.elf"))
}

fn design(name: &str, code: &str) -> (PathBuf, Design) {
    let folder = std::env::temp_dir().join(format!("cw-stm32-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let entry = folder.join("main.ecl");
    std::fs::write(&entry, code).unwrap();
    (folder, Design::open_unrouted(&entry))
}

fn passes(design: &Design, count: usize) {
    let lowered = design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems));
    let run = cw_build::sim::run_all(lowered, &[], &Default::default());
    assert!(run.error.is_none(), "{:?}", run.error);
    assert!(run.outcomes.iter().all(|outcome| matches!(outcome.result, cw_doc::TestResult::Pass(_))) && run.outcomes.len() == count, "{:?}", run.outcomes);
}

#[test]
fn a_program_for_another_chip_is_refused() {
    let why = |name: &str, chip: &str, program: &str| {
        let (folder, design) = design(name, &format!("{}firmware U1 \"{}\"\n", board(chip), elf(program).display()));
        std::fs::remove_dir_all(folder).unwrap();
        let lowered = design.lowered.as_ref().unwrap();
        firmware::boards(lowered, &lowered.netlist).err().unwrap()
    };
    let wrong = why("other", "stm32f103c8", "rp2040/blink");
    assert!(wrong.contains("is for an RP2040, and `U1` is an STM32F103"), "{wrong}");
    let unknown = why("unknown", "stm32h747xi", "stm32/f103c8");
    assert!(unknown.contains("none of the STM32 chips that run here: STM32F030"), "{unknown}");
    let bare = why("avr", "atmega328p", "stm32/f103c8");
    assert!(bare.contains("is for an STM32, and `U1` is an ATmega328"), "{bare}");
}

/// A project as STM32CubeMX lays it out: its compiler is in a file that only
/// its presets name.
#[test]
fn a_project_of_cubemx_is_built() {
    if [tools::ARM, tools::CMAKE].iter().any(|tool| tools::place(tool).is_none()) {
        return;
    }
    let (folder, _) = design("cubemx", "");
    std::fs::create_dir_all(folder.join("blinky/cmake")).unwrap();
    let file = |name: &str, text: &str| std::fs::write(folder.join("blinky").join(name), text).unwrap();
    file(
        "cmake/gcc-arm-none-eabi.cmake",
        "set(CMAKE_SYSTEM_NAME Generic)\nset(CMAKE_SYSTEM_PROCESSOR arm)\nset(CMAKE_C_COMPILER_ID GNU)\nset(CMAKE_C_COMPILER arm-none-eabi-gcc)\n\
         set(CMAKE_EXECUTABLE_SUFFIX_C \".elf\")\nset(CMAKE_TRY_COMPILE_TARGET_TYPE STATIC_LIBRARY)\n\
         set(CMAKE_C_FLAGS \"-mcpu=cortex-m3\")\nset(CMAKE_C_LINK_FLAGS \"-nostdlib -Wl,-e,main -Wl,-Ttext=0x08000000\")\n",
    );
    file(
        "CMakeLists.txt",
        "cmake_minimum_required(VERSION 3.22)\nset(CMAKE_PROJECT_NAME blinky)\nproject(${CMAKE_PROJECT_NAME})\nenable_language(C)\n\
         add_executable(${CMAKE_PROJECT_NAME} main.c)\n",
    );
    file("main.c", "int main(void) { while (1) { } }\n");
    let elf = folder.join("blinky/build/blinky.elf");
    let built = toolchain::build(&toolchain::recipe(&elf).unwrap()).told;
    assert!(built.is_ok(), "{built:?}");
    assert_eq!(cw_cosim::Image::read(&elf).unwrap().family, cw_cosim::Family::Stm32);
    std::fs::remove_dir_all(folder).unwrap();
}

/// The clock of its crystal is that of the part on its pins, or the code's.
#[test]
fn a_crystal_gives_the_clock() {
    if tools::place(tools::RENODE).is_none() {
        return;
    }
    let test = "test \"it starts\" {\n    console U1 contains \"ready\" within 20ms\n    send U1 \"x\"\n    console U1 contains \"x\" within 5ms\n    \
                press SW1\n    run 2ms\n    level light = high\n    running U1\n}\n";
    let line = format!("firmware U1 \"{}\"", elf("stm32/f103c8").display());
    let crystal = "part crystal { left 1 A\n right 2 B }\nY1 = crystal \"8MHz\"\nY1.A -- U1.PD0\n";
    for (name, more) in [("crystal", format!("{crystal}{line}\n{test}")), ("stated", format!("{line} clock 8MHz\n{test}"))] {
        let (folder, design) = design(name, &format!("{}{more}", board("stm32f103c8")));
        assert_eq!(firmware::problems(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems))), []);
        passes(&design, 4);
        std::fs::remove_dir_all(folder).unwrap();
    }
}

/// As KiCad's library has the chip, whose library has such a name too.
#[test]
fn a_symbol_of_kicad_is_known() {
    if tools::place(tools::RENODE).is_none() || cw_kicad::installed::symbol("MCU_ST_STM32F1:STM32F103C8Tx").is_err() {
        return;
    }
    let code = format!(
        "U1 = \"MCU_ST_STM32F1:STM32F103C8Tx\" \"blue\"\nV3 = 3.3V\nV3 -- U1.VDD\nV3 -- U1.VDDA\nU1.VSS -- GND\nU1.VSSA -- GND\n\
         firmware U1 \"{}\" clock 8MHz\ntest \"it starts\" {{\n    console U1 contains \"ready\" within 20ms\n    running U1\n}}\n",
        elf("stm32/f103c8").display()
    );
    let (folder, design) = design("kicad", &code);
    let chips = program::chips(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems)));
    assert!(chips.len() == 1 && chips[0].family() == "STM32F103", "{chips:?}");
    passes(&design, 2);
    std::fs::remove_dir_all(folder).unwrap();
}

/// One of each family, built and run.
#[test]
fn a_chip_gets_a_program_to_start_from() {
    let all = [
        ("stm32f030f4", "STM32F030"),
        ("stm32f103c8", "STM32F103"),
        ("stm32f411ce", "STM32F411"),
        ("stm32g031k8", "STM32G031"),
        ("stm32l053r8", "STM32L053"),
        ("stm32l432kc", "STM32L432"),
        ("stm32g431kb", "STM32G431"),
        ("stm32h743zi", "STM32H743"),
    ];
    for (chip, name) in all {
        let (folder, first) = design(chip, &board(chip));
        let lowered = first.lowered.as_ref().unwrap();
        let chips = program::chips(lowered);
        assert!(chips.len() == 1 && matches!(chips[0].takes, Takes::Micro(_)) && chips[0].family() == name, "{chips:?}");
        let added = program::add(lowered, &chips[0], &folder, None).unwrap();
        assert_eq!(added.code, "firmware U1 \"firmware/build/app.elf\"");
        let text = |name: &str| &added.files.iter().find(|(file, _)| file.ends_with(name)).unwrap().1;
        assert!(text("pins.h").contains("#define PIN_LAMP 1, 0  // lamp, PB0\n"), "{}", text("pins.h"));
        // As one would go on with it.
        let main = text("main.c").replace("    while (1) {\n", "    output(PIN_LAMP);\n    input(PIN_KEY);\n    while (1) {\n        set(PIN_LAMP, !is_high(PIN_KEY));\n");
        program::write(&folder, &added.files).unwrap();
        std::fs::write(folder.join("firmware/main.c"), main).unwrap();
        if tools::place(tools::ARM).is_some() && tools::place(tools::CMAKE).is_some() && tools::place(tools::RENODE).is_some() {
            let recipe = toolchain::recipe(&folder.join("firmware/build/app.elf")).unwrap();
            toolchain::build(&recipe).told.unwrap_or_else(|why| panic!("{chip}: {why}"));
            let test = "test \"the key\" {\n    console U1 contains \"ready\" within 5ms\n    level lamp = low\n    press SW1\n    run 1ms\n    level lamp = high\n    \
                        release SW1\n    run 1ms\n    level lamp = low\n    running U1\n}\n";
            let (_, design) = design(chip, &format!("{}{}\n{test}", board(chip), added.code));
            passes(&design, 5);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
