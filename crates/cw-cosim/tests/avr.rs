//! Programs of AVRs, by simavr. Without that, and a compiler for what calls
//! it, these tests have nothing to run.

use cw_cosim::avr::{Board, Chip};
use cw_cosim::{Circuit, Condition, Cosim, Image, Model, Program, Runs, SECOND, Site};

const MS: u64 = SECOND / 1000;
const CHIPS: [&str; 15] = [
    "atmega8", "atmega48p", "atmega88p", "atmega168p", "atmega328p", "atmega16", "atmega32", "atmega164p", "atmega324p", "atmega644p",
    "atmega1284p", "atmega128", "atmega1280", "atmega2560", "atmega32u4",
];

fn has_simavr() -> bool {
    let has = [cw_core::tools::SIMAVR, cw_core::tools::COMPILER].iter().all(|tool| cw_core::tools::place(tool).is_some());
    if !has {
        eprintln!("no simavr: not tested");
    }
    has
}

fn image(name: &str) -> Image {
    Image::read(format!("{}/tests/firmware/avr/{name}.elf", env!("CARGO_MANIFEST_DIR")).as_ref()).unwrap()
}

/// The chip on a board with what the program asks for. The pins go by what
/// they are for: where they are is another for each group.
fn board(chip: &str, program: &str, hertz: f64, code: &str, pins: &[&str]) -> Cosim {
    let left: Vec<String> = pins.iter().enumerate().map(|(index, pin)| format!("{} {pin}", index + 1)).collect();
    let code = format!(
        "part mcu {{
    left   {}
    right  40 VCC, 41 AVCC, 42 GND, 43 RESET
}}
part sensor {{
    left  1 SDA, 2 SCL, 3 CS, 4 SCK
    right 5 SDI, 6 SDO, 7 VDD, 8 GND
}}
V5 = 5V
U1 = mcu
V5 -- U1.VCC
V5 -- U1.AVCC
U1.GND -- GND
{code}",
        left.join(", ")
    );
    let (document, errors, _) = cw_lang::parse(&code);
    assert!(errors.is_empty(), "{errors:?}");
    let lowered = cw_doc::lower(&document).unwrap();
    let chip = Chip::of(chip).unwrap();
    let mut sites = vec![Site { chip: Some(cw_cosim::Micro::Avr(chip)), ..Site::from("U1") }];
    let cache = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("avr");
    let board = Board::new(chip, &image(program), hertz, &cache).unwrap();
    let mut programs = vec![Program { reference: "U1".into(), runs: Runs::Avr(Box::new(board)) }];
    for (reference, model) in [("U2", THERMOMETER), ("U3", REGISTERS)].into_iter().filter(|(name, _)| code.contains(&format!("{name}.VDD"))) {
        let model = Model::parse(model).unwrap();
        let number = |name: &str| ["SDA", "SCL", "CS", "SCK", "SDI", "SDO"].iter().position(|known| *known == name).unwrap() + 1;
        let port = |name: &str| cw_cosim::design::Port { name: name.into(), pin: number(name).to_string(), ..Default::default() };
        sites.push(Site { ports: Some(model.pins().into_iter().map(port).collect()), is_model: true, ..Site::from(reference) });
        programs.push(Program { reference: reference.into(), runs: Runs::Model(Box::new(model)) });
    }
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &sites).unwrap();
    Cosim::new(circuit, &programs, None, true).unwrap()
}

const THERMOMETER: &str = "[i2c]\naddress = 0x48\n[input.temperature]\nrange = [-40, 125]\nstart = 100\n\
    [register.0]\nbits = 16\nread = \"temperature / 0.0078125\"\n";
const REGISTERS: &str = "[spi]\nselect = \"CS\"\nclock = \"SCK\"\nin = \"SDI\"\nout = \"SDO\"\nmode = 0\n\
    [register.0x10]\nwrite = true\n[register.0x20]\nstart = 0x12\n[register.0x21]\nread = \"register(0x10) + 1\"\n";

fn text(cosim: &mut Cosim) -> String {
    cosim.said().into_iter().map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect()
}

/// When a net goes over half of the supply, and when under it.
fn edges(cosim: &Cosim, net: &str) -> Vec<(f64, bool)> {
    let mut edges = Vec::new();
    for (at, volts) in cosim.trace(net).unwrap() {
        let high = volts.unwrap_or(0.0) > 2.5;
        if high != edges.last().is_some_and(|(_, high)| *high) {
            edges.push((*at, high));
        }
    }
    edges
}

