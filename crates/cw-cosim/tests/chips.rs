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
    Cosim::new(circuit, &[Program { reference: "U1".into(), runs: Runs::Firmware(image) }], None, true).unwrap()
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
    both("echo", first, second, code)
}

fn both(program: &str, first: &str, second: &str, code: &str) -> Cosim {
    let code = format!("{CHIP}U2 = mcu\nV3 -- U2.IOVDD\nU2.GND -- GND\n{code}");
    let lowered = cw_doc::lower(&cw_lang::parse(&code).0).unwrap();
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &["U1".into(), "U2".into()]).unwrap();
    let program = |reference: &str, chip: &str| {
        let path = format!("{}/tests/firmware/{chip}/{program}.elf", env!("CARGO_MANIFEST_DIR"));
        Program { reference: reference.into(), runs: Runs::Firmware(Image::read(path.as_ref()).unwrap()) }
    };
    Cosim::new(circuit, &[program("U1", first), program("U2", second)], None, true).unwrap()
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

/// Each chip is stopped, started and reset by itself.
#[test]
fn a_chip_is_stopped_alone() {
    let mut cosim = both("blink", "rp2040", "rp2350", "U1.GPIO25 -- first\nU2.GPIO25 -- second\n");
    cosim.run(250 * MS).unwrap();
    cosim.power("U1", false);
    cosim.run(750 * MS).unwrap();
    let after = |cosim: &Cosim, net: &str, from: f64| edges(cosim, net).iter().filter(|(at, _)| *at > from).count();
    assert_eq!(after(&cosim, "first", 0.2501), 0);
    assert!(after(&cosim, "second", 0.2501) >= 4);
    cosim.power("U1", true);
    cosim.run(1000 * MS).unwrap();
    assert!(after(&cosim, "first", 0.7501) >= 2);
    let before = after(&cosim, "second", 1.0);
    cosim.reset_one("U1");
    cosim.run(1500 * MS).unwrap();
    assert!(after(&cosim, "second", 1.0) >= before + 4);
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

/// A chip with a program and a model with its pins on a bus.
fn with_model(chip: &str, program: &str, model: &str, code: &str) -> Cosim {
    let code = format!(
        "part mcu {{
    left   1 GPIO4, 2 GPIO5, 3 GPIO16, 4 GPIO17, 5 GPIO18, 6 GPIO19
    right  8 IOVDD, 9 GND
}}
part sensor {{
    left  1 SDA, 2 SCL, 3 CS, 4 SCK
    right 5 SDI, 6 SDO, 7 VDD, 8 GND
}}
V3 = 3.3V
U1 = mcu
U2 = sensor
V3 -- U1.IOVDD
V3 -- U2.VDD
U1.GND -- GND
U2.GND -- GND
{code}"
    );
    let lowered = cw_doc::lower(&cw_lang::parse(&code).0).unwrap();
    let model = cw_cosim::Model::parse(model).unwrap();
    let numbers = [("SDA", "1"), ("SCL", "2"), ("CS", "3"), ("SCK", "4"), ("SDI", "5"), ("SDO", "6")];
    let port = |name: &str| cw_cosim::design::Port {
        name: name.into(),
        pin: numbers.iter().find(|known| known.0 == name).unwrap().1.into(),
        ..Default::default()
    };
    let ports = model.pins().into_iter().map(port).collect();
    let sites = ["U1".into(), cw_cosim::Site { reference: "U2".into(), ports: Some(ports), is_model: true, chip: None }];
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &sites).unwrap();
    let path = format!("{}/tests/firmware/{chip}/{program}.elf", env!("CARGO_MANIFEST_DIR"));
    let programs = [
        Program { reference: "U1".into(), runs: Runs::Firmware(Image::read(path.as_ref()).unwrap()) },
        Program { reference: "U2".into(), runs: Runs::Model(Box::new(model)) },
    ];
    Cosim::new(circuit, &programs, None, true).unwrap()
}

const THERMOMETER: &str = "[i2c]\naddress = 0x48\n[input.temperature]\nrange = [-40, 125]\nstart = 25\n\
    [register.0]\nbits = 16\nread = \"temperature / 0.0078125\"\n";

