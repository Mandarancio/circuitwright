//! Firmware built with the Pico SDK, on both chips. Its source is beside it.

use cw_cosim::{Circuit, Cosim, Image, Program, Runs, SECOND, TroubleKind};

const CHIPS: [&str; 2] = ["rp2040", "rp2350"];
const MS: u64 = SECOND / 1000;

/// Pins of the chip as a part of the design itself: the tests go without
/// KiCad's libraries.
const CHIP: &str = "part mcu {
    left   1 GPIO0, 2 GPIO1, 3 GPIO4, 4 GPIO5, 5 GPIO14, 6 GPIO15
    right  7 GPIO25, 10 RUN
    top    8 IOVDD
    bottom 9 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.IOVDD
U1.GND -- GND
";

fn board(chip: &str, program: &str, code: &str) -> Cosim {
    let lowered = cw_doc::lower(&cw_lang::parse(&format!("{CHIP}{code}")).0).unwrap();
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &["U1".into()]).unwrap();
    let path = format!("{}/tests/firmware/{chip}/{program}.elf", env!("CARGO_MANIFEST_DIR"));
    let image = Image::read(path.as_ref()).unwrap();
    Cosim::new(circuit, &[Program { reference: "U1".into(), runs: Runs::Firmware(image) }], true).unwrap()
}

fn text(cosim: &mut Cosim) -> String {
    cosim.said().into_iter().map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect()
}

/// When a net goes over half of the supply, and when under it.
fn edges(cosim: &Cosim, net: &str) -> Vec<(f64, bool)> {
    let mut edges = Vec::new();
    let mut high = false;
    for (at, volts) in cosim.trace(net).unwrap() {
        let now = volts.unwrap_or(0.0) > 1.65;
        if now != high {
            edges.push((*at, now));
            high = now;
        }
    }
    edges
}

const BUTTON: &str = "R1 = 1k\nD1 = led\nR2 = 10k\nSW1 = button\nR3 = 10k\nSW2 = button\n\
    U1.GPIO25 -- light -- R1 -- D1.A\nD1.K -- GND\nV3 -- R2 -- key -- SW1 -- GND\nkey -- U1.GPIO14\n\
    V3 -- R3 -- run -- U1.RUN\nrun -- SW2 -- GND\n";

#[test]
fn a_light_blinks() {
    for chip in CHIPS {
        let mut cosim = board(chip, "blink", BUTTON);
        cosim.run(500 * MS).unwrap();
        let edges = edges(&cosim, "light");
        assert!(edges.len() >= 4, "{chip}: {edges:?}");
        for pair in edges.windows(2) {
            assert!((pair[1].0 - pair[0].0 - 0.1).abs() < 1e-4, "{chip}: {edges:?}");
        }
        // About 1.4 mA for half of the time.
        let lamps = cosim.lamps();
        assert!((0.4e-3..1e-3).contains(&lamps[0].amps), "{chip}: {lamps:?}");
        assert_eq!(cosim.troubles(), [], "{chip}");
    }
}

#[test]
fn a_button_is_heard_and_a_reset_starts_anew() {
    for chip in CHIPS {
        let mut cosim = board(chip, "button", BUTTON);
        cosim.run(50 * MS).unwrap();
        // It bounces.
        for (at, closed) in [(50, true), (51, false), (52, true), (150, false), (250, true), (300, false)] {
            cosim.run(at * MS).unwrap();
            cosim.contact("SW1", closed);
        }
        cosim.run(350 * MS).unwrap();
        let said = text(&mut cosim);
        assert_eq!(said.lines().collect::<Vec<_>>(), ["ready", "press 1", "press 2"], "{chip}");
        assert_eq!(edges(&cosim, "light").len(), 2, "{chip}");

        cosim.contact("SW2", true);
        cosim.run(360 * MS).unwrap();
        assert_eq!(text(&mut cosim), "", "{chip}: held in reset");
        cosim.contact("SW2", false);
        cosim.run(400 * MS).unwrap();
        cosim.contact("SW1", true);
        cosim.run(450 * MS).unwrap();
        let said = text(&mut cosim);
        assert_eq!(said.lines().collect::<Vec<_>>(), ["ready", "press 1"], "{chip}");
        assert_eq!(cosim.troubles(), [], "{chip}");
    }
}

#[test]
fn the_console_answers() {
    for chip in CHIPS {
        let mut cosim = board(chip, "echo", BUTTON);
        cosim.run(20 * MS).unwrap();
        text(&mut cosim);
        cosim.send("U1", b"hello");
        cosim.run(40 * MS).unwrap();
        assert!(text(&mut cosim).contains("HELLO"), "{chip}");
    }
}

