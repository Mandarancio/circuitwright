//! Programs of STM32s, by Renode. Without that these tests have nothing to run.

use cw_cosim::stm32::{Board, Chip};
use cw_cosim::{Circuit, Condition, Cosim, Image, Micro, Model, Program, Runs, SECOND, Site};

const MS: u64 = SECOND / 1000;
/// One of each group, by the name of its program.
const CHIPS: [&str; 28] = [
    "f030c8", "f031k6", "f042k6", "f072cb", "f091rc", "f103c8", "f103ve", "f401cc", "f407ve", "f411ce", "f446re", "g031k8", "g071rb", "g0b1re", "l031k6", "l053r8", "l073rz",
    "l412kb", "l432kc", "l452re", "l476rg", "l496rg", "g431kb", "g474re", "g491re", "h723zg", "h743zi", "h750vb",
];

fn has_renode() -> bool {
    let has = cw_core::tools::place(cw_core::tools::RENODE).is_some();
    if !has {
        eprintln!("no Renode: not tested");
    }
    has
}

/// The chip on a board with what the program asks for.
fn board(chip: &str, program: &str, crystal: Option<f64>, code: &str, pins: &[&str]) -> Cosim {
    let left: Vec<String> = pins.iter().enumerate().map(|(index, pin)| format!("{} {pin}", index + 1)).collect();
    let code = format!(
        "part mcu {{
    left   {}
    right  40 VDD, 41 VDDA, 42 VSS, 43 NRST
}}
part sensor {{
    left  1 SDA, 2 SCL, 3 CS, 4 SCK
    right 5 SDI, 6 SDO, 7 VDD, 8 GND
}}
V3 = 3.3V
U1 = mcu
V3 -- U1.VDD
V3 -- U1.VDDA
U1.VSS -- GND
{code}",
        left.join(", ")
    );
    let (document, errors, _) = cw_lang::parse(&code);
    assert!(errors.is_empty(), "{errors:?}");
    let lowered = cw_doc::lower(&document).unwrap();
    let chip = Chip::of(&format!("STM32{}T6", chip.to_uppercase())).unwrap();
    let mut sites = vec![Site { chip: Some(Micro::Stm32(chip)), ..Site::from("U1") }];
    let cache = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("stm32");
    let image = Image::read(format!("{}/tests/firmware/stm32/{program}.elf", env!("CARGO_MANIFEST_DIR")).as_ref()).unwrap();
    assert_eq!(image.family, cw_cosim::Family::Stm32);
    let board = Board::new(chip, &image, crystal, &cache).unwrap();
    let mut programs = vec![Program { reference: "U1".into(), runs: Runs::Stm32(Box::new(board)) }];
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
        let high = volts.unwrap_or(0.0) > 1.65;
        if high != edges.last().is_some_and(|(_, high)| *high) {
            edges.push((*at, high));
        }
    }
    edges
}

const CODE: &str = "U2, U3 = sensor\nV3 -- U2.VDD\nV3 -- U3.VDD\nU2.GND -- GND\nU3.GND -- GND\nR1, R2 = 4.7k\nV3 -- R1 -- sda\nV3 -- R2 -- scl\n\
    U1.PB7 -- sda -- U2.SDA\nU1.PB6 -- scl -- U2.SCL\nR8 = 10k\nV3 -- R8 -- cs\nU1.PA4 -- cs -- U3.CS\nU1.PA7 -- U3.SDI\n\
    U1.PA6 -- back -- U3.SDO\nR9 = 100k\nV3 -- R9 -- back\nU1.PA5 -- sck -- U3.SCK\nR3 = 2k\nR4, R5 = 1k\nV3 -- R3 -- third -- R4 -- GND\nthird -- U1.PA0\n\
    D1, D2 = led\nU1.PB0 -- blink -- R5 -- D1.A\nD1.K -- GND\nR6 = 1k\nU1.PB1 -- light -- R6 -- D2.A\nD2.K -- GND\n\
    SW1 = button\nU1.PB5 -- key -- SW1 -- GND\nR7 = 100k\nU1.PA9 -- tx -- R7 -- GND\nR10 = 1k\nU1.PB4 -- dim -- R10 -- GND\n";
