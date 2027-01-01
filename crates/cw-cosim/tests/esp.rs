//! Programs of ESP32s, by esp-emu. Without that these tests have nothing to run.

use cw_cosim::esp::{Board, Chip};
use cw_cosim::{Circuit, Cosim, Image, Micro, Model, Program, Runs, SECOND, Site};

const MS: u64 = SECOND / 1000;
/// By then each is through with its boot.
const BOOT: u64 = 400 * MS;

const THERMOMETER: &str = "[i2c]\naddress = 0x48\n[input.temperature]\nrange = [-40, 125]\nstart = 100\n\
    [register.0]\nbits = 16\nread = \"temperature / 0.0078125\"\n";
const REGISTERS: &str = "[spi]\nselect = \"CS\"\nclock = \"SCK\"\nin = \"SDI\"\nout = \"SDO\"\nmode = 0\n\
    [register.0x10]\nwrite = true\n[register.0x20]\nstart = 0x12\n[register.0x21]\nread = \"register(0x10) + 1\"\n";
/// The chips, with the pins of `esp.ino` by the names there, and those of the
/// first serial port.
const CHIPS: [(&str, [u8; 14]); 7] = [
    ("c3", [4, 5, 3, 6, 7, 10, 1, 0, 8, 9, 21, 20, 2, 255]),
    ("esp32", [4, 13, 34, 21, 22, 23, 19, 18, 27, 33, 1, 3, 25, 26]),
    ("s2", [4, 5, 3, 8, 9, 11, 13, 12, 38, 40, 43, 44, 17, 18]),
    ("s3", [4, 5, 3, 8, 9, 11, 13, 12, 38, 40, 43, 44, 17, 18]),
    ("c5", [4, 5, 3, 0, 1, 8, 9, 10, 6, 7, 11, 12, 23, 24]),
    ("c6", [4, 5, 3, 6, 7, 19, 20, 21, 18, 10, 16, 17, 22, 23]),
    ("h2", [4, 5, 3, 12, 22, 25, 11, 10, 0, 2, 24, 23, 1, 14]),
];
const NAMES: [&str; 14] = ["LED", "KEY", "SENSE", "DATA", "CLOCK", "OUT", "BACK", "BEAT", "SELECT", "DIM", "TX", "RX", "TALK", "HEAR"];
const BOARD: &str = "part mcu {
    left   1 LED, 2 KEY, 3 SENSE, 4 DATA, 5 CLOCK, 6 OUT, 7 BACK, 8 BEAT, 9 SELECT, 10 DIM, 21 TX, 22 RX, 23 TALK, 24 HEAR
    right  40 VDD, 42 GND, 43 EN
}
part sensor {
    left  1 SDA, 2 SCL, 3 CS, 4 SCK
    right 5 SDI, 6 SDO, 7 VDD, 8 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.VDD
U1.GND -- GND
U2, U3 = sensor
V3 -- U2.VDD
V3 -- U3.VDD
U2.GND -- GND
U3.GND -- GND
R1, R2 = 4.7k
V3 -- R1 -- sda
V3 -- R2 -- scl
U1.DATA -- sda -- U2.SDA
U1.CLOCK -- scl -- U2.SCL
U1.SELECT -- cs -- U3.CS
U1.OUT -- U3.SDI
R9 = 100k
U1.BACK -- back -- U3.SDO
V3 -- R9 -- back
U1.BEAT -- sck -- U3.SCK
R3 = 2k
R4, R5, R6 = 1k
V3 -- R3 -- third -- R4 -- GND
third -- U1.SENSE
U1.LED -- blink -- R5 -- GND
U1.DIM -- dim -- R6 -- GND
SW1 = button
U1.KEY -- key -- SW1 -- GND
R7, R8 = 100k
U1.TX -- tx -- R7 -- GND
U1.TALK -- loop -- U1.HEAR
R11 = 10k
V3 -- R11 -- loop
R10 = 10k
V3 -- R10 -- en -- U1.EN
SW2 = button
en -- SW2 -- GND
";

fn board(program: &str) -> Option<Cosim> {
    if cw_core::tools::place(cw_core::tools::ESP_EMU).is_none() {
        eprintln!("no esp-emu: not tested");
        return None;
    }
    let pins = CHIPS.iter().find(|chip| chip.0 == program).unwrap().1;
    let mut code = BOARD.to_string();
    for (name, pin) in NAMES.iter().zip(pins) {
        for before in ["U1.", " "] {
            for after in [" --", ",", "\n"] {
                code = code.replace(&format!("{before}{name}{after}"), &format!("{before}IO{pin}{after}"));
            }
        }
    }
    // It hears at the key.
    if program == "c3" {
        code += "loop -- key\n";
    }
    let (document, errors, _) = cw_lang::parse(&code);
    assert!(errors.is_empty(), "{errors:?}");
    let lowered = cw_doc::lower(&document).unwrap();
    let image = Image::read(format!("{}/tests/firmware/esp/{program}.bin", env!("CARGO_MANIFEST_DIR")).as_ref()).unwrap();
    assert_eq!(image.family, cw_cosim::Family::Esp);
    let chip = Chip::of(image.device.as_deref().unwrap()).unwrap();
    let board = Board::new(chip, &image, &std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("esp")).unwrap();
    let mut sites = vec![Site { chip: Some(Micro::Esp(chip)), ..Site::from("U1") }];
    let mut programs = vec![Program { reference: "U1".into(), runs: Runs::Esp(Box::new(board)) }];
    for (reference, model) in [("U2", THERMOMETER), ("U3", REGISTERS)] {
        let model = Model::parse(model).unwrap();
        let number = |name: &str| ["SDA", "SCL", "CS", "SCK", "SDI", "SDO"].iter().position(|known| *known == name).unwrap() + 1;
        let port = |name: &str| cw_cosim::design::Port { name: name.into(), pin: number(name).to_string(), ..Default::default() };
        sites.push(Site { ports: Some(model.pins().into_iter().map(port).collect()), is_model: true, ..Site::from(reference) });
        programs.push(Program { reference: reference.into(), runs: Runs::Model(Box::new(model)) });
    }
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &sites).unwrap();
    Some(Cosim::new(circuit, &programs, None, true).unwrap())
}