#[test]
fn firmware_reads_a_modelled_sensor() {
    let wires = "U1.GPIO4 -- sda -- U2.SDA\nU1.GPIO5 -- scl -- U2.SCL\nR1, R2 = 4.7k\nV3 -- R1 -- sda\nV3 -- R2 -- scl\n";
    for chip in CHIPS {
        let mut cosim = with_model(chip, "scan", THERMOMETER, wires);
        assert!(cosim.feel("U2", "temperature", 100.0) && !cosim.feel("U2", "pressure", 1.0));
        cosim.run(100 * MS).unwrap();
        // 100 degrees are 12800 steps. Only it answers, and only at 0x48.
        assert_eq!(text(&mut cosim).replace('\r', ""), "found 48\nsent 1 read 2\n3200\n", "{chip}");
        assert_eq!(cosim.troubles(), [], "{chip}");
        // Both ends tell of it, the sensor only of what is for it.
        let passed = cosim.passed();
        let theirs = "read 48: 32\nwrite 48: 00\nread 48: 32 00\n";
        assert_eq!(passed[1], ("U2".into(), theirs.into()), "{chip}");
        assert!(passed[0].1.starts_with("read 08: no answer\nread 09: no answer\n"), "{chip}");
        assert!(passed[0].1.ends_with("read 77: no answer\nwrite 48: 00\nread 48: 32 00\n"), "{chip}: {}", passed[0].1);
        assert_eq!(cosim.passed(), []);
        // 400 kHz on the wire.
        let rises: Vec<f64> = edges(&cosim, "scl").iter().filter(|(_, high)| *high).map(|(at, _)| *at).collect();
        assert!((rises[3] - rises[2] - 2.5e-6).abs() < 0.1e-6, "{chip}: {:?}", &rises[..5]);
    }
}

#[test]
fn without_its_wires_the_sensor_is_not_there() {
    // The two lines the wrong way round, as it happens.
    let wires = "U1.GPIO4 -- sda -- U2.SCL\nU1.GPIO5 -- scl -- U2.SDA\nR1, R2 = 4.7k\nV3 -- R1 -- sda\nV3 -- R2 -- scl\n";
    for chip in CHIPS {
        let mut cosim = with_model(chip, "scan", THERMOMETER, wires);
        cosim.run(100 * MS).unwrap();
        assert!(!text(&mut cosim).contains("found"), "{chip}");
    }
}

#[test]
fn firmware_reads_and_writes_registers_over_spi() {
    let wires = "U1.GPIO16 -- U2.SDO\nU1.GPIO17 -- cs -- U2.CS\nU1.GPIO18 -- sck -- U2.SCK\nU1.GPIO19 -- U2.SDI\n\
        R1 = 10k\nV3 -- R1 -- cs\n";
    let model = "[spi]\nselect = \"CS\"\nclock = \"SCK\"\nin = \"SDI\"\nout = \"SDO\"\nmode = MODE\n\
        [register.0x10]\nwrite = true\n[register.0x20]\nstart = 0x12\n[register.0x21]\nread = \"register(0x10) + 1\"\n";
    for chip in CHIPS {
        for (mode, wanted) in [(0, "mode 0: 5a 125b"), (3, "mode 3: 5d 125e")] {
            let mut cosim = with_model(chip, "spi", &model.replace("MODE", &mode.to_string()), wires);
            cosim.run(50 * MS).unwrap();
            let said = text(&mut cosim);
            assert!(said.contains(wanted), "{chip}, mode {mode}: {said}");
            let passed = cosim.passed();
            let theirs = match mode {
                0 => "10 5a -> 00 00\n90 00 -> 00 5a\na0 00 00 -> 00 12 5b\n",
                _ => "10 5d -> 00 00\n90 00 -> 00 5d\na0 00 00 -> 00 12 5e\n",
            };
            for (who, passed) in passed {
                assert!(passed.contains(theirs), "{chip}, mode {mode}, {who}: {passed}");
            }
        }
    }
}

/// Over USB alone, or the same over a UART, which is then told once.
#[test]
fn a_program_that_prints_over_usb_is_heard() {
    for (chip, program) in CHIPS.into_iter().flat_map(|chip| [(chip, "usb"), (chip, "both")]) {
        let mut cosim = board(chip, program, BUTTON);
        cosim.run(200 * MS).unwrap();
        let said = text(&mut cosim);
        let lines: Vec<&str> = said.lines().collect();
        assert_eq!(lines.len(), 4, "{chip} {program}: {said:?}");
        assert!(lines[0] == "ready" && lines[3].starts_with("line 2 of") && lines[3].ends_with("some words"), "{said:?}");
        cosim.send("U1", b"hello\n");
        cosim.run(250 * MS).unwrap();
        assert_eq!(text(&mut cosim).lines().collect::<Vec<_>>(), ["HELLO", "heard"], "{chip} {program}");
        // After a reset it is found again.
        cosim.reset();
        cosim.run(450 * MS).unwrap();
        assert!(text(&mut cosim).starts_with("ready"), "{chip} {program}");
        assert_eq!(cosim.troubles(), [], "{chip} {program}");
    }
}