const PINS: [&str; 17] = ["PA0", "PA2", "PA4", "PA5", "PA6", "PA7", "PA9", "PA10", "PB0", "PB1", "PB3", "PB4", "PB5", "PB6", "PB7", "PB8", "PC13"];

/// The addresses in LR and PC.
fn place(cosim: &mut Cosim) -> Vec<u32> {
    let all = cosim.inspect("U1").and_then(|inside| inside.registers(0).ok()).unwrap_or_default();
    all.chunks_exact(4).map(|four| u32::from_le_bytes(four.try_into().unwrap())).skip(14).take(2).collect()
}

/// Where a chip has something else than most.
fn wired(name: &str, code: &str) -> String {
    let code = if name.starts_with("g4") || name.starts_with("h7") { code.replace("PB6", "PB8") } else { code.to_string() };
    if name.starts_with("l41") || name.starts_with("l43") { code.replace("PB4", "PB3") } else { code }
}

fn pass(name: &str) {
    let new = ["l0", "l4", "g4", "h7"].iter().any(|family| name.starts_with(family));
    let low = if new { "R11 = 100k\nU1.PA2 -- low -- R11 -- GND\n" } else { "" };
    let low = if name.starts_with("h7") { low.replace("PA2", "PB6") } else { low.to_string() };
    let mut cosim = board(name, name, Some(8e6), &(wired(name, CODE) + low.as_str()), &PINS);
    cosim.run(100 * MS).unwrap();
    let said = text(&mut cosim);
    assert_eq!((said.as_str(), cosim.troubles().to_vec()), ("ready\n", vec![]), "{name}, which is at {:x?}", place(&mut cosim));

    let blinks = edges(&cosim, "blink");
    assert!(blinks.len() >= 8, "{name}: {blinks:?}");
    assert!(blinks.windows(2).all(|pair| (pair[1].0 - pair[0].0 - 0.01).abs() < 5e-6), "{name}: {blinks:?}");
    // A quarter of the time, by the timer alone.
    let dims = edges(&cosim, "dim");
    assert!(dims.len() >= 8, "{name}: {dims:?}");
    for pair in dims.windows(2).skip(2) {
        let wanted = if pair[0].1 { 2.5e-3 } else { 7.5e-3 };
        assert!((pair[1].0 - pair[0].0 - wanted).abs() < 2e-6, "{name}: {dims:?}");
    }
    let bits = edges(&cosim, "tx");
    let first = bits.iter().skip_while(|(_, high)| *high).map(|(at, _)| *at).next().unwrap();
    let least = bits.windows(2).filter(|pair| pair[0].0 >= first).map(|pair| pair[1].0 - pair[0].0).fold(1.0, f64::min);
    assert!((least - 1.0 / 115200.0).abs() < 1e-7, "{name}: {least}");

    assert_eq!(edges(&cosim, "light"), [], "{name}");
    cosim.contact("SW1", true);
    cosim.run(105 * MS).unwrap();
    cosim.contact("SW1", false);
    cosim.run(110 * MS).unwrap();
    let light = edges(&cosim, "light");
    assert!(light.len() == 2 && (light[0].0 - 0.1).abs() < 5e-5 && (light[1].0 - 0.105).abs() < 5e-5, "{name}: {light:?}");

    cosim.send("U1", b"x");
    cosim.run(112 * MS).unwrap();
    assert_eq!(text(&mut cosim), "x", "{name}");
    cosim.send("U1", b"d");
    cosim.run(115 * MS).unwrap();
    assert_eq!(text(&mut cosim), "by DMA\n", "{name}");

    // Nobody at 49, and 100 degrees in each of the three ways.
    cosim.send("U1", b"t");
    cosim.run(130 * MS).unwrap();
    assert_eq!(text(&mut cosim), "013200323200\n", "{name}");
    let passed = cosim.passed();
    let of = |who: &str| passed.iter().find(|(name, _)| name == who).map(|(_, text)| text.as_str());
    let read = "write 48: 00\nread 48: 32 00\nwrite 48: 00\nread 48: 32\nwrite 48: 00\nread 48: 32 00\n";
    assert_eq!(of("U1"), Some(format!("write 49: no answer\n{read}").as_str()), "{name}");
    assert_eq!(of("U2"), Some(read), "{name}");
    let rises: Vec<f64> = edges(&cosim, "scl").iter().filter(|(at, high)| *high && *at > 0.115).map(|(at, _)| *at).collect();
    assert!((rises[3] - rises[2] - 1e-5).abs() < 1.5e-6, "{name}: {:?}", &rises[..5]);

    cosim.send("U1", b"s");
    cosim.run(140 * MS).unwrap();
    assert_eq!(text(&mut cosim), "125b125b\n", "{name}");
    let passed = cosim.passed();
    for who in ["U1", "U3"] {
        let theirs = passed.iter().find(|(name, _)| name == who).map(|(_, text)| text.as_str());
        assert_eq!(theirs, Some("10 5a -> 00 00\na0 00 00 -> 00 12 5b\na0 00 00 -> 00 12 5b\n"), "{name}, {who}");
    }

    cosim.send("U1", b"v");
    cosim.run(150 * MS).unwrap();
    let volts = text(&mut cosim);
    let seen = |at| u32::from_str_radix(volts.get(at).unwrap_or(""), 16).unwrap_or(0);
    assert!([0..4, 4..8].into_iter().all(|at| seen(at).abs_diff(1365) < 3), "{name}: {volts}");
    if new {
        cosim.send("U1", b"l");
        cosim.run(155 * MS).unwrap();
        assert_eq!(text(&mut cosim), "low\n", "{name}");
        let low: Vec<f64> = edges(&cosim, "low").iter().map(|(at, _)| *at).filter(|at| *at > 0.15).collect();
        let least = low.windows(2).map(|pair| pair[1] - pair[0]).fold(1.0, f64::min);
        assert!((least - 1.0 / 57600.0).abs() < 1e-7, "{name}: {least}");
    }
    // Two converters at a time.
    if ["g4", "l412", "l47", "l49"].iter().any(|line| name.starts_with(line)) {
        cosim.send("U1", b"w");
        cosim.run(158 * MS).unwrap();
        let volts = text(&mut cosim);
        let seen = |at| u32::from_str_radix(volts.get(at).unwrap_or(""), 16).unwrap_or(0);
        assert!([0..4, 4..8].into_iter().all(|at| seen(at).abs_diff(1365) < 3), "{name}: {volts}");
    }
    assert_eq!(cosim.troubles(), [], "{name}");

    cosim.reset();
    cosim.run(178 * MS).unwrap();
    assert_eq!(text(&mut cosim), "ready\n", "{name}");
}