fn text(cosim: &mut Cosim) -> String {
    cosim.said().into_iter().map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect()
}

/// When a net goes over half of the supply, and when under it.
fn edges(cosim: &Cosim, net: &str) -> Vec<(f64, bool)> {
    let mut edges = Vec::new();
    for (at, volts) in cosim.trace(net).unwrap() {
        let high = volts.unwrap_or(0.0) > 1.65;
        if high != edges.last().is_some_and(|(_, high)| *high) {
            edges.push((*at, high));
        }
    }
    edges
}

/// Sends a letter, and gives what the program says to it.
fn ask(cosim: &mut Cosim, letter: &str) -> String {
    text(cosim);
    cosim.send("U1", letter.as_bytes());
    let until = cosim.now() + 12 * MS;
    cosim.run(until).unwrap();
    text(cosim)
}

/// `CW_ESP=s3,c6` takes only some of them.
#[test]
fn each_chip_passes_the_program() {
    let wanted = std::env::var("CW_ESP").ok();
    std::thread::scope(|scope| {
        for (chip, _) in CHIPS.iter().filter(|chip| wanted.as_ref().is_none_or(|wanted| wanted.split(',').any(|one| one == chip.0))) {
            std::thread::Builder::new().name((*chip).into()).spawn_scoped(scope, || passes(chip)).unwrap();
        }
    });
}