/// It answers to commands, and takes its time.
#[test]
fn firmware_waits_for_a_sensor_with_a_script() {
    let wires = "U1.GPIO4 -- sda -- U2.SDA\nU1.GPIO5 -- scl -- U2.SCL\nR1, R2 = 4.7k\nV3 -- R1 -- sda\nV3 -- R2 -- scl\n";
    let model = "script = \"\"\"\nfn start() { this.due = -1.0; }\nfn write(bytes) { if bytes == [0x24, 0] { this.due = now() + 15.0; } }\n\
        fn ready(reading) { !reading || this.due >= 0.0 && now() >= this.due }\n\
        fn read() { let all = [0x66, 0x66]; all + [crc8(all, 0x31, 0xFF), 0, 0, crc8([0, 0], 0x31, 0xFF)] }\n\"\"\"\n\
        [i2c]\naddress = 0x44\n";
    for chip in CHIPS {
        let mut cosim = with_model(chip, "command", model, wires);
        cosim.run(100 * MS).unwrap();
        let said = text(&mut cosim);
        assert!(["15", "16"].iter().any(|ms| said.trim() == format!("sent 2, after {ms} ms: 6666 93")), "{chip}: {said}");
        let passed = cosim.passed().remove(1).1;
        assert!(passed.starts_with("write 44: 24 00\nread 44: no answer\n"), "{chip}: {passed}");
        assert!(passed.ends_with("read 44: 66 66 93 00 00 81\n"), "{chip}: {passed}");
        assert_eq!(cosim.troubles(), [], "{chip}");
        // What goes wrong in a script is told, once.
        let mut cosim = with_model(chip, "command", &model.replace("bytes ==", "bytes[2] =="), wires);
        cosim.run(30 * MS).unwrap();
        let troubles = cosim.troubles();
        assert!(troubles.len() == 1 && troubles[0].text.contains("the model of U2 has a mistake: `write`"), "{chip}: {troubles:?}");
    }
}

/// A microcontroller is itself the device on I2C and SPI, and another one asks.
#[test]
fn a_chip_is_the_device_of_another() {
    const PINS: &str = "part mcu {
    left   1 GPIO0, 2 GPIO4, 3 GPIO5, 4 GPIO16, 5 GPIO17, 6 GPIO18, 7 GPIO19
    right  8 IOVDD
    bottom 9 GND
}
V3 = 3.3V
U1 = mcu
U2 = mcu
V3 -- U1.IOVDD
V3 -- U2.IOVDD
U1.GND -- GND
U2.GND -- GND
R1 = 4k7
R2 = 4k7
V3 -- R1 -- sda -- U1.GPIO4
V3 -- R2 -- scl -- U1.GPIO5
sda -- U2.GPIO4
scl -- U2.GPIO5
U1.GPIO19 -- mosi -- U2.GPIO16
U2.GPIO19 -- miso -- U1.GPIO16
U1.GPIO18 -- sck -- U2.GPIO18
U1.GPIO17 -- cs -- U2.GPIO17
";
    let lowered = cw_doc::lower(&cw_lang::parse(PINS).0).unwrap();
    for (first, second) in [("rp2040", "rp2350"), ("rp2350", "rp2040")] {
        let program = |reference: &str, file: String| {
            let path = format!("{}/tests/firmware/{file}.elf", env!("CARGO_MANIFEST_DIR"));
            Program { reference: reference.into(), runs: Runs::Firmware(Image::read(path.as_ref()).unwrap()) }
        };
        let circuit = Circuit::new(&lowered.netlist, &lowered.library, &["U1".into(), "U2".into()]).unwrap();
        let programs = [program("U1", format!("{first}/ask")), program("U2", format!("{second}/device"))];
        let mut cosim = Cosim::new(circuit, &programs, None, true).unwrap();
        cosim.run(50 * MS).unwrap();
        let said = cosim.said();
        let passed = cosim.passed();
        let asked = "nobody: 1\nat 3: 1 3 11 ee 42\nat 8: 1 3 80 01 ff\nat 4: 1 1 ee\nswapped a5 11 80 01\nslowly ff 11 80 01\n";
        assert_eq!(text_of(&said, "U1").replace('\r', ""), asked, "{first} {second}: {passed:?}");
        assert_eq!(text_of(&said, "U2").replace('\r', ""), "got 11ee42\n", "{first} {second}");
        // Both ends tell the same of what goes over the wires.
        let of = |chip: &str| passed.iter().find(|(name, _)| name == chip).map(|(_, text)| text.clone()).unwrap();
        for line in ["write 42: 03 11 ee 42\n", "read 42: 80 01 ff\n", "10 7f 00 fe -> a5 11 80 01\n"] {
            assert!(of("U1").contains(line) && of("U2").contains(line), "{first} {second}: {passed:?}");
        }
        assert_eq!(cosim.troubles(), [], "{first} {second}");
    }
}
