//! An ESP32 in a project: its program to start from, built by Arduino and run
//! by esp-emu. Without these only what is written is looked at.

use cw_build::program::{self, Takes};
use cw_build::{Design, toolchain};
use cw_core::tools;

/// The nets by the names that KiCad's symbols have for the pins.
fn board(chip: &str, lamp: &str, key: &str) -> String {
    format!(
        "part {chip} {{\n    left 2 EN, 8 {lamp}, 9 {key}\n    right 1 VDD, 33 GND, 34 RXD0, 35 TXD0\n}}\nV3 = 3.3V\nU1 = {chip}\nV3 -- U1.VDD\nV3 -- U1.EN\nU1.GND -- GND\n\
         R1 = 1k\nD1 = led\nU1.{lamp} -- lamp -- R1 -- D1.A\nD1.K -- GND\nSW1 = button\nU1.{key} -- key -- SW1 -- GND\n"
    )
}

#[test]
fn a_chip_gets_a_sketch_to_start_from() {
    // One with each kind of processor.
    let all = [("esp32c3", "ESP32-C3", "GPIO4", "GPIO5"), ("esp32", "ESP32", "IO4", "IO5")];
    std::thread::scope(|scope| {
        for (chip, name, lamp, key) in all {
            scope.spawn(move || {
                let folder = std::env::temp_dir().join(format!("cw-esp-{chip}-{}", std::process::id()));
                std::fs::create_dir_all(&folder).unwrap();
                let entry = folder.join("main.ecl");
                let open = |code: &str| {
                    std::fs::write(&entry, code).unwrap();
                    Design::open_unrouted(&entry)
                };
                let first = open(&board(chip, lamp, key));
                let lowered = first.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", first.problems));
                let chips = program::chips(lowered);
                assert!(chips.len() == 1 && matches!(chips[0].takes, Takes::Micro(_)) && chips[0].family() == name, "{chips:?}");
                let added = program::add(lowered, &chips[0], &folder, None).unwrap();
                assert_eq!(added.code, "firmware U1 \"firmware/build/firmware.ino.merged.bin\"");
                let text = |name: &str| &added.files.iter().find(|(file, _)| file.ends_with(name)).unwrap().1;
                assert!(text("pins.h").contains("#define PIN_LAMP 4  // lamp\n"), "{}", text("pins.h"));
                assert!(text("sketch.yaml").ends_with(&format!("default_fqbn: esp32:esp32:{chip}\n")));
                // As one would go on with it.
                let main = text("firmware.ino").replace("void setup() {\n", "void setup() {\n    pinMode(PIN_LAMP, OUTPUT);\n    pinMode(PIN_KEY, INPUT_PULLUP);\n");
                let main = main.replace("    delay(100);\n", "    digitalWrite(PIN_LAMP, !digitalRead(PIN_KEY));\n");
                program::write(&folder, &added.files).unwrap();
                let source = folder.join("firmware/firmware.ino");
                std::fs::write(&source, main.replace("digitalRead", "digitalLook")).unwrap();
                let recipe = toolchain::recipe(&folder.join("firmware/build/firmware.ino.merged.bin")).unwrap();
                assert_eq!((recipe.how, &recipe.source), (toolchain::How::Arduino, &folder.join("firmware")));
                if [tools::ARDUINO, tools::ARDUINO_ESP32, tools::ESP_EMU].iter().all(|tool| tools::place(tool).is_some()) {
                    // An error has its place in the sketch.
                    let built = toolchain::build(&recipe);
                    assert!(built.told.is_err() && built.problems.iter().any(|problem| problem.is_error && problem.line == 11), "{built:?}");
                    std::fs::write(&source, main).unwrap();
                    toolchain::build(&recipe).told.unwrap_or_else(|why| panic!("{chip}: {why}"));
                    let test = "test \"the key\" {\n    console U1 contains \"ready\" within 300ms\n    level lamp = low\n    press SW1\n    run 1ms\n    \
                                level lamp = high\n    release SW1\n    run 1ms\n    level lamp = low\n    running U1\n}\n";
                    let design = open(&format!("{}{}\n{test}", board(chip, lamp, key), added.code));
                    let run = cw_build::sim::run_all(design.lowered.as_ref().unwrap(), &[], &Default::default());
                    assert!(run.error.is_none(), "{:?}", run.error);
                    assert!(run.outcomes.len() == 5 && run.outcomes.iter().all(|outcome| matches!(outcome.result, cw_doc::TestResult::Pass(_))), "{:?}", run.outcomes);
                }
                std::fs::remove_dir_all(folder).unwrap();
            });
        }
    });
}
