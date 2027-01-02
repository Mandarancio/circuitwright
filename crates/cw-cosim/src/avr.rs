//! The AVRs, by simavr. It is called as a program of its own, which is made of
//! `avr.c` and the user's simavr, and is spoken to over pipes: a crash there
//! stays there. `remote.rs` has the talk with it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cw_core::tools;

use crate::design::{Scratch, Started, start};
use crate::image::Image;
use crate::remote::{self, Link, Process, Remote};

const HARNESS: &str = include_str!("avr.c");
/// The clock of a chip whose fuses are as they come from the factory: its own
/// oscillator of 8 MHz, by eight.
pub const AS_NEW: f64 = 1e6;
/// The pins that are only analog inputs, after those of the ports.
const ANALOG: u8 = 96;
const UARTS: usize = 4;
const PARTS: usize = 2;

/// A group of chips with the same things on the same pins. A pin is called by
/// its port and bit: `D1`.
#[derive(Debug, PartialEq)]
pub struct Kind {
    /// As the maker writes them, without `P`, `A` and the package, and what
    /// simavr calls each.
    chips: &'static [(&'static str, &'static str)],
    /// What a serial port sends on and hears.
    uarts: [(&'static str, &'static str); UARTS],
    /// MOSI, MISO, SCK and SS.
    spis: [[&'static str; 4]; PARTS],
    /// SDA and SCL.
    twis: [[&'static str; 2]; PARTS],
    /// The analog inputs, by their channels.
    analog: &'static [&'static str],
}

const NONE: (&str, &str) = ("", "");
const NO_SPI: [&str; 4] = [""; 4];
const NO_TWI: [&str; 2] = [""; 2];

/// Only those that pass the programs of `tests/avr.rs`.
const KINDS: [Kind; 10] = [
    Kind {
        chips: &[
            ("ATmega8", "atmega8"),
            ("ATmega48", "atmega48p"),
            ("ATmega88", "atmega88p"),
            ("ATmega168", "atmega168p"),
            ("ATmega328", "atmega328p"),
        ],
        uarts: [("D1", "D0"), NONE, NONE, NONE],
        spis: [["B3", "B4", "B5", "B2"], NO_SPI],
        twis: [["C4", "C5"], NO_TWI],
        analog: &["C0", "C1", "C2", "C3", "C4", "C5", "ADC6", "ADC7"],
    },
    Kind {
        chips: &[("ATmega16", "atmega16"), ("ATmega32", "atmega32")],
        uarts: [("D1", "D0"), NONE, NONE, NONE],
        spis: [["B5", "B6", "B7", "B4"], NO_SPI],
        twis: [["C1", "C0"], NO_TWI],
        analog: &["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"],
    },
    Kind {
        chips: &[
            ("ATmega164", "atmega164p"),
            ("ATmega324", "atmega324p"),
            ("ATmega644", "atmega644p"),
            ("ATmega1284", "atmega1284p"),
        ],
        uarts: [("D1", "D0"), ("D3", "D2"), NONE, NONE],
        spis: [["B5", "B6", "B7", "B4"], NO_SPI],
        twis: [["C1", "C0"], NO_TWI],
        analog: &["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"],
    },
    Kind {
        chips: &[("ATmega128", "atmega128")],
        uarts: [("E1", "E0"), ("D3", "D2"), NONE, NONE],
        spis: [["B2", "B3", "B1", "B0"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "F2", "F3", "F4", "F5", "F6", "F7"],
    },
    Kind {
        chips: &[("ATmega1280", "atmega1280"), ("ATmega2560", "atmega2560")],
        uarts: [("E1", "E0"), ("D3", "D2"), ("H1", "H0"), ("J1", "J0")],
        spis: [["B2", "B3", "B1", "B0"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "K0", "K1", "K2", "K3", "K4", "K5", "K6", "K7"],
    },
    Kind {
        chips: &[("ATmega32U4", "atmega32u4")],
        uarts: [NONE, ("D3", "D2"), NONE, NONE],
        spis: [["B2", "B3", "B1", "B0"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "", "", "F4", "F5", "F6", "F7", "D4", "D6", "D7", "B4", "B5", "B6"],
    },
    Kind {
        chips: &[("ATmega328PB", "atmega328pb")],
        uarts: [("D1", "D0"), ("B3", "B4"), NONE, NONE],
        spis: [["B3", "B4", "B5", "B2"], ["E3", "C0", "C1", "E2"]],
        twis: [["C4", "C5"], ["E0", "E1"]],
        analog: &["C0", "C1", "C2", "C3", "C4", "C5", "E2", "E3"],
    },
    // These have half of a bus, for I2C and SPI, which is all at the pins.
    Kind {
        chips: &[("ATtiny25", "attiny25"), ("ATtiny45", "attiny45"), ("ATtiny85", "attiny85")],
        uarts: [NONE; UARTS],
        spis: [NO_SPI; PARTS],
        twis: [NO_TWI; PARTS],
        analog: &["B5", "B2", "B4", "B3"],
    },
    Kind {
        chips: &[("ATtiny24", "attiny24"), ("ATtiny44", "attiny44"), ("ATtiny84", "attiny84")],
        uarts: [NONE; UARTS],
        spis: [NO_SPI; PARTS],
        twis: [NO_TWI; PARTS],
        analog: &["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"],
    },
    Kind {
        chips: &[("ATtiny2313", "attiny2313"), ("ATtiny4313", "attiny4313")],
        uarts: [("D1", "D0"), NONE, NONE, NONE],
        spis: [NO_SPI; PARTS],
        twis: [NO_TWI; PARTS],
        analog: &[],
    },
];

/// The bit of a pin: `B5`, `PB5` or `ADC6`.
fn bit_of(name: &str) -> Option<u8> {
    if let Some(number) = name.strip_prefix("ADC") {
        return number.parse().ok().filter(|number| *number < 16).map(|number: u8| ANALOG + number);
    }
    let [letter @ b'A'..=b'L', bit @ b'0'..=b'7'] = *name.strip_prefix('P').unwrap_or(name).as_bytes() else { return None };
    // There is no port I.
    (letter != b'I').then(|| (letter - b'A' - u8::from(letter > b'I')) * 8 + (bit - b'0'))
}

/// The number of a pin, or one that none has.
fn place(name: &str) -> u8 {
    bit_of(name).unwrap_or(u8::MAX)
}

/// Where a board's own names of the pins lead: the Arduino Uno and Nano.
fn on_arduino(name: &str) -> Option<&'static str> {
    const DIGITAL: [&str; 14] = ["D0", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "B0", "B1", "B2", "B3", "B4", "B5"];
    const ANALOG: [&str; 8] = ["C0", "C1", "C2", "C3", "C4", "C5", "ADC6", "ADC7"];
    let (pins, number) = match name.strip_prefix('D') {
        Some(number) => (&DIGITAL[..], number),
        None => (&ANALOG[..], name.strip_prefix('A')?),
    };
    pins.get(number.parse::<usize>().ok()?).copied()
}

/// An AVR that we know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chip {
    kind: &'static Kind,
    /// As one writes it.
    pub name: &'static str,
    /// What simavr calls it.
    mcu: &'static str,
    /// It is on an Arduino, which has a crystal and names of its own.
    pub is_arduino: bool,
}

impl Chip {
    /// The chip that a part is, by the name of its symbol or its value:
    /// `ATmega328P-AU`, `Arduino_UNO_R3`.
    pub fn of(name: &str) -> Option<Chip> {
        let name = name.to_uppercase();
        let chip = |wanted: &str, is_arduino| {
            KINDS.iter().find_map(|kind| {
                let (name, mcu) = kind.chips.iter().find(|(name, _)| name.eq_ignore_ascii_case(wanted))?;
                Some(Chip { kind, name, mcu, is_arduino })
            })
        };
        let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        if words.contains(&"ARDUINO") {
            let is_classic = words.contains(&"UNO") && !words.iter().any(|word| ["R4", "Q", "WIFI", "MINIMA"].contains(word))
                || words.contains(&"NANO") && words.iter().any(|word| ["V2", "V3"].contains(word));
            return is_classic.then(|| chip("ATMEGA328", true)).flatten();
        }
        words.into_iter().find_map(|word| {
            // `ATmega48PA`, `ATmega1284P` and `ATmega16L` are as those without.
            let plain = ["PA", "P", "A", "L", "V"].into_iter().find_map(|end| word.strip_suffix(end));
            chip(word, false).or_else(|| chip(plain?, false))
        })
    }

    /// Whether a program for `device`, as avr-gcc calls it, is for this one.
    pub fn runs(&self, device: &str) -> bool {
        Chip::of(device).is_some_and(|other| other.name == self.name)
    }

    /// The number of a pin and what it is called, by its name in a symbol:
    /// `PB5`, `XTAL1/PB6`, `D0/RX`.
    pub fn pin(&self, name: &str) -> Option<(u8, String)> {
        let plain = name.replace("~{", "").replace('}', "").to_uppercase();
        plain.split(['/', '_', '(', ')', ' ']).find_map(|word| {
            if self.is_arduino {
                return Some((bit_of(on_arduino(word)?)?, word.to_string()));
            }
            let is_port = word.starts_with('P') || word.starts_with("ADC");
            Some((bit_of(word).filter(|_| is_port)?, word.to_string()))
        })
    }

    /// The chips that run here, as one writes them.
    pub fn all() -> impl Iterator<Item = &'static str> {
        KINDS.iter().flat_map(|kind| kind.chips.iter().map(|(name, _)| *name))
    }

    /// The registers of the serial port for a program to begin with: the
    /// number in their names, if they have one, and its pins. Most of the
    /// small ones have none.
    pub fn console(&self) -> Option<(&'static str, [u8; 2])> {
        let is_plain = ["ATmega8", "ATmega16", "ATmega32", "ATtiny2313", "ATtiny4313"].contains(&self.name);
        let at = self.kind.uarts.iter().position(|uart| *uart != NONE)?;
        let (sends, hears) = self.kind.uarts[at];
        let number = if is_plain { "" } else { ["0", "1"][at.min(1)] };
        Some((number, [sends, hears].map(|pin| bit_of(pin).unwrap_or(0))))
    }

    /// The light on the board of an Arduino.
    pub(crate) fn light(&self) -> Option<u8> {
        if self.is_arduino { bit_of("B5") } else { None }
    }

    /// As avr-gcc and simavr call it.
    pub fn mcu(&self) -> &'static str {
        self.mcu
    }
}

/// A chip that is ready to run its program.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub chip: Chip,
    hertz: f64,
    flash: Vec<u8>,
    /// Ours around simavr.
    program: PathBuf,
}

/// Where the headers of simavr are, and what links it.
fn simavr() -> Result<(PathBuf, Vec<PathBuf>), String> {
    let root = tools::place(tools::SIMAVR).ok_or("simavr, which runs the programs of AVRs, is not found: see Settings, Tools")?;
    let installed = root.join("include/simavr");
    if installed.is_dir() {
        return Ok((installed, Vec::new()));
    }
    // As its own make leaves it, by the kind of computer.
    let made = std::fs::read_dir(root.join("simavr")).into_iter().flatten().flatten();
    let library = made.map(|entry| entry.path().join("libsimavr.a")).find(|library| library.is_file());
    let library = library.ok_or_else(|| {
        format!("simavr in {} is not built: make -C {0}/simavr RELEASE=1; see Settings, Tools", root.display())
    })?;
    Ok((root.join("simavr/sim"), vec![library]))
}

/// The program around simavr. It is made once, and kept in the folder `cache`,
/// which is the user's and not a project's.
fn harness(cache: &Path) -> Result<PathBuf, String> {
    let (headers, library) = simavr()?;
    let mut hasher = DefaultHasher::new();
    (HARNESS, &headers, &library).hash(&mut hasher);
    for file in library.iter().chain([&headers.join("sim_avr.h")]) {
        file.metadata().and_then(|data| data.modified()).ok().hash(&mut hasher);
    }
    let program = cache.join(format!("avr-{:016x}{}", hasher.finish(), std::env::consts::EXE_SUFFIX));
    if program.is_file() {
        return Ok(program);
    }
    let compiler = tools::place(tools::COMPILER).ok_or("the C++ compiler, which builds what runs an AVR, is not found: see Settings, Tools")?;
    let scratch = Scratch::new(cache)?;
    let made = |error: std::io::Error| format!("cannot write in {}: {error}", cache.display());
    std::fs::write(scratch.0.join("avr.c"), HARNESS).map_err(made)?;
    let build = |more: &[&str]| -> Result<(), String> {
        let mut command = Command::new(&compiler);
        command.current_dir(&scratch.0).args(["-x", "c", "-O2", "-w"]).arg(format!("-I{}", headers.display())).args(["avr.c", "-x", "none"]);
        command.args(&library).args(more).args(["-o", "avr"]).stdin(Stdio::null());
        let done = command.output().map_err(|error| format!("cannot run {}: {error}", compiler.display()))?;
        let text = String::from_utf8_lossy(&done.stderr);
        let first = text.lines().find(|line| line.contains("error") || line.contains("undefined")).unwrap_or("it failed");
        if done.status.success() { Ok(()) } else { Err(format!("what runs an AVR does not build with this simavr: {}", first.trim())) }
    };
    // It reads programs itself with libelf, which we do not need; whether it
    // has to be there depends on how simavr was linked.
    match library.is_empty() {
        true => build(&["-lsimavr"]).or_else(|_| build(&["-lsimavr", "-lelf"])),
        false => build(&["-lelf"]),
    }?;
    std::fs::rename(scratch.0.join("avr"), &program).map_err(made)?;
    Ok(program)
}

impl Board {
    /// Puts a program on a chip with a clock of so many hertz.
    pub fn new(chip: Chip, image: &Image, hertz: f64, cache: &Path) -> Result<Board, String> {
        let size = image.parts.iter().map(|(at, bytes)| *at as usize + bytes.len()).max().unwrap_or(0);
        if size > 256 << 10 {
            return Err(format!("the program does not fit into the flash of an {}", chip.name));
        }
        let mut flash = vec![0xff; size];
        for (at, bytes) in &image.parts {
            let at = *at as usize;
            flash[at..at + bytes.len()].copy_from_slice(bytes);
        }
        if !(1e3..=40e6).contains(&hertz) {
            return Err(format!("an {} does not run at {hertz} Hz", chip.name));
        }
        Ok(Board { chip, hertz, flash, program: harness(cache)? })
    }
}

/// Starts a chip. `volts` is its supply and `full` its reference.
pub(crate) fn run(board: &Board, volts: f64, full: f64) -> Result<Remote, String> {
    let mut command = Command::new(&board.program);
    let thousandths = |volts: f64| ((volts * 1000.0).round() as u32).to_string();
    command.arg(board.chip.mcu).arg(format!("{:.0}", board.hertz)).args([thousandths(volts), thousandths(volts), thousandths(full)]);
    command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let (process, mut orders, answers): Started = start(&mut command)?;
    let process = Process(process);
    let kind = board.chip.kind;
    let uart = |n: usize| kind.uarts.get(n).map_or([u8::MAX; 4], |(sends, hears)| [place(sends), place(hears), u8::MAX, u8::MAX]);
    let spi = |n: usize| kind.spis.get(n).map_or([u8::MAX; 4], |lines| lines.map(place));
    let twi = |n: usize| kind.twis.get(n).map_or([u8::MAX; 4], |[data, clock]| [place(data), place(clock), u8::MAX, 0]);
    let fixed = std::array::from_fn(|n| match n.checked_sub(remote::UARTS) {
        None => uart(n),
        Some(n) if n < remote::PARTS => spi(n),
        Some(n) => twi(n - remote::PARTS),
    });
    let refused = |_| format!("simavr does not take this program for an {}", board.chip.name);
    let flash = [&(board.flash.len() as u32).to_le_bytes()[..], &board.flash].concat();
    orders.write_all(&flash).map_err(refused)?;
    let analog = kind.analog.iter().map(|pin| bit_of(pin)).collect();
    Remote::new(Link { name: "simavr", _process: process, orders: Box::new(orders), answers: Box::new(answers), fixed: Some(fixed), analog, arch: crate::debug::Arch::Avr, cores: 1, words: Default::default() }).map_err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_known_by_its_names() {
        let name = |text: &str| Chip::of(text).map(|chip| chip.name);
        for (text, known) in [
            ("ATmega328P-AU", "ATmega328"),
            ("MCU_Microchip_ATmega:ATmega328-P", "ATmega328"),
            ("atmega48pa", "ATmega48"),
            ("ATmega8L-8P", "ATmega8"),
            ("ATmega2560-16A", "ATmega2560"),
            ("Arduino_UNO_R3", "ATmega328"),
            ("ATmega328PB-A", "ATmega328PB"),
            ("MCU_Microchip_ATtiny:ATtiny85-20P", "ATtiny85"),
            ("ATtiny2313A-P", "ATtiny2313"),
            ("ATtiny84V-10SS", "ATtiny84"),
            ("Arduino_Nano_v3.x", "ATmega328"),
        ] {
            assert_eq!(name(text), Some(known), "{text}");
        }
        for text in ["ATtiny13A", "ATtiny1614-SS", "ATmega4809-A", "Arduino_Nano_Every", "Arduino_UNO_R4_WiFi", "RP2040", "ATmega"] {
            assert_eq!(name(text), None, "{text}");
        }
        assert!(Chip::of("ATmega328P").unwrap().runs("atmega328"));
        assert!(!Chip::of("ATmega328P").unwrap().runs("atmega2560"));
    }

    #[test]
    fn both_sides_tell_of_as_many_buses() {
        let told = format!("Told uart[{}], spi[{1}], twi[{1}];", remote::UARTS, remote::PARTS);
        assert!(HARNESS.contains(&told), "avr.c has no `{told}`");
    }

    #[test]
    fn a_pin_is_known_by_its_names() {
        let chip = Chip::of("ATmega328P").unwrap();
        let bit = |chip: &Chip, name: &str| chip.pin(name).map(|(bit, _)| bit);
        assert_eq!(["PB5", "XTAL1/PB6", "~{RESET}/PC6", "ADC7", "AREF", "AVCC", "GND"].map(|name| bit(&chip, name)),
            [Some(13), Some(14), Some(22), Some(103), None, None, None]);
        let uno = Chip::of("Arduino_UNO_R3").unwrap();
        assert_eq!(["D13", "D0/RX", "SDA/A4", "A0", "VIN"].map(|name| bit(&uno, name)), [Some(13), Some(24), Some(20), Some(16), None]);
        assert_eq!(["A0", "PH0", "PI0", "PJ0", "PL7", "PL8", "PB"].map(bit_of), [Some(0), Some(56), None, Some(64), Some(87), None, None]);
    }
}
