//! An ESP32 in a project: its program to start from, built by Arduino and run
//! by esp-emu. Without these only what is written is looked at.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cw_build::program::{self, Takes};
use cw_build::{Design, toolchain};
use cw_core::tools;
use cw_cosim::gdb::{Server, Wish};
use cw_cosim::{Circuit, Cosim, Image, Micro, Program, Runs, SECOND, Site, esp};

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

/// A project of ESP-IDF becomes one image, which runs; and a mistake in it has
/// its place.
#[test]
fn a_project_of_esp_idf_is_built_and_runs() {
    let idf = tools::place(tools::ESP_IDF);
    if idf.is_none() || tools::place(tools::ESP_EMU).is_none() {
        eprintln!("no ESP-IDF or esp-emu: not tested");
        return;
    }
    let folder = std::env::temp_dir().join(format!("cw-esp-idf-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("main")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(folder.join(name), text).unwrap();
    write("CMakeLists.txt", "cmake_minimum_required(VERSION 3.16)\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(hello)\n");
    write("main/CMakeLists.txt", "idf_component_register(SRCS main.c)\n");
    write("sdkconfig.defaults", "CONFIG_IDF_TARGET=\"esp32c3\"\n");
    write("main/main.c", "#include <stdio.h>\n\nvoid app_main(void) {\n    printf(\"by idf\\n\")\n}\n");
    let file = folder.join("build/merged-binary.bin");
    let recipe = toolchain::recipe(&file).unwrap();
    assert_eq!((recipe.how, &recipe.source), (toolchain::How::Idf, &folder));
    let wrong = toolchain::build(&recipe);
    assert!(wrong.told.is_err(), "{wrong:?}");
    let first = wrong.problems.iter().find(|problem| problem.is_error).unwrap_or_else(|| panic!("{wrong:?}"));
    assert!(first.path.ends_with("main/main.c") && first.line == 4, "{first:?}");
    write("main/main.c", "#include <stdio.h>\n\nvoid app_main(void) {\n    printf(\"by idf\\n\");\n}\n");
    assert_eq!(toolchain::build(&recipe).told.unwrap(), "Built merged-binary.bin");
    assert!(cw_build::debug::symbols(&file).ends_with("build/hello.elf"));

    let mut cosim = alone("esp32c3", &file, &folder);
    cosim.run(SECOND / 2).unwrap();
    let said: String = cosim.said().iter().map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect();
    assert!(said.contains("by idf"), "{said}");
    drop(cosim);
    std::fs::remove_dir_all(folder).unwrap();
}

/// The chip with its program, and nothing else on the board.
fn alone(name: &str, file: &std::path::Path, folder: &std::path::Path) -> Cosim {
    let chip = esp::Chip::of(name).unwrap();
    let board = esp::Board::new(chip, &Image::read(file).unwrap(), &folder.join("cache")).unwrap();
    let code = "part mcu {\n left 1 IO8, 2 IO9\n right 3 VDD, 4 GND\n}\nV3 = 3.3V\nU1 = mcu\nV3 -- U1.VDD\nU1.GND -- GND\n";
    let lowered = cw_doc::lower(&cw_lang::parse(code).0).unwrap();
    let site = Site { chip: Some(Micro::Esp(chip)), ..Site::from("U1") };
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &[site]).unwrap();
    Cosim::new(circuit, &[Program { reference: "U1".into(), runs: Runs::Esp(Box::new(board)) }], None, false).unwrap()
}

/// What the debugger looks into: the same as `debug.c` of the others, and a
/// second task, which is on the other core where there is one.
const LOOKED_INTO: &str = "struct point { int x, y; };
volatile int total;
volatile unsigned turns;
volatile struct point place = {3, 4};

__attribute__((noinline)) int add(int step) {
    total += step;
    return total;
}

__attribute__((noinline)) void turn() {
    turns++;
}

static void other(void *) {
    while (1) {
        turn();
        delay(1);
    }
}

void setup() {
    xTaskCreatePinnedToCore(other, \"other\", 4096, nullptr, 1, nullptr, 0);
    Wire.begin(SDA, SCL);
}

void loop() {
    static int step = 0;
    place.x = add(++step);
    // While this is on its way the chip cannot be looked into.
    Wire.beginTransmission(0x21);
    Wire.write(1);
    Wire.endTransmission();
}
";

/// Espressif's own GDB at a program that Arduino has built.
#[test]
fn a_debugger_looks_into_it() {
    if ![tools::ARDUINO, tools::ARDUINO_ESP32, tools::ESP_EMU].iter().all(|tool| tools::place(tool).is_some()) {
        return;
    }
    std::thread::scope(|scope| {
        for (chip, port) in [("esp32c3", 3500), ("esp32", 3520), ("esp32s3", 3540), ("esp32s2", 3560)] {
            scope.spawn(move || looks_into(chip, port));
        }
    });
}

fn looks_into(name: &str, port: u16) {
    let folder = std::env::temp_dir().join(format!("cw-esp-debug-{name}-{}", std::process::id()));
    let sketch = folder.join("app");
    std::fs::create_dir_all(&sketch).unwrap();
    std::fs::write(sketch.join("app.ino"), format!("#include <Wire.h>\n{LOOKED_INTO}")).unwrap();
    std::fs::write(sketch.join("sketch.yaml"), format!("default_fqbn: esp32:esp32:{name}\n")).unwrap();
    let file = sketch.join("build/app.ino.merged.bin");
    toolchain::build(&toolchain::recipe(&file).unwrap()).told.unwrap();

    let mut cosim = alone(name, &file, &folder);
    cosim.run(SECOND / 5).unwrap();

    let mut server = Server::listen("U1", port).unwrap();
    let address = server.address().unwrap().to_string();
    let line = cw_build::debug::line(&file, &address);
    assert!(line.contains("app.ino.elf") && line.contains("-elf-gdb"), "{line}");
    // On an Xtensa a breakpoint at a function is before it has its arguments.
    let inside = "break app.ino:8";
    let spare = if matches!(name, "esp32c3") { "$t6" } else { "$sar" };
    let [set, show, restore] = [format!("set {spare} = 21"), format!("print {spare}"), format!("set {spare} = $kept")];
    let keep = format!("set $kept = {spare}");
    let commands = [
        inside, "continue", &keep, &set, "stepi", "maintenance flush register-cache", &show, &restore, "print step", "print total", "print place", "next", "print total", "finish", "stepi", "stepi", "print $pc != 0",
        "delete", "set variable total = 1000000", "set variable place.y = 77", inside, "continue", "print total", "print place.y", "backtrace",
        "delete", "break turn", "continue", "print turns > 0", "info threads", "delete", "monitor reset", "break setup", "continue", "print total",
        "backtrace", "detach",
    ];
    let mut call = Command::new(cw_build::debug::debugger(&file));
    call.args(["-nx", "-batch", "-ex", "set confirm off", "-ex", "set remotetimeout 20", "-ex", &format!("target remote {address}")]);
    call.args(commands.iter().flat_map(|command| ["-ex", command])).arg(cw_build::debug::symbols(&file));
    let mut child = call.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let (mut out, mut errors) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    let all = std::thread::spawn(move || {
        let mut text = String::new();
        out.read_to_string(&mut text).unwrap();
        errors.read_to_string(&mut text).unwrap();
        text
    });
    let start = Instant::now();
    while child.try_wait().unwrap().is_none() {
        if start.elapsed() > Duration::from_secs(40) {
            child.kill().unwrap();
            panic!("{name}: GDB does not end:\n{}", all.join().unwrap());
        }
        let wait = if server.halts() { Duration::from_millis(5) } else { Duration::ZERO };
        if server.serve(&mut cosim, wait) == Wish::Reset {
            cosim.reset();
        }
        if !server.halts() {
            cosim.run(cosim.now() + SECOND / 10_000).unwrap();
            server.tell(&mut cosim);
        }
    }
    server.serve(&mut cosim, Duration::ZERO);
    let text = all.join().unwrap();
    println!("## {name} in {:.1} s\n{text}", start.elapsed().as_secs_f64());
    let values: Vec<&str> = text.lines().filter(|line| line.starts_with('$')).filter_map(|line| Some(line.split_once(" = ")?.1)).collect();
    assert_eq!(values[0], "21", "{name}: {text}");
    let values = &values[1..];
    let number = |index: usize| values[index].parse::<i64>().unwrap();
    assert_eq!(number(1), number(0) * (number(0) - 1) / 2, "{name}: {text}");
    assert!(values[2].ends_with("y = 4}"), "{name}: {text}");
    assert_eq!(number(3), number(1) + number(0), "{name}: {text}");
    assert!(text.contains("Value returned is") && values.contains(&"77") && text.contains("loop () at"), "{name}: {text}");
    assert_eq!(text.contains("Core 1"), matches!(name, "esp32" | "esp32s3"), "{name}: {text}");
    assert_eq!(values.last(), Some(&"0"), "{name}: {text}");
    // And it runs on without the debugger.
    let now = cosim.now();
    cosim.run(now + SECOND / 100).unwrap();
    assert!(!server.has_debugger() && cosim.now() >= now + SECOND / 100 && cosim.halted("U1").is_none());
    drop(cosim);
    std::fs::remove_dir_all(folder).unwrap();
}