/// A few at a time: each is a program of some size.
#[test]
fn each_chip_passes_the_program() {
    if !has_renode() {
        return;
    }
    let only = std::env::var("CW_STM32").unwrap_or_default();
    let chips: Vec<&str> = CHIPS.into_iter().filter(|chip| only.is_empty() || only.split(',').any(|name| name == *chip)).collect();
    for some in chips.chunks(4) {
        std::thread::scope(|scope| some.iter().for_each(|chip| _ = scope.spawn(|| pass(chip))));
    }
}

#[test]
fn a_button_wakes_it() {
    if !has_renode() {
        return;
    }
    let code = "R1 = 1k\nD1 = led\nU1.PB1 -- light -- R1 -- D1.A\nD1.K -- GND\nSW1 = button\nU1.PB5 -- SW1 -- GND\n";
    std::thread::scope(|scope| {
        for (chip, program) in [("f030c8", "sleep-f0"), ("f103c8", "sleep-f1"), ("f401cc", "sleep-f4"), ("g031k8", "sleep-g0"), ("l031k6", "sleep-l0"), ("l432kc", "sleep-l4"), ("g431kb", "sleep-g4"), ("h743zi", "sleep-h7")] {
            scope.spawn(move || {
                let mut cosim = board(chip, program, None, code, &["PB1", "PB5"]);
                cosim.run(10 * MS).unwrap();
                assert_eq!(cosim.condition("U1"), Some(Condition::Asleep), "{chip}");
                for (at, closed) in [(10, true), (20, false), (30, true), (40, false)] {
                    cosim.run(at * MS).unwrap();
                    cosim.contact("SW1", closed);
                }
                cosim.run(50 * MS).unwrap();
                let light = edges(&cosim, "light");
                assert!(light.len() == 2 && (light[0].0 - 0.01).abs() < 1e-4 && (light[1].0 - 0.03).abs() < 1e-4, "{chip}: {light:?}");
            });
        }
    });
}

