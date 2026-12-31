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
