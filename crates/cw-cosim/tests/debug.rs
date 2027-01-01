//! GDB itself at the programs of each kind of chip. What is not installed is
//! not tested.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use cw_cosim::gdb::{Server, Wish};
use cw_cosim::{Circuit, Cosim, Image, Micro, Program, Runs, SECOND, Site, avr, stm32};
use cw_core::tools;

const US: u64 = SECOND / 1_000_000;

/// The chip and its program, with nothing else on the board.
fn board(program: &str) -> Option<Cosim> {
    let folder = format!("{}/tests/firmware", env!("CARGO_MANIFEST_DIR"));
    let image = Image::read(format!("{folder}/{program}.elf").as_ref()).unwrap();
    let cache = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("debug");
    let (chip, runs) = match program {
        _ if program.starts_with("avr/") => {
            [tools::SIMAVR, tools::COMPILER].iter().all(|tool| tools::place(tool).is_some()).then_some(())?;
            let chip = avr::Chip::of("atmega328p").unwrap();
            let board = avr::Board::new(chip, &image, 16e6, &cache).unwrap();
            (Some(Micro::Avr(chip)), Runs::Avr(Box::new(board)))
        }
        _ if program.starts_with("stm32/") => {
            tools::place(tools::RENODE)?;
            let chip = stm32::Chip::of(if program.ends_with("f4") { "STM32F401CC" } else { "STM32F030C8" }).unwrap();
            let board = stm32::Board::new(chip, &image, None, &cache).unwrap();
            (Some(Micro::Stm32(chip)), Runs::Stm32(Box::new(board)))
        }
        _ => (None, Runs::Firmware(image)),
    };
    let code = "part mcu {\n left 1 GPIO0, 2 PB0\n right 3 IOVDD, 4 VCC, 5 VDD, 6 GND, 7 VSS\n}\nV3 = 3.3V\nU1 = mcu\n\
        V3 -- U1.IOVDD\nV3 -- U1.VCC\nV3 -- U1.VDD\nU1.GND -- GND\nU1.VSS -- GND\n";
    let lowered = cw_doc::lower(&cw_lang::parse(code).0).unwrap();
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &[Site { chip, ..Site::from("U1") }]).unwrap();
    Some(Cosim::new(circuit, &[Program { reference: "U1".into(), runs }], None, false).unwrap())
}

/// A GDB that knows all these chips.
fn debugger() -> Option<&'static str> {
    ["gdb", "gdb-multiarch"].into_iter().find(|name| {
        let asked = Command::new(name).args(["-nx", "-batch", "-ex", "set architecture avr", "-ex", "set architecture armv6s-m"]).output();
        asked.is_ok_and(|output| !String::from_utf8_lossy(&output.stderr).contains("Undefined item"))
    })
}

/// What GDB says to these commands. Of a program it gets what the board runs.
fn gdb(program: &str, commands: &[&str]) -> Option<(Cosim, String)> {
    let (Some(debugger), Some(mut cosim)) = (debugger(), board(program)) else {
        eprintln!("{program}: something is missing: not tested");
        return None;
    };
    // To where the program is at work.
    cosim.run(20_000 * US).unwrap();
    let mut server = Server::listen("U1", 3400).unwrap();
    let mut call = Command::new(debugger);
    call.args(["-nx", "-batch", "-ex", "set confirm off", "-ex", "set remotetimeout 20"]);
    call.args(["-ex", &format!("target remote {}", server.address().unwrap())]);
    call.args(commands.iter().flat_map(|command| ["-ex", command]));
    call.arg(format!("{}/tests/firmware/{program}.elf", env!("CARGO_MANIFEST_DIR")));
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
        if start.elapsed() > Duration::from_secs(25) {
            child.kill().unwrap();
            panic!("{program}: GDB does not end:\n{}", all.join().unwrap());
        }
        let wait = if server.halts() { Duration::from_millis(5) } else { Duration::ZERO };
        if server.serve(&mut cosim, wait) == Wish::Reset {
            cosim.reset();
        }
        if !server.halts() {
            cosim.run(cosim.now() + 100 * US).unwrap();
            server.tell(&mut cosim);
        }
    }
    server.serve(&mut cosim, Duration::ZERO);
    assert!(!server.has_debugger());
    Some((cosim, all.join().unwrap()))
}

/// What is printed as `$n = …`.
fn values(text: &str) -> Vec<&str> {
    text.lines().filter(|line| line.starts_with('$')).filter_map(|line| Some(line.split_once(" = ")?.1)).collect()
}