#[test]
fn each_family_keeps_something_in_its_flash() {
    if !has_renode() {
        return;
    }
    let all = [
        ("f030c8", "flash-f0"),
        ("f103c8", "flash-f1"),
        ("f401cc", "flash-f4"),
        ("g071rb", "flash-g0"),
        ("l053r8", "flash-l0"),
        ("l476rg", "flash-l4"),
        ("g474re", "flash-g4"),
        ("h743zi", "flash-h7"),
    ];
    for some in all.chunks(4) {
        std::thread::scope(|scope| {
            for (chip, program) in some {
                scope.spawn(move || {
                    let mut cosim = board(chip, program, None, "R1 = 1k\nU1.PB1 -- light -- R1 -- GND\n", &["PB1"]);
                    cosim.run(50 * MS).unwrap();
                    assert_eq!(edges(&cosim, "light").len(), 1, "{chip}, which is at {:x?}: {:?}", place(&mut cosim), cosim.troubles());
                });
            }
        });
    }
}

/// An H7 has memory that its DMA does not reach, and programs are often in it.
#[test]
fn memory_out_of_reach_is_told() {
    if !has_renode() {
        return;
    }
    let mut cosim = board("h743zi", "unreached-h7", Some(8e6), &wired("h743zi", CODE), &PINS);
    cosim.run(20 * MS).unwrap();
    assert_eq!(text(&mut cosim), "ready\n");
    cosim.send("U1", b"s");
    cosim.run(30 * MS).unwrap();
    assert!(matches!(cosim.condition("U1"), Some(Condition::Stopped(why)) if why.contains("only the processor reaches")), "{:?}", cosim.condition("U1"));
}

#[test]
fn a_crash_is_told() {
    if !has_renode() {
        return;
    }
    for (chip, program) in [("f030c8", "crash-f0"), ("f103c8", "crash-f1")] {
        let mut cosim = board(chip, program, None, "R1 = 1k\nU1.PB1 -- out -- R1 -- GND\n", &["PB1"]);
        cosim.run(20 * MS).unwrap();
        assert!(matches!(cosim.condition("U1"), Some(Condition::Stopped(why)) if why.contains("hard fault")), "{:?}", cosim.condition("U1"));
        assert_eq!(cosim.troubles().len(), 1, "{:?}", cosim.troubles());
    }
}

/// It waits for its crystal, and nothing says that there is one.
#[test]
fn a_missing_crystal_is_told() {
    if !has_renode() {
        return;
    }
    let mut cosim = board("f103c8", "f103c8", None, "R1 = 1k\nU1.PB1 -- out -- R1 -- GND\n", &["PB1"]);
    cosim.run(20 * MS).unwrap();
    assert!(matches!(cosim.condition("U1"), Some(Condition::Stopped(why)) if why.contains("crystal")), "{:?}", cosim.condition("U1"));
}

