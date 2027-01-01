//! The AVRs, by simavr. It is called as a program of its own, which is made of
//! `avr.c` and the user's simavr, and is spoken to over pipes: a crash there
//! stays there. What goes over its buses becomes levels here.

use std::collections::{BTreeMap, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use cw_core::tools;
use rp2350_emu::{I2cReply, SpiFrame, UartFrame};

use crate::analog::Probe;
use crate::design::{Scratch, Started, start};
use crate::engine::{Bits, Condition, Engine, Pins, SECOND, Time};
use crate::image::Image;
use crate::serial::{Hearer, Sender};
use crate::talk::Talk;
use crate::wires::{I2c, Part, Spi};

const HARNESS: &str = include_str!("avr.c");
/// After as long without a word on SPI a transfer is over: 100 µs.
const PAUSE: Time = 100_000_000;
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
    /// MOSI, MISO and SCK.
    spis: [[&'static str; 3]; PARTS],
    /// SDA and SCL.
    twis: [[&'static str; 2]; PARTS],
    /// The analog inputs, by their channels.
    analog: &'static [&'static str],
}

const NONE: (&str, &str) = ("", "");
const NO_SPI: [&str; 3] = [""; 3];
const NO_TWI: [&str; 2] = [""; 2];

/// Only those that pass the programs of `tests/avr.rs`.
const KINDS: [Kind; 6] = [
    Kind {
        chips: &[
            ("ATmega8", "atmega8"),
            ("ATmega48", "atmega48p"),
            ("ATmega88", "atmega88p"),
            ("ATmega168", "atmega168p"),
            ("ATmega328", "atmega328p"),
        ],
        uarts: [("D1", "D0"), NONE, NONE, NONE],
        spis: [["B3", "B4", "B5"], NO_SPI],
        twis: [["C4", "C5"], NO_TWI],
        analog: &["C0", "C1", "C2", "C3", "C4", "C5", "ADC6", "ADC7"],
    },
    Kind {
        chips: &[("ATmega16", "atmega16"), ("ATmega32", "atmega32")],
        uarts: [("D1", "D0"), NONE, NONE, NONE],
        spis: [["B5", "B6", "B7"], NO_SPI],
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
        spis: [["B5", "B6", "B7"], NO_SPI],
        twis: [["C1", "C0"], NO_TWI],
        analog: &["A0", "A1", "A2", "A3", "A4", "A5", "A6", "A7"],
    },
    Kind {
        chips: &[("ATmega128", "atmega128")],
        uarts: [("E1", "E0"), ("D3", "D2"), NONE, NONE],
        spis: [["B2", "B3", "B1"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "F2", "F3", "F4", "F5", "F6", "F7"],
    },
    Kind {
        chips: &[("ATmega1280", "atmega1280"), ("ATmega2560", "atmega2560")],
        uarts: [("E1", "E0"), ("D3", "D2"), ("H1", "H0"), ("J1", "J0")],
        spis: [["B2", "B3", "B1"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "F2", "F3", "F4", "F5", "F6", "F7", "K0", "K1", "K2", "K3", "K4", "K5", "K6", "K7"],
    },
    Kind {
        chips: &[("ATmega32U4", "atmega32u4")],
        uarts: [NONE, ("D3", "D2"), NONE, NONE],
        spis: [["B2", "B3", "B1"], NO_SPI],
        twis: [["D1", "D0"], NO_TWI],
        analog: &["F0", "F1", "", "", "F4", "F5", "F6", "F7", "D4", "D6", "D7", "B4", "B5", "B6"],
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

fn mask(name: &str) -> Bits {
    bit_of(name).map_or(0, |bit| 1 << bit)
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
            // An `ATmega328PB` has more on its pins.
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
    /// number in their names, if they have one, and its pins.
    pub fn console(&self) -> (&'static str, [u8; 2]) {
        let is_plain = ["ATmega8", "ATmega16", "ATmega32"].contains(&self.name);
        let at = self.kind.uarts.iter().position(|uart| *uart != NONE).unwrap_or(0);
        let (sends, hears) = self.kind.uarts[at];
        let number = if is_plain { "" } else { ["0", "1"][at.min(1)] };
        (number, [sends, hears].map(|pin| bit_of(pin).unwrap_or(0)))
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

/// How a bus is set up, as `avr.c` tells it. Of a bit in clocks; none when it
/// is off.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Bus {
    cycles: u32,
    flags: u8,
    bits: u8,
}

impl Bus {
    fn sends(self) -> bool {
        self.cycles > 0 && self.flags & 1 != 0
    }

    fn hears(self) -> bool {
        self.cycles > 0 && self.flags & 2 != 0
    }
}

/// Something that one side tells the other.
#[derive(Debug, Clone, Copy)]
struct Word {
    what: u8,
    unit: u8,
    value: u16,
    more: u32,
}

const ANSWER: usize = 8 + 3 * 16 + 8 * 8 + 4 + 3;

/// What the chip has last told.
#[derive(Debug, Clone, Copy, Default)]
struct Told {
    pins: Pins,
    uart: [Bus; UARTS],
    spi: [Bus; PARTS],
    twi: [Bus; PARTS],
    pc: u32,
    state: u8,
}

/// States of simavr's processor.
const SLEEPING: u8 = 3;
/// It sleeps with its interrupts off.
const DONE: u8 = 6;
const CRASHED: u8 = 7;

pub(crate) struct Avr {
    board: Board,
    process: Child,
    orders: ChildStdin,
    answers: BufReader<ChildStdout>,
    now: Time,
    /// What it has come to, which is a little ahead of the wires, and what of
    /// that the board sees already: its pins then, with the buses on them.
    told: Told,
    shown: Told,
    pins: Pins,
    since: Time,
    inputs: (Bits, Bits),
    wired: Bits,
    ports: [(Sender, Hearer); UARTS],
    i2c: [I2c; PARTS],
    spi: [Spi; PARTS],
    /// What goes over I2C and SPI, and what is on its way there.
    talks: [Talk; 2 * PARTS],
    parts: [Option<Part>; PARTS],
    /// Whether the next byte on I2C is an address.
    addresses: [bool; PARTS],
    bytes: [u8; PARTS],
    swapped: Time,
    selects: Bits,
    /// The others have come as far as this, and it can look at a wire.
    waited: bool,
    /// The channels that the converter takes, since when.
    measures: Option<(Time, u16, Option<u8>)>,
    probes: BTreeMap<u8, Probe>,
    /// What the chip is to hear when it goes on.
    news: Vec<Word>,
    said: [Vec<u8>; UARTS],
    /// What is typed to it, and when the next byte is through.
    typed: VecDeque<u8>,
    typed_at: Time,
    trouble: String,
}

/// Something on a bus: as in `rp.rs`.
#[derive(Clone, Copy)]
enum At {
    Sends(usize),
    Hears(usize),
    Typed(usize),
    I2c(usize),
    Spi(usize),
    Adc,
}

impl Avr {
    /// `volts` is its supply and `full` its reference.
    pub fn new(board: &Board, volts: f64, full: f64) -> Result<Avr, String> {
        let mut command = Command::new(&board.program);
        let thousandths = |volts: f64| ((volts * 1000.0).round() as u32).to_string();
        command.arg(board.chip.mcu).arg(format!("{:.0}", board.hertz)).args([thousandths(volts), thousandths(volts), thousandths(full)]);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let (process, orders, answers): Started = start(&mut command)?;
        let mut new = Avr {
            board: board.clone(),
            process,
            orders,
            answers,
            now: 0,
            told: Told::default(),
            shown: Told::default(),
            pins: Pins::default(),
            since: 0,
            inputs: (0, 0),
            wired: 0,
            ports: Default::default(),
            i2c: Default::default(),
            spi: Default::default(),
            talks: Default::default(),
            parts: [None; PARTS],
            addresses: [false; PARTS],
            bytes: [0; PARTS],
            swapped: 0,
            selects: 0,
            waited: false,
            measures: None,
            probes: BTreeMap::new(),
            news: Vec::new(),
            said: Default::default(),
            typed: VecDeque::new(),
            typed_at: 0,
            trouble: String::new(),
        };
        let flash = [&(board.flash.len() as u32).to_le_bytes()[..], &board.flash].concat();
        let begun = new.orders.write_all(&flash).and_then(|()| new.ask(b's', 0));
        begun.map_err(|_| format!("simavr does not take this program for an {}", board.chip.name))?;
        new.shown = new.told;
        new.pins = new.look();
        Ok(new)
    }

    /// The level at each pin, as the chip reads it.
    fn level(&self) -> Bits {
        let (mask, level) = self.inputs;
        mask & level | !mask & self.told.pins.up
    }

    fn is_high(&self, pin: &str) -> bool {
        self.level() & mask(pin) != 0
    }

    fn ask(&mut self, what: u8, until: Time) -> std::io::Result<()> {
        let mut order = vec![what];
        order.extend(until.to_le_bytes());
        order.extend(self.level().to_le_bytes());
        let news = std::mem::take(&mut self.news);
        order.push(news.len() as u8);
        for word in news {
            order.extend([word.what, word.unit]);
            order.extend(word.value.to_le_bytes());
            order.extend(word.more.to_le_bytes());
        }
        self.orders.write_all(&order)?;
        let mut answer = [0u8; ANSWER];
        self.answers.read_exact(&mut answer)?;
        let mut rest = &answer[..];
        self.now = Time::from_le_bytes(take(&mut rest));
        let [driven, high, up] = std::array::from_fn(|_| Bits::from_le_bytes(take(&mut rest)));
        let mut bus = |_| {
            let [a, b, c, d, flags, bits, _, _] = take(&mut rest);
            Bus { cycles: u32::from_le_bytes([a, b, c, d]), flags, bits }
        };
        let (uart, spi, twi) = (std::array::from_fn(&mut bus), std::array::from_fn(&mut bus), std::array::from_fn(&mut bus));
        let pc = u32::from_le_bytes(take(&mut rest));
        let [state, count, length] = take(&mut rest);
        self.told = Told { pins: Pins { driven, high, up, down: 0 }, uart, spi, twi, pc, state };
        let mut words = vec![0; 8 * usize::from(count)];
        self.answers.read_exact(&mut words)?;
        let mut trouble = vec![0; usize::from(length)];
        self.answers.read_exact(&mut trouble)?;
        self.trouble = String::from_utf8_lossy(&trouble).trim().to_string();
        for word in words.as_chunks::<8>().0 {
            self.take(Word {
                what: word[0],
                unit: word[1],
                value: u16::from_le_bytes([word[2], word[3]]),
                more: u32::from_le_bytes([word[4], word[5], word[6], word[7]]),
            });
        }
        Ok(())
    }

    /// How long a bit takes on a bus.
    fn bit(&self, bus: Bus) -> Time {
        (f64::from(bus.cycles) * SECOND as f64 / self.board.hertz) as Time
    }

    fn hertz(&self, bus: Bus) -> u64 {
        (self.board.hertz / f64::from(bus.cycles.max(1))) as u64
    }

    fn uart(&self, n: usize) -> (UartFrame, Time) {
        let bus = self.told.uart[n];
        let even = (bus.flags & 4 != 0).then_some(bus.flags & 8 == 0);
        let frame = UartFrame { data: bus.bits.min(8), even, stops: 1 + (bus.flags >> 4 & 1) };
        (frame, self.bit(bus))
    }

    fn hears(&self, n: usize) -> bool {
        self.told.uart[n].hears()
    }

    fn spi_frame(&self, n: usize) -> Option<SpiFrame> {
        let bus = self.told.spi[n];
        let is = |flag: u8| bus.flags & flag != 0;
        (bus.cycles > 0).then(|| SpiFrame { bits: 8, rests_high: is(2), second_edge: is(4), hz: self.hertz(bus) })
    }

    /// Takes what the program has for its buses, from now on.
    fn take(&mut self, word: Word) {
        let n = usize::from(word.unit);
        match word.what {
            b'U' => {
                let byte = word.value as u8;
                self.said[n].push(byte);
                if mask(self.board.chip.kind.uarts[n].0) & self.wired != 0 {
                    let (frame, bit) = self.uart(n);
                    self.ports[n].0.send(byte, frame, bit, self.now);
                }
            }
            b'X' => {
                if let Some(frame) = self.spi_frame(n) {
                    let byte = word.value as u8;
                    let last_first = self.told.spi[n].flags & 8 != 0;
                    self.bytes[n] = byte;
                    self.spi[n].begin(if last_first { byte.reverse_bits() } else { byte }.into(), frame, self.now);
                }
            }
            b'T' => {
                let part = match word.more as u8 {
                    b'S' => Part::Start,
                    b'W' => Part::Send(word.value as u8),
                    b'R' => Part::Read { acknowledge: word.value != 0 },
                    b'P' => Part::Stop,
                    // It is off, and lets go.
                    _ => {
                        (self.i2c[n], self.parts[n]) = (I2c::default(), None);
                        self.talks[n].end();
                        return;
                    }
                };
                self.parts[n] = Some(part);
                let hertz = self.hertz(self.told.twi[n]);
                self.i2c[n].part(part, hertz, self.now);
            }
            b'A' => self.measures = Some((self.now, word.value, (n == 1).then_some(word.more as u8))),
            // Its watchdog has reset it.
            b'Z' => self.clear(),
            _ => {}
        }
    }

    fn clear(&mut self) {
        (self.ports, self.i2c, self.spi) = Default::default();
        self.parts = [None; PARTS];
        self.measures = None;
        self.waited = false;
        self.news.clear();
        self.talks.iter_mut().for_each(Talk::end);
    }

    /// The pins as they are seen from outside.
    fn look(&self) -> Pins {
        let mut pins = self.shown.pins;
        let kind = self.board.chip.kind;
        for (n, (sends, hears)) in kind.uarts.iter().enumerate() {
            if self.shown.uart[n].sends() {
                let of = mask(sends);
                pins.driven |= of;
                pins.high = if self.ports[n].0.low { pins.high & !of } else { pins.high | of };
                pins.up &= !of;
            }
            if self.shown.uart[n].hears() {
                pins.driven &= !mask(hears);
            }
        }
        for n in 0..PARTS {
            if self.shown.spi[n].cycles > 0 {
                let [out, back, clock] = kind.spis[n].map(mask);
                // Its program says by the direction of a pin whether it is
                // used at all.
                let level = if self.spi[n].is_busy() { self.spi[n].clock } else { self.shown.spi[n].flags & 2 != 0 };
                for (of, high) in [(out, self.spi[n].out), (clock, level)] {
                    pins.high = if high { pins.high | of & pins.driven } else { pins.high & !of };
                }
                pins.driven &= !back;
            }
            if self.shown.twi[n].cycles > 0 {
                let [data, clock] = kind.twis[n].map(mask);
                for (of, low) in [(data, self.i2c[n].data_low), (clock, self.i2c[n].clock_low)] {
                    pins.driven = if low { pins.driven | of } else { pins.driven & !of };
                    pins.high &= !of;
                    pins.up &= if low { !of } else { Bits::MAX };
                }
            }
        }
        pins.high &= pins.driven;
        pins
    }

    fn has_changed(&mut self, at: Time) -> bool {
        let pins = self.look();
        let changed = pins != self.pins;
        if changed {
            (self.pins, self.since) = (pins, at);
        }
        changed
    }

    /// The port that hears what is typed.
    fn listener(&self) -> Option<usize> {
        (0..UARTS).find(|n| self.hears(*n))
    }

    /// What happens next on the buses: when, whether it looks at a wire, and
    /// where.
    fn next(&self) -> Option<(Time, bool, At)> {
        let of_port = |n: usize| {
            let (sender, hearer) = &self.ports[n];
            [sender.next().map(|at| (at, false, At::Sends(n))), hearer.next().map(|at| (at, true, At::Hears(n)))]
        };
        let of_bus = |n: usize| {
            let i2c = self.i2c[n].next().map(|(at, looks)| (at, looks, At::I2c(n)));
            [i2c, self.spi[n].next().map(|(at, looks)| (at, looks, At::Spi(n)))]
        };
        let typed = self.listener().filter(|_| !self.typed.is_empty()).map(|n| (self.typed_at, false, At::Typed(n)));
        let measures = self.measures.map(|(at, ..)| (at, true, At::Adc));
        (0..UARTS).flat_map(of_port).chain((0..PARTS).flat_map(of_bus)).flatten().chain(typed).chain(measures).min_by_key(|(at, ..)| *at)
    }

    /// When the chip hears of something next: until then it can go on alone.
    fn news_at(&self) -> Option<Time> {
        let heard = self.ports.iter().filter_map(|(_, hearer)| hearer.next());
        let through = self.i2c.iter().filter_map(I2c::end).chain(self.spi.iter().filter_map(Spi::end));
        let typed = (!self.typed.is_empty() && self.listener().is_some()).then_some(self.typed_at);
        heard.chain(through).chain(typed).chain(self.measures.map(|(at, ..)| at)).min()
    }

    fn tell(&mut self, what: u8, n: usize, value: u16, more: u32) {
        self.news.push(Word { what, unit: n as u8, value, more });
    }

    /// The program selects a device on SPI by a pin of its own: that which fell
    /// last before the transfer. Once it is high again that is over.
    fn select(&mut self) {
        let (before, now) = (self.shown.pins, self.told.pins);
        let fell = before.driven & before.high & now.driven & !now.high;
        if now.high & self.selects != 0 {
            self.talks[PARTS..].iter_mut().for_each(Talk::end);
            self.selects = 0;
        }
        if fell != 0 && !self.talks[PARTS..].iter().any(Talk::goes_on) {
            self.selects = fell;
        }
    }

    /// Does what is due on the buses. Says whether the others are to hear of
    /// it, or to come this far, before it goes on.
    fn talk(&mut self, until: Time) -> bool {
        loop {
            let due = self.next().filter(|(at, ..)| *at <= self.now.min(until));
            let Some((at, looks, what)) = due else {
                // What the program did meanwhile comes after all that was due.
                if self.next().is_none_or(|(at, ..)| at > self.now) {
                    self.select();
                    self.shown = self.told;
                }
                return self.has_changed(self.now);
            };
            if looks && !std::mem::replace(&mut self.waited, true) {
                return true;
            }
            self.waited = false;
            let kind = self.board.chip.kind;
            match what {
                At::Sends(n) => self.ports[n].0.pass(at),
                At::Hears(n) => {
                    if let Some(byte) = self.ports[n].1.pass(at) {
                        self.tell(b'u', n, byte.into(), 0);
                    }
                }
                At::Typed(n) => {
                    if let Some(byte) = self.typed.pop_front() {
                        self.tell(b'u', n, byte.into(), 0);
                        let (frame, bit) = self.uart(n);
                        self.typed_at = at + bit * u64::from(frame.bits());
                    }
                }
                At::I2c(n) => {
                    let [data, clock] = kind.twis[n].map(|pin| self.is_high(pin));
                    if let Some(reply) = self.i2c[n].step(data, clock) {
                        let (result, byte) = match reply {
                            I2cReply::Taken => (0, 0),
                            I2cReply::Byte(byte) => (0, byte),
                            I2cReply::Nobody | I2cReply::Refused => (1, 0),
                            I2cReply::Lost => (2, 0),
                        };
                        self.tell(b't', n, result, byte.into());
                        self.note(n, reply);
                    }
                }
                At::Spi(n) => {
                    let input = self.is_high(kind.spis[n][1]);
                    if let Some(word) = self.spi[n].step(input) {
                        let last_first = self.told.spi[n].flags & 8 != 0;
                        let byte = if last_first { (word as u8).reverse_bits() } else { word as u8 };
                        self.tell(b'x', n, byte.into(), 0);
                        self.talks[PARTS + n].swap(self.bytes[n].into(), byte.into(), 8);
                        self.swapped = at;
                    }
                }
                At::Adc => {
                    if let Some((at, plus, minus)) = self.measures.take() {
                        let volts = |channel: usize| {
                            let bit = kind.analog.get(channel).and_then(|pin| bit_of(pin));
                            bit.and_then(|bit| self.probes.get(&bit)).map_or(0.0, |probe| probe.at(at))
                        };
                        let (plus, minus) = (volts(plus.into()), minus.map_or(0.0, |channel| volts(channel.into())));
                        // As a whole number with its sign.
                        let millionths = |volts: f64| (volts * 1e6).clamp(-5e8, 5e8) as i32 as u32;
                        self.tell(b'a', 1, 0, millionths(minus));
                        self.tell(b'a', 0, 0, millionths(plus));
                    }
                }
            }
            if self.has_changed(at) {
                return true;
            }
        }
    }

    /// Notes what has gone over I2C.
    fn note(&mut self, n: usize, reply: I2cReply) {
        let (talk, Some(part)) = (&mut self.talks[n], self.parts[n].take()) else { return };
        let is_address = std::mem::replace(&mut self.addresses[n], part == Part::Start);
        match (part, reply) {
            (_, I2cReply::Lost) => {
                talk.add("the data line stays low");
                talk.end();
            }
            (Part::Send(byte), _) if is_address => {
                talk.begin(byte >> 1, byte & 1 == 1);
                if reply == I2cReply::Refused {
                    talk.add("no answer");
                }
            }
            (Part::Send(byte), _) => {
                talk.byte(byte);
                if reply == I2cReply::Refused {
                    talk.add("refused");
                }
            }
            (Part::Read { .. }, I2cReply::Byte(byte)) => talk.byte(byte),
            (Part::Stop, _) => talk.end(),
            _ => {}
        }
    }
}

/// The next bytes of an answer.
fn take<const N: usize>(rest: &mut &[u8]) -> [u8; N] {
    let (first, others) = rest.split_at(N);
    *rest = others;
    std::array::from_fn(|index| first[index])
}

impl Drop for Avr {
    fn drop(&mut self) {
        // It may have ended by itself.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Engine for Avr {
    fn now(&self) -> Time {
        self.now
    }

    fn reached(&self) -> Time {
        self.next().map_or(self.now, |(at, ..)| at.min(self.now))
    }

    fn since(&self) -> Time {
        self.since
    }

    fn reset(&mut self) {
        self.clear();
        // What is wrong shows when it runs next.
        let _ = self.ask(b'z', 0);
        self.shown = self.told;
        (self.pins, self.since) = (self.look(), self.now);
    }

    fn skip(&mut self, until: Time) {
        let before = self.now;
        let _ = self.ask(b's', until);
        self.now = self.now.max(before).max(until);
    }

    fn run(&mut self, until: Time) -> Result<(), String> {
        loop {
            if self.talk(until) || self.now >= until {
                return Ok(());
            }
            let to = self.news_at().map_or(until, |at| at.min(until)).max(self.now + 1);
            self.ask(b'r', to).map_err(|error| format!("simavr broke off: {error}"))?;
        }
    }

    fn pins(&self) -> Pins {
        self.pins
    }

    fn set_inputs(&mut self, at: Time, mask_: Bits, level: Bits) {
        self.inputs = (mask_, level);
        for n in 0..UARTS {
            // A wire that nothing holds is at rest.
            let of = mask(self.board.chip.kind.uarts[n].1) & mask_;
            if of != 0 && self.hears(n) {
                let (frame, bit) = self.uart(n);
                self.ports[n].1.level(level & of != 0, at, frame, bit);
            }
        }
    }

    fn wire(&mut self, pins: Bits) {
        self.wired = pins;
    }

    fn probe(&mut self, gpio: u8, probe: Probe, _: f64) {
        self.probes.insert(gpio, probe);
    }

    fn passed(&mut self) -> String {
        if self.now > self.swapped + PAUSE {
            self.talks[PARTS..].iter_mut().for_each(Talk::end);
        }
        self.talks.iter_mut().map(Talk::take).collect()
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        let said = self.said.iter_mut().enumerate().filter(|(_, bytes)| !bytes.is_empty());
        said.map(|(n, bytes)| (n as u8, std::mem::take(bytes))).collect()
    }

    fn send(&mut self, bytes: &[u8]) {
        if self.typed.is_empty() {
            self.typed_at = self.typed_at.max(self.now);
        }
        self.typed.extend(bytes);
    }

    fn condition(&self) -> Condition {
        match self.told.state {
            SLEEPING | DONE => Condition::Asleep,
            CRASHED => {
                let why = if self.trouble.is_empty() { "the processor has stopped" } else { self.trouble.trim_start_matches("CORE: ") };
                Condition::Stopped(format!("{why}, at {:#06x}", self.told.pc))
            }
            _ => Condition::Running,
        }
    }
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
            ("Arduino_Nano_v3.x", "ATmega328"),
        ] {
            assert_eq!(name(text), Some(known), "{text}");
        }
        for text in ["ATmega328PB-A", "ATtiny85-20P", "ATmega4809-A", "Arduino_Nano_Every", "Arduino_UNO_R4_WiFi", "RP2040", "ATmega"] {
            assert_eq!(name(text), None, "{text}");
        }
        assert!(Chip::of("ATmega328P").unwrap().runs("atmega328"));
        assert!(!Chip::of("ATmega328P").unwrap().runs("atmega2560"));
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