fn a_program_is_looked_into(program: &str) {
    let commands = [
        "break add",
        "continue",
        "print step",
        "print total",
        "print place",
        "next",
        "print total",
        "finish",
        "stepi",
        "stepi",
        "print $pc != 0",
        "delete",
        "set variable total = 1000000",
        "set variable place.y = 77",
        "break add",
        "continue",
        "print total",
        "print place.y",
        "backtrace",
        "detach",
    ];
    let Some((mut cosim, text)) = gdb(program, &commands) else { return };
    println!("{text}");
    let values = values(&text);
    let number = |index: usize| values[index].parse::<i64>().unwrap();
    // An `int` of an AVR has 16 bits.
    let low = |value: i64| value.rem_euclid(65536);
    assert_eq!(low(number(1)), low(number(0) * (number(0) - 1) / 2), "{program}: {text}");
    assert!(values[2].ends_with("y = 4}"), "{program}: {text}");
    assert_eq!(low(number(3)), low(number(1) + number(0)), "{program}: {text}");
    assert!(text.contains("Value returned is"), "{program}: {text}");
    assert!(values.contains(&"77") && text.contains("main () at"), "{program}: {text}");
    // And it runs on without the debugger.
    let now = cosim.now();
    cosim.run(now + 1000 * US).unwrap();
    assert!(cosim.now() >= now + 1000 * US && cosim.halted("U1").is_none());
}

#[test]
fn a_program_of_an_rp2040() {
    a_program_is_looked_into("rp2040/debug");
}

#[test]
fn a_program_of_an_rp2350() {
    a_program_is_looked_into("rp2350/debug");
}

#[test]
fn a_program_of_an_avr() {
    a_program_is_looked_into("avr/debug");
}

#[test]
fn a_program_of_an_stm32f4() {
    a_program_is_looked_into("stm32/debug-f4");
}

#[test]
fn a_program_of_an_stm32f0() {
    a_program_is_looked_into("stm32/debug-f0");
}

/// After a reset the program begins anew, and stops where it is asked to.
#[test]
fn a_reset_begins_anew() {
    for program in ["rp2040/debug", "rp2350/debug", "avr/debug", "stm32/debug-f4", "stm32/debug-f0"] {
        let commands = ["break add", "continue", "monitor reset", "continue", "print step", "print total"];
        let Some((_, text)) = gdb(program, &commands) else { continue };
        assert_eq!(values(&text), ["1", "0"], "{program}: {text}");
    }
}

/// It stops where a variable has changed, and at breakpoints on the way.
#[test]
fn a_variable_is_watched() {
    for program in ["rp2040/debug", "avr/debug", "stm32/debug-f4"] {
        let commands = ["break add", "continue", "delete", "watch total", "continue", "delete", "watch place.x", "break turn", "continue"];
        let Some((_, text)) = gdb(program, &commands) else { continue };
        println!("{text}");
        let changes = if program.starts_with("rp") { 1 } else { 2 };
        assert!(text.matches("Old value = ").count() >= changes, "{program}: {text}");
    }
}

/// A step out of a sleep ends when something wakes the chip.
#[test]
fn a_program_asleep_is_stopped_and_goes_on() {
    for program in ["rp2040/blink", "rp2350/blink"] {
        let commands = ["print $pc != 0", "stepi", "print $pc != 0", "stepi", "print $pc != 0"];
        let Some((_, text)) = gdb(program, &commands) else { continue };
        assert_eq!(values(&text), ["1", "1", "1"], "{program}: {text}");
    }
}

/// Ctrl+C stops a chip that sleeps until a button is pressed, which nobody
/// does here.
#[test]
fn a_program_that_sleeps_for_good_is_interrupted() {
    for program in ["avr/sleep", "stm32/sleep-f4"] {
        let Some(mut cosim) = board(program) else { continue };
        cosim.run(20_000 * US).unwrap();
        let mut server = Server::listen("U1", 3450).unwrap();
        let mut stream = std::net::TcpStream::connect(server.address().unwrap()).unwrap();
        let mut hear = |send: &[u8], end: &str| {
            stream.write_all(send).unwrap();
            stream.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
            let (mut heard, mut some) = (String::new(), [0; 256]);
            for _ in 0..2000 {
                server.serve(&mut cosim, Duration::ZERO);
                if !server.halts() {
                    cosim.run(cosim.now() + 100 * US).unwrap();
                    server.tell(&mut cosim);
                }
                let count = stream.read(&mut some).unwrap_or(0);
                heard += &String::from_utf8_lossy(&some[..count]);
                if heard.contains(end) {
                    return true;
                }
            }
            false
        };
        assert!(hear(b"$?#3f", "$T05"), "{program}");
        // On, and no word of a stop comes by itself.
        assert!(!hear(b"$c#63", "$T"), "{program}");
        assert!(hear(&[3], "$T02"), "{program}");
    }
}

/// Each core is a thread, and a breakpoint stops the one that comes to it.
#[test]
fn both_cores_are_threads() {
    for chip in ["rp2040", "rp2350"] {
        let commands = ["info threads", "break turn", "continue", "print $_thread", "thread 1", "print $pc != 0", "print turns > 0"];
        let Some((_, text)) = gdb(&format!("{chip}/debug"), &commands) else { return };
        println!("{text}");
        assert!(text.contains("Core 0") && text.contains("Core 1"), "{chip}: {text}");
        assert_eq!(values(&text), ["2", "1", "1"], "{chip}: {text}");
    }
}