fn pass(name: &str) {
    // Where SDA, SCL, CS, MOSI, MISO, SCK, an analog input, and the serial
    // port are.
    let pins = match name {
        "atmega8" | "atmega48p" | "atmega88p" | "atmega168p" | "atmega328p" => ["PC4", "PC5", "PB2", "PB3", "PB4", "PB5", "PC0", "PD0", "PD1"],
        "atmega128" | "atmega1280" | "atmega2560" => ["PD1", "PD0", "PB0", "PB2", "PB3", "PB1", "PF0", "PE0", "PE1"],
        "atmega32u4" => ["PD1", "PD0", "PB0", "PB2", "PB3", "PB1", "PF0", "PD2", "PD3"],
        _ => ["PC1", "PC0", "PB4", "PB5", "PB6", "PB7", "PA0", "PD0", "PD1"],
    };
    let [sda, scl, select, out, back, clock, analog, _, sends] = pins;
    let code = format!(
        "U2, U3 = sensor\nV5 -- U2.VDD\nV5 -- U3.VDD\nU2.GND -- GND\nU3.GND -- GND\nR1, R2 = 4.7k\nV5 -- R1 -- sda\nV5 -- R2 -- scl\n\
         U1.{sda} -- sda -- U2.SDA\nU1.{scl} -- scl -- U2.SCL\nR8 = 10k\nV5 -- R8 -- cs\nU1.{select} -- cs -- U3.CS\nU1.{out} -- U3.SDI\n\
         U1.{back} -- back -- U3.SDO\nR9 = 100k\nV5 -- R9 -- back\nU1.{clock} -- sck -- U3.SCK\nR3 = 2k\nR4, R5 = 1k\nV5 -- R3 -- third -- R4 -- GND\nthird -- U1.{analog}\n\
         D1, D2 = led\nU1.PD4 -- blink -- R5 -- D1.A\nD1.K -- GND\nR6 = 1k\nU1.PD7 -- light -- R6 -- D2.A\nD2.K -- GND\n\
         SW1 = button\nU1.PD5 -- key -- SW1 -- GND\nR7 = 100k\nU1.{sends} -- tx -- R7 -- GND\n"
    );
    let all: Vec<&str> = pins.into_iter().chain(["PD4", "PD5", "PD7"]).collect();
    let mut cosim = board(name, name, 8e6, &code, &all);
    cosim.run(100 * MS).unwrap();
    assert_eq!(text(&mut cosim), "ready\n", "{name}");

    let blinks = edges(&cosim, "blink");
    assert!(blinks.len() >= 8, "{name}: {blinks:?}");
    assert!(blinks.windows(2).all(|pair| (pair[1].0 - pair[0].0 - 0.01).abs() < 5e-6), "{name}: {blinks:?}");
    // At 38400 baud, by twelfths of the clock, a bit takes 26 µs.
    let bits = edges(&cosim, "tx");
    let first = bits.iter().skip_while(|(_, high)| *high).map(|(at, _)| *at).next().unwrap();
    let least = bits.windows(2).filter(|pair| pair[0].0 >= first).map(|pair| pair[1].0 - pair[0].0).fold(1.0, f64::min);
    assert!((least - 26e-6).abs() < 1e-7, "{name}: {least}");

    assert_eq!(edges(&cosim, "light"), [], "{name}");
    cosim.contact("SW1", true);
    cosim.run(105 * MS).unwrap();
    cosim.contact("SW1", false);
    cosim.run(110 * MS).unwrap();
    let light = edges(&cosim, "light");
    assert!(light.len() == 2 && (light[0].0 - 0.1).abs() < 5e-5 && (light[1].0 - 0.105).abs() < 5e-5, "{name}: {light:?}");

    cosim.send("U1", b"x");
    cosim.run(115 * MS).unwrap();
    assert_eq!(text(&mut cosim), "x", "{name}");

    // Nobody at 49, a repeated start, and 100 degrees.
    cosim.send("U1", b"t");
    cosim.run(130 * MS).unwrap();
    assert_eq!(text(&mut cosim), "20103200\n", "{name}");
    let passed = cosim.passed();
    let of = |who: &str| passed.iter().find(|(name, _)| name == who).map(|(_, text)| text.as_str());
    assert_eq!(of("U1"), Some("write 49: no answer\nwrite 48: 00\nread 48: 32 00\n"), "{name}");
    assert_eq!(of("U2"), Some("write 48: 00\nread 48: 32 00\n"), "{name}");
    let rises: Vec<f64> = edges(&cosim, "scl").iter().filter(|(at, high)| *high && *at > 0.11).map(|(at, _)| *at).collect();
    assert!((rises[3] - rises[2] - 1e-5).abs() < 1e-7, "{name}: {:?}", &rises[..5]);

    cosim.send("U1", b"s");
    cosim.run(140 * MS).unwrap();
    assert_eq!(text(&mut cosim), "125b\n", "{name}");
    let passed = cosim.passed();
    for who in ["U1", "U3"] {
        let theirs = passed.iter().find(|(name, _)| name == who).map(|(_, text)| text.as_str());
        assert_eq!(theirs, Some("10 5a -> 00 00\na0 00 00 -> 00 12 5b\n"), "{name}, {who}");
    }

    cosim.send("U1", b"v");
    cosim.run(150 * MS).unwrap();
    assert_eq!(text(&mut cosim), "0155\n", "{name}");
    assert_eq!(cosim.troubles(), [], "{name}");

    cosim.reset();
    cosim.run(170 * MS).unwrap();
    assert_eq!(text(&mut cosim), "ready\n", "{name}");
}