/// One of each family as the device on both buses, and a Pico that talks to it.
fn serve(name: &str, program: &str) {
    const CODE: &str = "part pico {
    left   1 GPIO4, 2 GPIO5, 3 GPIO16, 4 GPIO17, 5 GPIO18, 6 GPIO19
    right  7 IOVDD, 8 GND
}
part mcu {
    left   1 PB7, 2 PB6, 3 PA4, 4 PA7, 5 PA6, 6 PA5
    right  7 VDD, 8 VSS
}
V3 = 3.3V
U1 = pico
U2 = mcu
V3 -- U1.IOVDD
V3 -- U2.VDD
U1.GND -- GND
U2.VSS -- GND
R1, R2 = 4.7k
V3 -- R1 -- sda -- U1.GPIO4
V3 -- R2 -- scl -- U1.GPIO5
sda -- U2.PB7
scl -- U2.PB6
U1.GPIO19 -- mosi -- U2.PA7
U1.GPIO16 -- miso -- U2.PA6
U1.GPIO18 -- sck -- U2.PA5
U1.GPIO17 -- cs -- U2.PA4
";
    let lowered = cw_doc::lower(&cw_lang::parse(&wired(name, CODE)).0).unwrap();
    let chip = Chip::of(&format!("STM32{}T6", name.to_uppercase())).unwrap();
    let sites = [Site::from("U1"), Site { chip: Some(Micro::Stm32(chip)), ..Site::from("U2") }];
    let image = |file: &str| Image::read(format!("{}/tests/firmware/{file}.elf", env!("CARGO_MANIFEST_DIR")).as_ref()).unwrap();
    let cache = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("stm32");
    let board = Board::new(chip, &image(&format!("stm32/{program}")), Some(8e6), &cache).unwrap();
    let programs = [
        Program { reference: "U1".into(), runs: Runs::Firmware(image("rp2040/ask")) },
        Program { reference: "U2".into(), runs: Runs::Stm32(Box::new(board)) },
    ];
    let mut cosim = Cosim::new(Circuit::new(&lowered.netlist, &lowered.library, &sites).unwrap(), &programs, None, true).unwrap();
    cosim.run(25 * MS).unwrap();
    let said = cosim.said();
    let of = |who: &str| -> String {
        said.iter().filter(|said| said.reference == who).map(|said| String::from_utf8_lossy(&said.bytes).replace('\r', "")).collect()
    };
    let passed = cosim.passed();
    let asked = "nobody: 1\nat 3: 1 3 11 ee 42\nat 8: 1 3 80 01 ff\nat 4: 1 1 ee\nswapped a5 11 80 01\nslowly ff 11 80 01\n";
    assert_eq!(of("U1"), asked, "{name}: {passed:?}");
    assert_eq!(of("U2"), "got 11ee42\n", "{name}");
    for line in ["write 42: 03 11 ee 42\n", "read 42: 80 01 ff\n", "10 7f 00 fe -> ff 11 80 01\n"] {
        assert!(passed.len() == 2 && passed.iter().all(|(_, text)| text.contains(line)), "{name}: {passed:?}");
    }
    assert_eq!(cosim.troubles(), [], "{name}");
}

#[test]
fn each_family_is_a_device() {
    if !has_renode() {
        return;
    }
    let all = [("f072cb", "device-f0"), ("f103c8", "device-f1"), ("f401cc", "device-f4"), ("g071rb", "device-g0"), ("l053r8", "device-l0"), ("l476rg", "device-l4"), ("g474re", "device-g4"), ("h743zi", "device-h7")];
    for some in all.chunks(4) {
        std::thread::scope(|scope| some.iter().for_each(|(chip, program)| _ = scope.spawn(|| serve(chip, program))));
    }
}