#[test]
fn pwm_is_on_the_net() {
    for chip in CHIPS {
        let mut cosim = board(chip, "pwm", "R1 = 1k\nU1.GPIO15 -- wave -- R1 -- GND\n");
        cosim.run(50 * MS).unwrap();
        let edges = edges(&cosim, "wave");
        let last = &edges[edges.len() - 5..];
        let last = if last[0].1 { &last[..3] } else { &last[1..4] };
        assert!((last[2].0 - last[0].0 - 1e-3).abs() < 2e-6, "{chip}: {last:?}");
        assert!((last[1].0 - last[0].0 - 0.25e-3).abs() < 2e-6, "{chip}: {last:?}");
    }
}

#[test]
fn a_wrong_board_is_told() {
    for chip in CHIPS {
        let kinds = |code: &str, program: &str| -> Vec<TroubleKind> {
            let mut cosim = board(chip, program, code);
            cosim.run(150 * MS).unwrap();
            let mut troubles = cosim.troubles();
            troubles.dedup_by_key(|trouble| trouble.kind);
            troubles.iter().map(|trouble| trouble.kind).collect()
        };
        assert_eq!(kinds("U1.GPIO25 -- V3\n", "blink"), [TroubleKind::Conflict], "{chip}");
        // Without a resistor.
        assert_eq!(kinds("D1 = led\nU1.GPIO25 -- D1.A\nD1.K -- GND\nR1 = 10\nU1.GPIO25 -- R1 -- GND\n", "blink"), [TroubleKind::Overload], "{chip}");
    }
}

#[test]
fn a_crash_is_told() {
    for chip in CHIPS {
        for (key, why) in [(b"p", "breakpoint"), (b"f", "hard fault")] {
            let mut cosim = board(chip, "crash", BUTTON);
            cosim.run(20 * MS).unwrap();
            assert_eq!(cosim.troubles(), [], "{chip}");
            cosim.send("U1", key);
            cosim.run(60 * MS).unwrap();
            let troubles = cosim.troubles();
            assert_eq!(troubles.len(), 1, "{chip} {why}: {troubles:?}, said {:?}", text(&mut cosim));
            assert!(troubles[0].text.contains(why), "{chip}: {troubles:?}");
            assert_eq!(text(&mut cosim).contains("out of paper"), key == b"p", "{chip}");
        }
    }
}

/// Two chips, whose supplies and grounds are there.
fn two(first: &str, second: &str, code: &str) -> Cosim {
    let code = format!("{CHIP}U2 = mcu\nV3 -- U2.IOVDD\nU2.GND -- GND\n{code}");
    let lowered = cw_doc::lower(&cw_lang::parse(&code).0).unwrap();
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &["U1".into(), "U2".into()]).unwrap();
    let program = |reference: &str, chip: &str| {
        let path = format!("{}/tests/firmware/{chip}/echo.elf", env!("CARGO_MANIFEST_DIR"));
        Program { reference: reference.into(), runs: Runs::Firmware(Image::read(path.as_ref()).unwrap()) }
    };
    Cosim::new(circuit, &[program("U1", first), program("U2", second)], true).unwrap()
}

fn text_of(said: &[cw_cosim::Said], reference: &str) -> String {
    let of = said.iter().filter(|said| said.reference == reference);
    of.map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect()
}

#[test]
fn chips_talk_over_a_wire() {
    for first in CHIPS {
        for second in CHIPS {
            // One way, and the other: neither runs first in both.
            for (from, to) in [("U1", "U2"), ("U2", "U1")] {
                let mut cosim = two(first, second, &format!("{from}.GPIO0 -- line -- {to}.GPIO1\n"));
                cosim.run(20 * MS).unwrap();
                cosim.said();
                let before = edges(&cosim, "line").len();
                cosim.send(from, b"hello, you");
                cosim.run(30 * MS).unwrap();
                let said = cosim.said();
                assert_eq!(text_of(&said, from), "HELLO, YOU", "{first} {second}");
                assert_eq!(text_of(&said, to), "HELLO, YOU", "{first} {second}");
                // `H` is 0x48: the start and three zeros, a one, two zeros, a one.
                let line = &edges(&cosim, "line")[before..];
                let bit = 1.0 / 115200.0;
                assert!(!line[0].1 && (line[1].0 - line[0].0 - 4.0 * bit).abs() < 1e-6, "{line:?}");
                assert!((line[3].0 - line[2].0 - 2.0 * bit).abs() < 1e-6, "{line:?}");
                assert_eq!(cosim.troubles(), [], "{first} {second}");
            }
        }
    }
}

#[test]
fn a_broken_wire_carries_nothing() {
    let mut cosim = two("rp2350", "rp2350", "R1 = 100\nU1.GPIO0 -- out -- R1 -- line -- U2.GPIO1\n");
    cosim.run(20 * MS).unwrap();
    cosim.send("U1", b"a");
    cosim.run(22 * MS).unwrap();
    assert!(text_of(&cosim.said(), "U2").ends_with('A'));
    cosim.hurt("R1", false);
    cosim.send("U1", b"b");
    cosim.run(24 * MS).unwrap();
    let said = cosim.said();
    assert_eq!((text_of(&said, "U1").as_str(), text_of(&said, "U2").as_str()), ("B", ""));
}
