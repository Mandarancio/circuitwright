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
    std::thread::sleep(std::time::Duration::from_millis(100));
    live.send("U1", "again");
    until("its answer", || said("AGAIN"));
    std::fs::write(folder.join("app.elf"), "broken").unwrap();
    until("the error", || live.state().error.is_some());
    assert!(live.state().error.as_ref().unwrap().contains("no ELF"));
    drop(live);
    std::fs::remove_dir_all(&folder).unwrap();
}
