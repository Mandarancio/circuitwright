//! Tests over time of boards whose chip runs its real firmware. The programs
//! are those of `cw-cosim`, for both chips.

use cw_build::sim::run_all;
use cw_build::{Design, Settings};
use cw_doc::{Outcome, TestResult};

const BOARD: &str = "part mcu {
    left   1 GPIO0, 2 GPIO1, 3 GPIO4, 4 GPIO5, 5 GPIO14, 6 GPIO15
    right  7 GPIO25, 10 RUN
    top    8 IOVDD
    bottom 9 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.IOVDD
U1.GND -- GND
R1 = 1k
D1 = led
U1.GPIO25 -- light -- R1 -- D1.A
D1.K -- GND
R2 = 10k
SW1 = button
V3 -- R2 -- key -- SW1 -- GND
key -- U1.GPIO14
R4 = 1k
C1 = 10uF
U1.GPIO15 -- wave -- R4 -- smooth -- C1 -- GND
";

fn outcomes(chip: &str, program: &str, steps: &str) -> Vec<Outcome> {
    let folder = std::env::temp_dir().join(format!("cw-firmware-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let source = format!("{}/../cw-cosim/tests/firmware/{chip}/{program}.elf", env!("CARGO_MANIFEST_DIR"));
    let _ = std::fs::copy(source, folder.join("app.elf"));
    let code = format!("{BOARD}firmware U1 \"app.elf\"\ntest \"t\" {{\n{steps}\n}}\n");
    std::fs::write(folder.join("main.ecl"), code).unwrap();
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    assert!(design.lowered.is_some(), "{:?}", design.problems);
    let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
    std::fs::remove_dir_all(&folder).unwrap();
    run.outcomes
}

fn passes(program: &str, steps: &str) {
    for chip in ["rp2040", "rp2350"] {
        let outcomes = outcomes(chip, program, steps);
        assert!(!outcomes.is_empty());
        for outcome in outcomes {
            assert!(matches!(outcome.result, TestResult::Pass(_)), "{chip}: {outcome:?}");
        }
    }
}

/// What each check says that fails, on the RP2350.
fn fails(program: &str, steps: &str) -> Vec<String> {
    let told = |outcome: Outcome| match outcome.result {
        TestResult::Pass(_) => None,
        TestResult::Fail { wanted, .. } => Some(format!("{wanted}: {}", outcome.note.unwrap_or_default())),
        TestResult::Skipped(why) => Some(format!("skipped: {why}")),
    };
    outcomes("rp2350", program, steps).into_iter().filter_map(told).collect()
}

/// Not a test: what the others start as ngspice's process.
#[test]
fn worker() {
    if std::env::var_os(cw_cosim::analog::MEANT).is_some() {
        let _ = cw_build::worker::work();
    }
}

/// A PWM through a filter to the converter, and on a resistor that it heats.
const ANALOG: &str = "part mcu {
    left   1 GPIO0, 2 GPIO2, 3 GPIO26
    right  10 RUN
    top    8 IOVDD
    bottom 9 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.IOVDD
U1.GND -- GND
firmware U1 \"app.elf\"
R1 = 10k
C1 = 100nF
U1.GPIO2 -- pwm -- R1 -- filtered -- C1 -- GND
filtered -- U1.GPIO26
R2 = 680 ThetaJA=200
C2 = 100nF
V3 -- C2 -- GND
pwm -- R2 -- GND
";

/// The project of that, which is to be removed.
fn analog(code: &str) -> std::path::PathBuf {
    cw_cosim::analog::worker_arguments(&["--exact", "worker", "--nocapture", "--test-threads=1"]);
    let folder = std::env::temp_dir().join(format!("cw-firmware-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let source = format!("{}/../cw-cosim/tests/firmware/rp2350/adc.elf", env!("CARGO_MANIFEST_DIR"));
    std::fs::copy(source, folder.join("app.elf")).unwrap();
    std::fs::write(folder.join("main.ecl"), format!("{ANALOG}{code}")).unwrap();
    folder
}

#[test]
fn the_converter_and_the_heat_of_a_pwm_are_checked() {
    // The pin has 40 ohms, so 3.12 V of its 3.3 V are on the 680 ohms. Held at
    // 1.65 V it is on for 53 % of the time: 7.56 mW, and 1.5 degrees more with
    // 200 °C/W.
    let folder = analog(
        "simulate {\n    analog filtered\n}\ntest \"t\" {\n run 36ms\n console U1 contains \"quarter\"\n voltage filtered = 780mV +- 50mV\n\
         run 124ms\n console U1 contains \"held\"\n voltage filtered = 1.65V +- 50mV\n\
         run 10ms\n power R2 = 7.56mW +- 5%\n temperature R2 > 26.3C\n temperature R2 < 26.6C\n running U1\n}\n",
    );
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    assert!(design.problems.is_empty(), "{:?}", design.problems);
    let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
    std::fs::remove_dir_all(&folder).unwrap();
    for outcome in run.outcomes {
        match &outcome.result {
            TestResult::Pass(_) => {}
            TestResult::Skipped(why) if why.contains("libngspice") => return,
            _ => panic!("{outcome:?}"),
        }
    }
}

#[test]
fn the_converter_reads_live() {
    let folder = analog("project \"p\" {\n    simulate {\n        analog filtered\n    }\n}\n");
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    let live = cw_build::live::Live::start(design.lowered.unwrap_or_else(|| panic!("{:?}", design.problems)));
    live.speed(None);
    live.watch(vec!["filtered".into()]);
    let start = std::time::Instant::now();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let state = live.state();
        if state.error.as_ref().is_some_and(|error| error.contains("libngspice")) {
            break;
        }
        assert!(start.elapsed().as_secs() < 60, "{:?} {:?}", state.said, state.error);
        if state.said.values().any(|said| said.contains("held")) {
            eprintln!("live at {:.2} of real time", state.speed);
            assert!((state.volts["filtered"].unwrap() - 1.65).abs() < 0.06, "{:?}", state.volts);
            assert!(state.traces["filtered"].len() > 100);
            break;
        }
    }
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn a_net_that_cannot_be_analog_is_told() {
    let folder = analog("simulate {\n    analog filtred\n}\n");
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    std::fs::remove_dir_all(&folder).unwrap();
    assert!(design.problems.iter().any(|problem| problem.message.contains("filtred")), "{:?}", design.problems);
}

#[test]
fn a_bouncing_button_turns_the_light_on_once() {
    passes(
        "button",
        "run 50ms\nconsole U1 contains \"ready\"\nlevel light = low\n\
         press SW1 bounce 5ms\nlevel light = high within 40ms\nrelease SW1 bounce 5ms\nrun 60ms\n\
         count light rising = 1\nconsole U1 contains \"press 1\"\ncurrent D1 > 1mA\nrunning U1\nrepeat 5",
    );
}

#[test]
fn the_console_is_read_on_from_where_it_was() {
    let steps = "run 50ms\npress SW1\nrun 50ms\nrelease SW1\nrun 50ms\npress SW1\nrun 50ms\n\
        console U1 contains \"press\"\nconsole U1 contains \"press\"\nconsole U1 contains \"press\"\nconsole U1 contains \"ready\"";
    let told = fails("button", steps);
    assert_eq!(told.len(), 2, "{told:?}");
    assert!(told[0].starts_with("\"press\" on the console: "), "{told:?}");
}

#[test]
fn text_is_sent_and_answered() {
    passes("echo", "run 20ms\nsend U1 \"hello\"\nconsole U1 contains \"HELLO\" within 20ms");
}

/// The chip's PWM through a real filter, on ngspice.
#[test]
fn pwm_is_filtered() {
    passes("pwm", "run 100ms\nfrequency wave = 1kHz +- 0.1%\nduty wave = 25% +- 0.2%\nvoltage smooth = 825mV +- 5%");
}

#[test]
fn something_is_done_when_the_firmware_says_so() {
    passes(
        "crash",
        "when console U1 contains \"ready\" { send U1 \"p\" }\nrun 30ms\nconsole U1 contains \"out of paper\"",
    );
    // The light blinks every 100 ms.
    passes(
        "blink",
        "when level light = high { press SW1 bounce 1ms }\nlevel key = low within 150ms\n\
         delay light rising to key falling < 200us\nrun 1ms\nlevel key = low",
    );
    let told = fails("blink", "press SW1\nwhen level light = high { release SW1 }\nrun 250ms\nlevel key = high");
    assert_eq!(told.len(), 0, "{told:?}");
}

#[test]
fn a_crash_fails_the_test() {
    let told = fails("crash", "run 20ms\nrunning U1\nsend U1 \"p\"\nrun 20ms\nrunning U1\nconsole U1 contains \"out of paper\"");
    assert_eq!(told.len(), 1, "{told:?}");
    assert!(told[0].contains("breakpoint") && told[0].contains("after 2"), "{told:?}");
}

#[test]
fn what_cannot_run_says_why() {
    let told = fails("missing", "run 1ms\nlevel light = low");
    assert!(told[0].contains("app.elf"), "{told:?}");
    let told = fails("blink", "run 1ms\nconsole R1 contains \"x\"");
    assert!(told[0].contains("`R1` has no firmware"), "{told:?}");
}

/// Waits for something, but not forever.
fn until(what: &str, mut is_so: impl FnMut() -> bool) {
    let start = std::time::Instant::now();
    while !is_so() {
        assert!(start.elapsed().as_secs() < 20, "still not: {what}");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn the_firmware_runs_live() {
    let folder = std::env::temp_dir().join(format!("cw-live-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let firmware = concat!(env!("CARGO_MANIFEST_DIR"), "/../cw-cosim/tests/firmware");
    let built = |name: &str| std::fs::copy(format!("{firmware}/rp2350/{name}.elf"), folder.join("app.elf")).unwrap();
    built("button");
    std::fs::write(folder.join("main.ecl"), format!("{BOARD}firmware U1 \"app.elf\"\n")).unwrap();
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    let live = cw_build::live::Live::start(design.lowered.clone().unwrap());
    let said = |text: &str| live.state().said.get("U1").is_some_and(|said| said.contains(text));
    live.speed(None);
    live.watch(vec!["light".into()]);
    until("ready", || said("ready") && live.state().time > 0.05);
    assert!(!live.state().contacts["SW1"]);
    assert!(live.state().lamps["D1"] < 1e-6);

    live.contact("SW1", true);
    until("pressed", || said("press 1") && live.state().contacts["SW1"]);
    until("the light", || live.state().lamps["D1"] > 1e-3);
    let trace = live.state().traces["light"].clone();
    assert!(trace.iter().any(|(_, volts)| volts.is_some_and(|volts| volts > 3.0)), "{trace:?}");
    assert_eq!(live.state().volts["GND"], Some(0.0));

    // Stopped, the chip drives nothing, and it starts anew.
    live.power("U1", false);
    until("the dark", || live.state().off.contains("U1") && live.state().lamps["D1"] < 1e-6);
    live.take_said();
    live.power("U1", true);
    until("the start", || said("ready") && live.state().off.is_empty());

    // At its own speed, or not at all.
    live.speed(Some(0.0));
    std::thread::sleep(std::time::Duration::from_millis(60));
    let still = live.state().time;
    std::thread::sleep(std::time::Duration::from_millis(60));
    assert_eq!(live.state().time, still);
    live.speed(Some(1.0));
    let (start, before) = (std::time::Instant::now(), live.state().time);
    until("a second", || live.state().time > before + 1.0);
    assert!(start.elapsed().as_secs_f64() > 0.95, "{:?}", start.elapsed());

    // Built anew, it is loaded anew, and what cannot be read is told.
    built("echo");
    until("the new program", || live.state().loads == 1);
    live.speed(None);
    // What comes before it has set its port up is lost.
    until("its answer", || {
        live.send("U1", "again");
        said("AGAIN")
    });
    std::fs::write(folder.join("app.elf"), "broken").unwrap();
    until("the error", || live.state().error.is_some());
    assert!(live.state().error.as_ref().unwrap().contains("no ELF"));
    drop(live);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// Asks a server for GDB, and hears until an answer has `end`.
fn ask(stream: &mut std::net::TcpStream, packet: &str, end: &str) -> String {
    use std::io::{Read, Write};
    let sum = packet.bytes().fold(0u8, u8::wrapping_add);
    stream.write_all(format!("${packet}#{sum:02x}").as_bytes()).unwrap();
    let (mut heard, mut some) = (String::new(), [0; 1024]);
    while !heard.contains(end) {
        let count = stream.read(&mut some).unwrap();
        assert!(count > 0, "it has gone after {heard}");
        heard += &String::from_utf8_lossy(&some[..count]);
    }
    heard
}

/// While a debugger has stopped a chip, no time passes on the board.
#[test]
fn a_debugger_stops_the_live_board() {
    let folder = std::env::temp_dir().join(format!("cw-debug-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let firmware = concat!(env!("CARGO_MANIFEST_DIR"), "/../cw-cosim/tests/firmware");
    let built = |name: &str| std::fs::copy(format!("{firmware}/rp2350/{name}.elf"), folder.join("app.elf")).unwrap();
    built("debug");
    std::fs::write(folder.join("main.ecl"), format!("{BOARD}firmware U1 \"app.elf\"\n")).unwrap();
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    let live = cw_build::live::Live::start(design.lowered.clone().unwrap());
    until("time", || live.state().time > 0.02);
    assert!(live.state().debug.is_empty(), "nobody has asked for it");
    live.debug(Some(3500));
    until("the server", || !live.state().debug.is_empty());
    let address = live.state().debug["U1"].address.clone();
    assert!(address.starts_with("127.0.0.1:"), "{address}");
    let mut stream = std::net::TcpStream::connect(&address).unwrap();
    stream.set_read_timeout(Some(std::time::Duration::from_secs(20))).unwrap();
    ask(&mut stream, "?", "$T05thread");
    until("the stop", || live.state().debug["U1"].halted);
    let still = live.state().time;
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert_eq!(live.state().time, still);
    // A step, and on.
    ask(&mut stream, "vCont;s:1", "$T05thread:1");
    {
        use std::io::Write;
        stream.write_all(b"$c#63").unwrap();
    }
    until("time again", || live.state().time > still + 0.05);
    assert!(!live.state().debug["U1"].halted);
    // A program that is built anew is not the one that it knows.
    built("button");
    until("the new program", || live.state().loads == 1 && !live.state().debug["U1"].connected);
    live.debug(None);
    until("the end", || live.state().debug.is_empty());
    assert!(std::net::TcpStream::connect(&address).is_err());
    drop(live);
    std::fs::remove_dir_all(&folder).unwrap();
}

const SENSOR: &str = "part mcu {
    left  1 GPIO4, 2 GPIO5
    right 3 IOVDD, 4 GND
}
part sensor {
    left  1 SDA, 2 SCL
    right 3 VDD, 4 GND
}
V3 = 3.3V
U1 = mcu
U2 = sensor
V3 -- U1.IOVDD
V3 -- U2.VDD
U1.GND -- GND
U2.GND -- GND
R1, R2 = 4.7k
V3 -- R1 -- sda
V3 -- R2 -- scl
U1.GPIO4 -- sda -- U2.SDA
U1.GPIO5 -- scl -- U2.SCL
firmware U1 \"app.elf\"
behaviour U2 \"tmp.toml\"
";

const MODEL: &str = "[i2c]\naddress = 0x48\n[input.temperature]\nunit = \"C\"\nrange = [-40, 125]\nstart = 25\n\
    [register.0]\nbits = 16\nread = \"temperature / 0.0078125\"\n";

fn sensor(model: &str, code: &str) -> (std::path::PathBuf, Design) {
    let folder = std::env::temp_dir().join(format!("cw-sensor-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let source = format!("{}/../cw-cosim/tests/firmware/rp2350/scan.elf", env!("CARGO_MANIFEST_DIR"));
    std::fs::copy(source, folder.join("app.elf")).unwrap();
    std::fs::write(folder.join("tmp.toml"), model).unwrap();
    std::fs::write(folder.join("main.ecl"), format!("{SENSOR}{code}")).unwrap();
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    (folder, design)
}

#[test]
fn a_test_sets_what_a_sensor_measures() {
    let code = "test \"warm\" {\n set U2 temperature 100C\n console U1 contains \"found 48\" within 100ms\n \
        console U1 contains \"3200\" within 100ms\n level sda = high\n}\n\
        test \"as it starts\" {\n console U1 contains \"0c80\" within 100ms\n}\n\
        test \"too hot\" {\n set U2 temperature 200C\n running U1\n}\n\
        test \"no such thing\" {\n set U2 pressure 1\n running U1\n}\n";
    let (folder, design) = sensor(MODEL, code);
    assert!(design.problems.iter().all(|problem| !problem.message.contains("model")), "{:?}", design.problems);
    let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
    std::fs::remove_dir_all(&folder).unwrap();
    let said: Vec<String> = run.outcomes.iter().map(|outcome| format!("{:?}", outcome.result)).collect();
    assert!(said[..4].iter().all(|said| said.starts_with("Pass")), "{said:?}");
    assert!(said[4].contains("goes from -40 to 125"), "{said:?}");
    assert!(said[5].contains("measures no `pressure`, only temperature"), "{said:?}");
}

#[test]
fn a_wrong_model_is_told_in_the_code() {
    let told = |model: &str| {
        let (folder, design) = sensor(model, "");
        std::fs::remove_dir_all(&folder).unwrap();
        // The board has no capacitors either.
        let of_model = design.problems.iter().filter(|problem| !problem.message.contains("no capacitor"));
        let messages: Vec<String> = of_model.map(|problem| problem.message.clone()).collect();
        messages.join("\n")
    };
    assert!(told(&MODEL.replace("0x48", "0x48\nsda = \"DATA\"")).contains("`U2` has no pin `DATA`; it has SDA, SCL"));
    assert!(told(&MODEL.replace("temperature / ", "temp / ")).contains("temp"));
    assert_eq!(told(MODEL), "");
}

#[test]
fn a_sensor_is_set_while_it_runs() {
    let (folder, design) = sensor(MODEL, "");
    let live = cw_build::live::Live::start(design.lowered.unwrap_or_else(|| panic!("{:?}", design.problems)));
    live.feel("U2", "temperature", 50.0);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    while !live.state().said.get("U1").is_some_and(|said| said.contains("1900\n")) {
        assert!(std::time::Instant::now() < until, "{:?}", *live.state());
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let state = live.state().clone();
    let sense = &state.senses[&("U2".to_string(), "temperature".to_string())];
    assert_eq!((sense.value, sense.unit.as_str()), (50.0, "C"));
    let passed = &state.passed;
    assert!(passed["U2"].ends_with("read 48: 19 00\n") && passed["U1"].contains("read 49: no answer\n"), "{passed:?}");
    drop(live);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_models_in_the_guide_are_read() {
    let guide = include_str!("../../../docs/models.md");
    let models: Vec<&str> = guide.split("```toml\n").skip(1).map(|rest| rest.split("```").next().unwrap()).collect();
    assert_eq!(models.len(), 5);
    for model in models {
        cw_cosim::Model::parse(model).unwrap_or_else(|why| panic!("{why}\n{model}"));
    }
}

/// The real firmware of the example, and the model that it reads.
#[test]
fn the_thermostat_heats_when_it_is_cold() {
    let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/thermostat/main.ecl");
    let design = Design::open_unrouted(&entry);
    let run = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default());
    assert_eq!(run.outcomes.len(), 13);
    for outcome in &run.outcomes {
        assert!(matches!(outcome.result, TestResult::Pass(_)), "{outcome:?}");
    }
}

#[test]
fn a_test_looks_at_the_bus() {
    let code = "test \"asked\" {\n set U2 temperature 100C\n bus U1 contains \"read 47: no answer\" within 50ms\n \
        bus U2 contains \"write 48: 00\" within 100ms\n bus U2 contains \"READ 48: 32 00\"\n bus U2 contains \"read 48\"\n}\n\
        test \"when\" {\n when bus U2 contains \"read 48\" { set U2 temperature 0C }\n console U1 contains \"0000\" within 100ms\n}\n\
        test \"no bus\" {\n bus R1 contains \"00\" within 1ms\n}\n\
        test \"never\" {\n when bus R1 contains \"00\" { set U2 temperature 0C }\n run 1ms\n running U1\n}\n";
    let (folder, design) = sensor(MODEL, code);
    let run = run_all(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems)), &[], &Settings::default());
    std::fs::remove_dir_all(&folder).unwrap();
    let said: Vec<String> = run.outcomes.iter().map(|outcome| format!("{:?} {:?}", outcome.result, outcome.note)).collect();
    assert!([0, 1, 2, 4].iter().all(|index: &usize| said[*index].starts_with("Pass")), "{said:#?}");
    // Each looks at what came after the one before.
    assert!(said[3].starts_with("Fail") && said[3].contains("on the bus") && said[3].contains("no more transfer"), "{said:#?}");
    assert!(said[5..].iter().all(|said| said.contains("the bus of `R1` is not followed")), "{said:#?}");
}