fn passes(chip: &str) {
    let Some(mut cosim) = board(chip) else { return };
    let begun = std::time::Instant::now();
    cosim.run(BOOT).unwrap();
    eprintln!("{chip}: {} ms in {:.2} s", BOOT / MS, begun.elapsed().as_secs_f64());
    let said = text(&mut cosim);
    // The emulator keeps to itself what the ROM of this one says.
    assert!(said.contains("entry 0x") || chip == "esp32", "{said}");
    assert!(said.ends_with("ready\r\n"), "{said}");

    let blinks = edges(&cosim, "blink");
    let on: Vec<f64> = blinks.windows(2).filter(|pair| pair[0].1).map(|pair| pair[1].0 - pair[0].0).collect();
    assert!(on.len() > 20 && on.iter().all(|long| (long - 200e-6).abs() < 10e-6), "{on:?}");
    let dims = edges(&cosim, "dim");
    assert!(dims.len() > 20, "{dims:?}");
    for pair in dims.windows(2).skip(2) {
        let wanted = if pair[0].1 { 250e-6 } else { 750e-6 };
        assert!((pair[1].0 - pair[0].0 - wanted).abs() < 2e-6, "{dims:?}");
    }
    let bits = edges(&cosim, "tx");
    let least = bits.windows(2).skip(4).map(|pair| pair[1].0 - pair[0].0).fold(1.0, f64::min);
    assert!((least - 1.0 / 115200.0).abs() < 1e-7, "{least}");

    assert_eq!(ask(&mut cosim, "i"), "i2c 0 2 100, nobody 2\n");
    assert_eq!(ask(&mut cosim, "s"), "spi 12 42\n");
    assert_eq!(ask(&mut cosim, "h"), "selects 12\n");
    let said = ask(&mut cosim, "a");
    let volts: i32 = said.trim().strip_prefix("mv ").unwrap().parse().unwrap();
    assert!((volts - 1100).abs() <= 10, "{said}");
    assert_eq!(ask(&mut cosim, "k"), "key 1 pressed 0\n");
    cosim.contact("SW1", true);
    assert_eq!(ask(&mut cosim, "k"), "key 0 pressed 1\n");
    cosim.contact("SW1", false);
    // What the second port says is told too.
    assert_eq!(ask(&mut cosim, "u"), "loopsecond loop\n");
    let bits = edges(&cosim, if chip == "c3" { "key" } else { "loop" });
    let mut long: Vec<f64> = bits.windows(2).filter(|pair| pair[0].0 > 0.47).map(|pair| pair[1].0 - pair[0].0).collect();
    long.sort_by(f64::total_cmp);
    // The pin may be low for a moment before it is the port's.
    let least = long.iter().nth(usize::from(long[0] < 15e-6)).unwrap();
    assert!((least - 1.0 / 57600.0).abs() < 1e-7, "{long:?}");
    if !["esp32", "s2"].contains(&chip) {
        assert_eq!(ask(&mut cosim, "j"), "by usb\r\n");
        // What is typed then goes there.
        assert_eq!(ask(&mut cosim, "x"), "heard x\n");
    }
    eprintln!("{chip}: {} ms in {:.2} s", cosim.now() / MS, begun.elapsed().as_secs_f64());
    assert_eq!(cosim.troubles(), []);
}

#[test]
fn a_reset_and_a_pin_that_is_let_go() {
    let Some(mut cosim) = board("c3") else { return };
    cosim.run(60 * MS).unwrap();
    assert!(text(&mut cosim).ends_with("ready\r\n"));
    // Nothing but the resistor holds it then, so it is low for long.
    assert_eq!(ask(&mut cosim, "f"), "free\r\n");
    let lows = edges(&cosim, "blink");
    assert!(lows.windows(2).any(|pair| !pair[0].1 && pair[1].0 - pair[0].0 > 5e-3), "{lows:?}");

    // In its reset it drives nothing, and then it begins again.
    cosim.contact("SW2", true);
    cosim.run(cosim.now() + MS).unwrap();
    text(&mut cosim);
    let held = cosim.now();
    cosim.run(held + 10 * MS).unwrap();
    assert_eq!(text(&mut cosim), "");
    let from = held as f64 / SECOND as f64;
    assert!(edges(&cosim, "blink").iter().chain(&edges(&cosim, "dim")).all(|(at, _)| *at < from));
    cosim.contact("SW2", false);
    cosim.run(cosim.now() + 60 * MS).unwrap();
    let said = text(&mut cosim);
    assert!(said.ends_with("ready\r\n"), "{said}");
    assert_eq!(ask(&mut cosim, "k"), "key 1 pressed 0\n");
}

/// What is not the whole of a program, or of another chip.
#[test]
fn other_files_are_told_apart() {
    let whole = std::fs::read(format!("{}/tests/firmware/esp/c3.bin", env!("CARGO_MANIFEST_DIR"))).unwrap();
    assert!(Image::parse(&whole[0x1_0000..]).unwrap_err().contains("take the merged image"));
    let mut other = whole.clone();
    other[12] = 18;
    let why = Image::parse(&other).unwrap_err();
    assert!(why.contains("for an ESP32-P4; only those of the ESP32, ESP32-C3, "), "{why}");
}