#[test]
fn each_chip_passes_the_program() {
    if !has_simavr() {
        return;
    }
    // The first one builds what calls simavr.
    pass(CHIPS[0]);
    std::thread::scope(|scope| CHIPS[1..].iter().for_each(|chip| _ = scope.spawn(|| pass(chip))));
}

#[test]
fn the_program_tells_its_chip() {
    for chip in CHIPS {
        let image = image(chip);
        assert_eq!((image.family, image.device.as_deref()), (cw_cosim::Family::Avr, Some(chip)));
        assert!(Chip::of(chip).unwrap().runs(chip));
    }
}

#[test]
fn a_timer_dims_a_light() {
    if !has_simavr() {
        return;
    }
    let mut cosim = board("atmega328p", "pwm", 16e6, "R1 = 1k\nU1.PD6 -- out -- R1 -- GND\n", &["PD6"]);
    cosim.run(20 * MS).unwrap();
    let edges = edges(&cosim, "out");
    let rises: Vec<f64> = edges.iter().filter(|(_, high)| *high).map(|(at, _)| *at).collect();
    // 16 MHz by 64 and 256.
    assert!((rises[6] - rises[5] - 1.024e-3).abs() < 1e-6, "{rises:?}");
    let at = edges.iter().position(|(at, _)| *at == rises[5]).unwrap();
    assert!((edges[at + 1].0 - rises[5] - 0.256e-3).abs() < 5e-6, "{edges:?}");
}

#[test]
fn a_button_wakes_it() {
    if !has_simavr() {
        return;
    }
    let code = "R1 = 1k\nD1 = led\nU1.PD7 -- light -- R1 -- D1.A\nD1.K -- GND\nSW1 = button\nU1.PD5 -- SW1 -- GND\n";
    let mut cosim = board("atmega328p", "sleep", 16e6, code, &["PD5", "PD7"]);
    cosim.run(10 * MS).unwrap();
    assert_eq!(cosim.condition("U1"), Some(Condition::Asleep));
    for (at, closed) in [(10, true), (20, false), (30, true), (40, false)] {
        cosim.run(at * MS).unwrap();
        cosim.contact("SW1", closed);
    }
    cosim.run(50 * MS).unwrap();
    let light = edges(&cosim, "light");
    assert!(light.len() == 2 && (light[0].0 - 0.01).abs() < 1e-4 && (light[1].0 - 0.03).abs() < 1e-4, "{light:?}");
}

#[test]
fn a_crash_is_told() {
    if !has_simavr() {
        return;
    }
    let mut cosim = board("atmega328p", "crash", 16e6, "R1 = 1k\nU1.PD7 -- out -- R1 -- GND\n", &["PD7"]);
    cosim.run(50 * MS).unwrap();
    assert!(matches!(cosim.condition("U1"), Some(Condition::Stopped(_))), "{:?}", cosim.condition("U1"));
    assert_eq!(cosim.troubles().len(), 1, "{:?}", cosim.troubles());
}
