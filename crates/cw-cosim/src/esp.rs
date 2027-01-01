//! Espressif's chips, by their own emulator, esp-emu. It runs as a program of
//! its own and lets us hold its clock. What it has to say comes over two sockets
//! of this computer: its bus for devices, with the time of each edge, and its
//! port for GDB, where we read how the program has set up its pins. `Side` makes
//! of both what `remote.rs` asks the other harnesses for.

use std::collections::VecDeque;
use std::io::{BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use cw_core::tools;

use crate::design::Scratch;
use crate::engine::{Bits, Time};
use crate::image::Image;
use crate::remote::{Link, PARTS, Process, Remote, UARTS};

/// How far it runs at a time. It hears of its inputs so much later at most.
const STEP: Time = 10_000_000;
/// The least that it runs at all.
const LEAST: Time = 1_000_000;
/// After as many steps all registers are read.
const RARELY: u64 = 10;
const NANO: Time = 1000;
const PATIENCE: Duration = Duration::from_secs(20);
/// Its crystal, and the clock of most of its parts.
const CRYSTAL: u64 = 40_000_000;
const BUS: u64 = 80_000_000;
/// No pin.
const NO: u8 = u8::MAX;

/// Chips with the same things at the same places.
#[derive(Debug, PartialEq)]
struct Kind {
    /// As one writes it.
    name: &'static str,
    /// What the emulator calls it, and the number that its programs have.
    called: &'static str,
    id: u16,
    pins: u8,
    /// The pads that go to its flash, and that of them which selects for us:
    /// see `SELECT`.
    flash: Bits,
    spare: u8,
    /// Those with a converter.
    analog: &'static [u8],
}

/// Only those that pass the program of `tests/esp.rs`.
const KINDS: [Kind; 1] =
    [Kind { name: "ESP32-C3", called: "esp32c3", id: 5, pins: 22, flash: 0x3_f800, spare: 11, analog: &[0, 1, 2, 3, 4, 5] }];

/// A chip of Espressif's that we know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chip {
    kind: &'static Kind,
}

impl Chip {
    /// The chip that a part is, by the name of its symbol or its value:
    /// `ESP32-C3-WROOM-02`, `esp32c3`.
    pub fn of(name: &str) -> Option<Chip> {
        let name: String = name.rsplit(':').next()?.to_uppercase().chars().filter(char::is_ascii_alphanumeric).collect();
        let after = &name[name.find("ESP32")?..];
        KINDS.iter().find(|kind| after.starts_with(&kind.called.to_uppercase())).map(|kind| Chip { kind })
    }

    pub fn name(&self) -> &'static str {
        self.kind.name
    }

    /// Those that run here, as one writes them.
    pub fn all() -> impl Iterator<Item = &'static str> {
        KINDS.iter().map(|kind| kind.name)
    }

    /// What its programs are for: `esp32c3`.
    pub fn device(&self) -> &'static str {
        self.kind.called
    }

    /// The number of a pin and what it is called, by its name in a symbol:
    /// `GPIO4`, `IO4`, `GPIO20/U0RXD`, `U0TXD`.
    pub fn pin(&self, name: &str) -> Option<(u8, String)> {
        let number = name.to_uppercase().split(['/', '-', '_', '(', ')', ' ']).find_map(|word| {
            let digits = word.strip_prefix("GPIO").or(word.strip_prefix("IO"))?;
            digits.parse::<u8>().ok()
        });
        // The modules call these two by what they usually are.
        let number = number.or_else(|| match name.to_uppercase().as_str() {
            "U0RXD" | "RXD0" | "RXD" | "RX" => Some(20),
            "U0TXD" | "TXD0" | "TXD" | "TX" => Some(21),
            _ => None,
        })?;
        (number < self.kind.pins && self.kind.flash >> number & 1 == 0).then(|| (number, format!("GPIO{number}")))
    }
}

/// The chip that an image of a flash is for, by the head of its bootloader.
pub(crate) fn device_of(id: u16) -> Option<&'static str> {
    KINDS.iter().find(|kind| kind.id == id).map(|kind| kind.called)
}

/// A chip that is ready to run its program.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub chip: Chip,
    flash: Vec<u8>,
    /// A folder of the user's, for the image while it runs.
    cache: PathBuf,
}

impl Board {
    pub fn new(chip: Chip, image: &Image, cache: &Path) -> Result<Board, String> {
        tools::place(tools::ESP_EMU).ok_or("esp-emu, which runs the programs of ESP32 chips, is not found: see Settings, Tools")?;
        let (_, bytes) = image.parts.first().ok_or("there is no program in it")?;
        // The size of the flash is in the head of the bootloader.
        let size = 0x10_0000usize << (bytes.get(3).copied().unwrap_or(0x20) >> 4).min(4);
        let mut flash = bytes.clone();
        flash.resize(size.max(bytes.len()), 0xff);
        Ok(Board { chip, flash, cache: cache.to_path_buf() })
    }
}

/// A field of a message, by its number.
#[derive(Debug, Clone, Copy)]
enum Field<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn varint(mut value: u64, to: &mut Vec<u8>) {
    while value > 0x7f {
        to.push(value as u8 | 0x80);
        value >>= 7;
    }
    to.push(value as u8);
}

/// A number as a field. One that is 0 is told too, for some have to be there.
fn number(field: u32, value: u64) -> Vec<u8> {
    let mut to = Vec::new();
    varint(u64::from(field) << 3, &mut to);
    varint(value, &mut to);
    to
}

fn inner(field: u32, bytes: &[u8]) -> Vec<u8> {
    let mut to = Vec::new();
    varint(u64::from(field) << 3 | 2, &mut to);
    varint(bytes.len() as u64, &mut to);
    to.extend(bytes);
    to
}

/// What is in a message. What does not read ends it.
fn fields(mut bytes: &[u8]) -> Vec<(u32, Field<'_>)> {
    fn read(bytes: &mut &[u8]) -> Option<u64> {
        let mut value = 0;
        for shift in (0..64).step_by(7) {
            let (first, rest) = bytes.split_first()?;
            *bytes = rest;
            value |= u64::from(first & 0x7f) << shift;
            if first & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    }
    let mut next = || {
        let head = read(&mut bytes)?;
        let value = match head & 7 {
            0 => Field::Number(read(&mut bytes)?),
            kind => {
                let length = match kind {
                    1 => 8,
                    2 => read(&mut bytes)? as usize,
                    5 => 4,
                    _ => return None,
                };
                let (first, rest) = bytes.split_at_checked(length)?;
                bytes = rest;
                Field::Bytes(first)
            }
        };
        Some(((head >> 3) as u32, value))
    };
    std::iter::from_fn(&mut next).collect()
}

fn of_field(all: &[(u32, Field)], wanted: u32) -> u64 {
    all.iter().find_map(|(field, value)| match value {
        Field::Number(number) if *field == wanted => Some(*number),
        _ => None,
    }).unwrap_or(0)
}

fn in_field<'a>(all: &[(u32, Field<'a>)], wanted: u32) -> Option<&'a [u8]> {
    all.iter().find_map(|(field, value)| match value {
        Field::Bytes(bytes) if *field == wanted => Some(*bytes),
        _ => None,
    })
}

/// One that the chip leads, as the emulator asks for it, and how far it is on
/// the wires.
#[derive(Debug, Clone, Default)]
struct Transfer {
    id: u64,
    /// Whether the chip waits for the answer.
    asks: bool,
    is_spi: bool,
    /// The parts of I2C, and the words of SPI, that are still to come.
    parts: VecDeque<(u8, u8)>,
    /// The one that is on the wires.
    part: u8,
    /// Of SPI how many words go before those that are read.
    head: usize,
    wanted: usize,
    read: Vec<u8>,
    refused: bool,
    /// Of SPI the level that the controller's own select has afterwards.
    selects: bool,
}

#[derive(Debug, Clone)]
enum Event {
    Level(u8, bool),
    Said(u8, Vec<u8>),
    Transfer(Transfer),
    Reset,
}

/// How the program has set up its pins and buses, as of a moment ago.
#[derive(Debug, Clone, Default, PartialEq)]
struct Setup {
    enabled: Bits,
    up: Bits,
    down: Bits,
    /// Those that only pull low.
    open: Bits,
    uart: [Port; 2],
    /// SDA, SCL and the clock.
    i2c: (u8, u8, u64),
    /// MOSI, MISO, SCK and what it selects with itself.
    spi: [u8; 4],
    spi_hertz: u64,
    rests_high: bool,
    second_edge: bool,
    /// The select of the controller that it has left on for no reason.
    selects: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Port {
    sends: u8,
    hears: u8,
    baud: u64,
    /// As in a `Bus`.
    flags: u8,
    bits: u8,
}

impl Default for Port {
    fn default() -> Port {
        Port { sends: NO, hears: NO, baud: 115_200, flags: 0, bits: 8 }
    }
}

/// The registers that tell how the pins are set up: where, and how many bytes.
/// The first two are read at each step, the others when those have changed and
/// now and then, and those of SPI, which come last, also while it is in use.
const LOOKS: [(u32, usize); 9] = [
    (0x6000_4004, 0x20), // the levels and directions
    (0x6000_4554, 0x58), // what each pin gives
    (0x6000_4154, 0x104), // which pin each part hears
    (0x6000_4074, 0x58), // open drain
    (0x6000_9004, 0x58), // the function and the pulls of each pin
    (0x6000_0014, 0x68), // the first serial port
    (0x6001_0014, 0x68), // the second
    (0x6001_3000, 0x58), // I2C
    (0x6002_4008, 0x1c), // SPI
];
/// The numbers of the signals in the matrix of its pins.
const U0TXD: u32 = 6;
const U0RXD: usize = 6;
const U1TXD: u32 = 9;
const U1RXD: usize = 9;
const SCL: u32 = 53;
const SDA: u32 = 54;
const SPI_CLOCK: u32 = 63;
const SPI_MISO: usize = 64;
const SPI_MOSI: u32 = 65;
const SPI_SELECT: u32 = 68;
/// The register with the selects of SPI.
const MISC: u32 = 0x6002_4020;

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

impl Setup {
    /// Reads the registers of `LOOKS`.
    fn of(kind: &Kind, read: &[Vec<u8>]) -> Setup {
        let mut new = Setup { i2c: (NO, NO, 100_000), spi: [NO; 4], ..Setup::default() };
        // Its first words come before anything can be read.
        new.uart[0] = Port { sends: 21, hears: 20, ..Port::default() };
        let [pins, gives, hears, pads, mux, u0, u1, i2c, spi] = read else { return new };
        new.enabled = Bits::from(word(pins, 0x1c));
        let gives = |pin: u8| word(gives, 4 * usize::from(pin)) & 0xff;
        let mux = |pin: u8| word(mux, 4 * usize::from(pin));
        let function = |pin: u8| mux(pin) >> 12 & 7;
        let all = || (0..kind.pins).filter(|pin| kind.flash >> pin & 1 == 0);
        // By the matrix, or as the function that a pin has of its own.
        let giver = |signal: u32, own: Option<(u8, u32)>| {
            let given = all().find(|pin| function(*pin) == 1 && gives(*pin) == signal);
            given.or(own.filter(|(pin, needs)| function(*pin) == *needs).map(|(pin, _)| pin)).unwrap_or(NO)
        };
        let hearer = |signal: usize, own: Option<(u8, u32)>| {
            let set = word(hears, 4 * signal);
            let heard = (set & 1 << 6 != 0).then_some((set & 0x1f) as u8).filter(|pin| *pin < kind.pins);
            heard.or(own.filter(|(pin, needs)| function(*pin) == *needs).map(|(pin, _)| pin)).unwrap_or(NO)
        };
        for pin in all() {
            let bit = 1 << pin;
            new.up |= if mux(pin) & 1 << 8 != 0 { bit } else { 0 };
            new.down |= if mux(pin) & 1 << 7 != 0 { bit } else { 0 };
            new.open |= if word(pads, 4 * usize::from(pin)) & 4 != 0 { bit } else { 0 };
        }
        let port = |sends: u8, hears: u8, set: &[u8]| {
            let (divider, form, clock) = (word(set, 0), word(set, 0x0c), word(set, 0x64));
            let source = match clock >> 20 & 3 {
                1 => BUS,
                2 => 17_500_000,
                _ => CRYSTAL,
            };
            // In sixteenths.
            let by = (u64::from(divider & 0xfff) * 16 + u64::from(divider >> 20 & 0xf)) * (u64::from(clock >> 12 & 0xff) + 1);
            let parity = if form & 2 == 0 { 0 } else { 4 | (form as u8 & 1) << 3 };
            let stops = if form >> 4 & 3 > 1 { 16 } else { 0 };
            Port { sends, hears, baud: if by == 0 { 115_200 } else { source * 16 / by }, flags: parity | stops, bits: 5 + (form >> 2 & 3) as u8 }
        };
        new.uart = [
            port(giver(U0TXD, Some((21, 0))), hearer(U0RXD, Some((20, 0))), u0),
            port(giver(U1TXD, None), hearer(U1RXD, None), u1),
        ];
        let clock = word(i2c, 0x54);
        let source = if clock >> 20 & 1 == 0 { CRYSTAL } else { 17_500_000 } / (u64::from(clock & 0xff) + 1);
        let (low, high) = (word(i2c, 0) & 0x1ff, word(i2c, 0x38));
        let period = u64::from(low + 1 + (high & 0x1ff) + (high >> 9 & 0x7f));
        new.i2c = (giver(SDA, None), giver(SCL, None), if low == 0 { 100_000 } else { source / period });
        new.spi = [
            giver(SPI_MOSI, Some((7, 2))),
            hearer(SPI_MISO, Some((2, 2))),
            giver(SPI_CLOCK, Some((6, 2))),
            giver(SPI_SELECT, Some((10, 2))),
        ];
        let clock = word(spi, 4);
        new.spi_hertz = if clock >> 31 != 0 { BUS } else { BUS / (u64::from(clock >> 18 & 0xf) + 1) / (u64::from(clock >> 12 & 0x3f) + 1) };
        new.selects = word(spi, 0x18);
        new.rests_high = new.selects >> 29 & 1 != 0;
        new.second_edge = new.rests_high != (word(spi, 8) >> 9 & 1 != 0);
        new
    }
}

/// The emulator, as `remote.rs` speaks to it: an order comes in, and the answer
/// is there to be read.
struct Side {
    kind: &'static Kind,
    bus: BufReader<TcpStream>,
    gdb: BufReader<TcpStream>,
    _scratch: Scratch,
    answer: VecDeque<u8>,
    /// How far the board is, and how far the emulator may run: that is ahead of
    /// it, but for what a transfer took.
    now: Time,
    granted: Time,
    /// Its own time at the last stop, in nanoseconds, and the board's then.
    stopped: (u64, Time),
    /// What has happened up to there and the board does not know.
    events: VecDeque<(Time, Event)>,
    transfer: Option<Transfer>,
    setup: Setup,
    /// What was read for it, how often, and whether the rest has to be read.
    read: Vec<Vec<u8>>,
    steps: u64,
    stirred: bool,
    /// What was told of the wiring, and the levels at the pins.
    claimed: Option<[u8; 7]>,
    driven: Option<Bits>,
    levels: Bits,
    /// The select of SPI that the controller gives now, if it does.
    selected: bool,
    /// Whose voltage is asked for, when, and which is next.
    measures: Option<u8>,
    measured: Time,
    words: Vec<[u8; 8]>,
    trouble: String,
}

fn broken(why: impl Into<String>) -> std::io::Error {
    std::io::Error::other(why.into())
}

impl Side {
    fn send(&mut self, message: &[u8]) -> std::io::Result<()> {
        let mut frame = (message.len() as u32).to_le_bytes().to_vec();
        frame.extend(message);
        self.bus.get_mut().write_all(&frame)
    }

    /// A message from the emulator, without its topic.
    fn hear(&mut self) -> std::io::Result<Vec<u8>> {
        let mut length = [0; 4];
        self.bus.read_exact(&mut length)?;
        let length = u32::from_le_bytes(length) as usize;
        if !(2..1 << 24).contains(&length) {
            return Err(broken("it speaks otherwise than we know"));
        }
        let mut frame = vec![0; length];
        self.bus.read_exact(&mut frame)?;
        let topic = usize::from(u16::from_le_bytes([frame[0], frame[1]]));
        Ok(frame.split_off((2 + topic).min(length)))
    }

    fn order(&mut self, packet: &str) -> std::io::Result<()> {
        let sum = packet.bytes().fold(0u8, |sum, byte| sum.wrapping_add(byte));
        self.gdb.get_mut().write_all(format!("${packet}#{sum:02x}").as_bytes())
    }

    /// The next answer at the port for GDB.
    fn answered(&mut self) -> std::io::Result<String> {
        let mut byte = [0; 1];
        let mut text = Vec::new();
        while byte[0] != b'$' {
            self.gdb.read_exact(&mut byte)?;
        }
        loop {
            self.gdb.read_exact(&mut byte)?;
            if byte[0] == b'#' {
                break;
            }
            text.push(byte[0]);
        }
        self.gdb.read_exact(&mut [0; 2])?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    /// Says what we answer for: all pins, the first serial port, all addresses
    /// on I2C, and SPI by a pad of the flash, which `select` holds low. The
    /// select that the board has is a level on its nets like others.
    fn register(&mut self) -> std::io::Result<()> {
        let setup = &self.setup;
        let pins = (1u64 << self.kind.pins) - 1;
        let mut claims = [inner(1, &[number(1, pins), number(2, pins)].concat()), inner(23, &[]), inner(19, &[])].concat();
        for pin in self.kind.analog {
            claims.extend(inner(5, &number(1, (*pin).into())));
        }
        let is = |pins: &[u8]| pins.iter().all(|pin| *pin != NO);
        let [port, _] = setup.uart;
        if is(&[port.sends, port.hears]) && port.sends != port.hears {
            claims.extend(inner(4, &[number(1, port.sends.into()), number(2, port.hears.into())].concat()));
        }
        let (data, clock, _) = setup.i2c;
        if is(&[data, clock]) {
            for address in 0..128 {
                claims.extend(inner(2, &[number(1, address), number(2, clock.into()), number(3, data.into())].concat()));
            }
        }
        if is(&[setup.spi[2]]) {
            claims.extend(inner(3, &[number(1, self.kind.spare.into()), number(2, setup.spi[2].into())].concat()));
        }
        // All claims are the same field again.
        let mut all = Vec::new();
        let mut rest = &claims[..];
        while let Some((length, head)) = claim(rest) {
            all.extend(inner(3, &rest[..head + length]));
            rest = &rest[head + length..];
        }
        let message = inner(4, &[number(1, 1), inner(2, b"circuitwright"), all].concat());
        self.send(&message)?;
        loop {
            let heard = self.hear()?;
            let all = fields(&heard);
            if let Some(told) = in_field(&all, 5) {
                let told = fields(told);
                if of_field(&told, 5) == 0 {
                    let why = in_field(&told, 6).map(|why| String::from_utf8_lossy(why).into_owned());
                    return Err(broken(format!("it does not take the pins as they are: {}", why.unwrap_or_default())));
                }
                break;
            }
            self.take(&all);
        }
        // It tells once more that it stands still.
        while in_field(&fields(&self.hear()?), 41).is_none() {}
        Ok(())
    }

    /// Takes a message in which something has happened. Whether it stands still
    /// now: for a grant, or for the answer to a transfer.
    fn take(&mut self, all: &[(u32, Field)]) -> Option<bool> {
        let stamp = of_field(all, 1);
        let at = self.stopped.1 + stamp.saturating_sub(self.stopped.0) * NANO;
        if in_field(all, 41).is_some() {
            self.stopped = (stamp, self.granted);
            return Some(true);
        }
        if let Some(level) = in_field(all, 3) {
            let level = fields(level);
            self.events.push_back((at, Event::Level(of_field(&level, 1) as u8, of_field(&level, 2) != 0)));
        } else if let Some(said) = in_field(all, 10) {
            let said = fields(said);
            let bytes = in_field(&said, 2).unwrap_or_default().to_vec();
            self.events.push_back((at, Event::Said(0, bytes)));
        } else if in_field(all, 9).is_some() {
            // Its time begins again, with all pins let go.
            let at = self.events.back().map_or(self.stopped.1, |(at, _)| *at);
            self.stopped = (stamp, at);
            self.events.push_back((at, Event::Reset));
        } else if let Some(asked) = in_field(all, 7) {
            let asked = fields(asked);
            let transfer = self.transfer_of(&asked);
            let asks = transfer.asks;
            self.events.push_back((at, Event::Transfer(transfer)));
            return asks.then_some(false);
        }
        None
    }

    fn transfer_of(&self, asked: &[(u32, Field)]) -> Transfer {
        let mut new = Transfer { id: of_field(asked, 1), asks: true, ..Transfer::default() };
        if let Some(i2c) = in_field(asked, 2) {
            let i2c = fields(i2c);
            let (address, read) = ((of_field(&i2c, 2) as u8) << 1, of_field(&i2c, 4) as usize);
            let write = in_field(&i2c, 3).unwrap_or_default();
            let goes_on = of_field(&i2c, 5) != 0;
            new.wanted = read;
            if !goes_on && (read == 0 || !write.is_empty()) {
                new.parts.extend([(b'S', 0), (b'W', address)]);
                new.parts.extend(write.iter().map(|byte| (b'W', *byte)));
            }
            if read > 0 {
                if !goes_on {
                    new.parts.extend([(b'S', 0), (b'W', address | 1)]);
                }
                // The last byte is refused, for the device to let go, unless
                // that is where a driver cuts a long read.
                let cut = read >= 31;
                new.parts.extend((1..=read).map(|n| (b'R', u8::from(n < read || cut))));
                if cut {
                    return new;
                }
            }
            new.parts.push_back((b'P', 0));
        } else if let Some(spi) = in_field(asked, 3) {
            let spi = fields(spi);
            (new.is_spi, new.wanted) = (true, of_field(&spi, 4) as usize);
            new.asks = new.wanted > 0;
            for phase in [6, 7] {
                new.parts.extend(in_field(&spi, phase).and_then(|phase| in_field(&fields(phase), 3)).unwrap_or_default().iter().map(|byte| (b'X', *byte)));
            }
            new.parts.extend((0..of_field(&spi, 8) / 8).map(|_| (b'X', 0)));
            new.head = new.parts.len();
            let sent = in_field(&spi, 3).unwrap_or_default();
            new.parts.extend((0..sent.len().max(new.wanted)).map(|n| (b'X', sent.get(n).copied().unwrap_or(0))));
            new.selects = of_field(&spi, 12) != 0;
        }
        new
    }

    /// Hears what happens until the chip stands still.
    fn pass(&mut self) -> std::io::Result<bool> {
        loop {
            let heard = self.hear()?;
            if let Some(stands) = self.take(&fields(&heard)) {
                return Ok(stands);
            }
        }
    }

    /// Lets the chip run on, and looks how its pins are set up. That is as it
    /// was when it began, for it answers this before anything else.
    fn step(&mut self) -> std::io::Result<()> {
        let behind = self.now.saturating_sub(self.granted);
        let step = STEP.max(behind).next_multiple_of(LEAST);
        self.steps += 1;
        let all = self.stirred || self.steps.is_multiple_of(RARELY);
        let uses_spi = self.setup.spi[2] != NO;
        let looks = |n: usize| n < 2 || all || (n + 1 == LOOKS.len() && uses_spi);
        for (_, (at, length)) in LOOKS.iter().enumerate().filter(|(n, _)| looks(*n)) {
            self.order(&format!("m{at:x},{length:x}"))?;
        }
        self.granted += step;
        self.send(&inner(40, &number(1, step / NANO)))?;
        let stands = self.pass()?;
        let mut changed = false;
        self.stirred = false;
        for n in (0..LOOKS.len()).filter(|n| looks(*n)) {
            let text = self.answered()?;
            let byte = |at: usize| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
            let read: Vec<u8> = (0..text.len()).step_by(2).map_while(byte).collect();
            // The levels themselves come as events.
            let is_new = self.read[n] != read && (n > 0 || self.read[0].get(0x1c..) != read.get(0x1c..));
            self.stirred |= is_new && n < 2;
            changed |= is_new;
            self.read[n] = read;
        }
        if changed {
            self.setup = Setup::of(self.kind, &self.read);
        }
        if stands { self.follow() } else { Ok(()) }
    }

    /// Writes to a register. It takes a moment of its time to hear of it.
    fn put(&mut self, at: u32, value: u32) -> std::io::Result<()> {
        let bytes: String = value.to_le_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        self.order(&format!("M{at:x},4:{bytes}"))
    }

    /// Goes after the program when it has given a bus other pins.
    fn follow(&mut self) -> std::io::Result<()> {
        let setup = &self.setup;
        let now = [setup.uart[0].sends, setup.uart[0].hears, setup.i2c.0, setup.i2c.1, setup.spi[2], setup.spi[3], 0];
        if self.claimed != Some(now) {
            let clock = setup.spi[2];
            self.claimed = Some(now);
            self.register()?;
            if clock != NO {
                let spare = self.kind.spare;
                let mux = 0x6000_9004 + 4 * u32::from(spare);
                self.put(mux, 1 << 12)?;
                self.put(0x6000_4024, 1 << spare)?;
                // And both answers, in their turn.
                self.granted += LEAST;
                self.send(&inner(40, &number(1, LEAST / NANO)))?;
                self.pass()?;
                self.answered()?;
                self.answered()?;
            }
        }
        // Arduino leaves all selects of the controller on, of which a board has
        // one at a pin. The emulator takes that for no device.
        let on = self.setup.selects;
        if self.setup.spi[3] != NO && on & 0x3f == 0 {
            self.put(MISC, on | 0x3e)?;
            self.granted += LEAST;
            self.send(&inner(40, &number(1, LEAST / NANO)))?;
            self.pass()?;
            self.answered()?;
        }
        Ok(())
    }

    /// Gives the chip the levels at its pins.
    fn drive(&mut self, levels: Bits) -> std::io::Result<()> {
        // What it drives itself is no input, and a bus is told as bytes.
        let setup = &self.setup;
        let buses = [setup.i2c.0, setup.i2c.1].iter().filter(|pin| **pin != NO).fold(0, |all, pin| all | 1 << pin);
        let levels = (levels | setup.enabled & !setup.open | buses) & ((1 << self.kind.pins) - 1) & !self.kind.flash;
        let changed = self.driven.map_or(Bits::MAX, |before| before ^ levels);
        for pin in (0..self.kind.pins).filter(|pin| changed >> pin & 1 != 0 && self.kind.flash >> pin & 1 == 0) {
            let level = [number(1, pin.into()), number(2, (levels >> pin & 1) as u64)].concat();
            self.send(&[number(1, self.stopped.0), inner(6, &level)].concat())?;
        }
        self.driven = Some(levels);
        Ok(())
    }

    fn tell(&mut self, what: u8, unit: u8, value: u16, more: u32) {
        let (value, more) = (value.to_le_bytes(), more.to_le_bytes());
        self.words.push([what, unit, value[0], value[1], more[0], more[1], more[2], more[3]]);
    }

    /// Begins the next part of a transfer, or ends it.
    fn go_on(&mut self) -> std::io::Result<()> {
        let Some(transfer) = &mut self.transfer else { return Ok(()) };
        if let Some((what, value)) = transfer.parts.pop_front() {
            transfer.part = what;
            match what {
                b'X' => self.tell(b'X', 0, value.into(), 0),
                _ => self.tell(b'T', 0, value.into(), what.into()),
            }
            return Ok(());
        }
        let Some(done) = self.transfer.take() else { return Ok(()) };
        self.selected = done.is_spi && done.selects;
        if done.asks {
            let read = if done.is_spi { done.read.get(done.head..).unwrap_or_default() } else { &done.read[..] };
            let op = if done.is_spi { 2 } else { 1 };
            let reply = [number(1, done.id), number(2, (!done.refused).into()), inner(3, read), number(4, op)].concat();
            self.send(&inner(8, &reply))?;
            // It goes on with what it was granted before.
            if self.pass()? {
                self.follow()?;
            }
        }
        Ok(())
    }

    /// What the wires have answered to a part of a transfer.
    fn answer_part(&mut self, what: u8, value: u16, more: u32) {
        let Some(transfer) = &mut self.transfer else { return };
        match (what, value) {
            (b'x', _) => transfer.read.push(value as u8),
            (b't', 0) if transfer.part == b'R' => transfer.read.push(more as u8),
            (b't', 0) => {}
            _ => {
                transfer.refused = true;
                transfer.read.clear();
                transfer.parts.clear();
                // One that has lost the wires lets go of them.
                transfer.parts.push_back((if value == 1 { b'P' } else { b'O' }, 0));
            }
        }
    }

    fn run(&mut self, until: Time, answers: &[[u8; 8]]) -> std::io::Result<()> {
        let mut has_news = false;
        for news in answers {
            let (value, more) = (u16::from_le_bytes([news[2], news[3]]), word(news, 4));
            match news[0] {
                b'u' => {
                    let bytes = inner(11, &inner(1, &[value as u8]));
                    self.send(&bytes)?;
                }
                b'a' if news[1] == 0 => {
                    let pin = self.measures.unwrap_or(0);
                    let volts = [number(1, pin.into()), number(2, ((more as i32).max(0) as u64 + 500) / 1000)].concat();
                    self.send(&[number(1, self.stopped.0), inner(13, &volts)].concat())?;
                }
                b't' | b'x' => {
                    self.answer_part(news[0], value, more);
                    has_news = true;
                }
                _ => {}
            }
        }
        if self.transfer.is_some() {
            if !has_news {
                self.now = self.now.max(until);
                return Ok(());
            }
            self.go_on()?;
            return Ok(());
        }
        loop {
            if let Some((at, _)) = self.events.front() {
                if *at > until.max(self.now) {
                    self.now = until;
                    return Ok(());
                }
                let Some((at, event)) = self.events.pop_front() else { return Ok(()) };
                self.now = self.now.max(at);
                match event {
                    Event::Level(pin, high) => {
                        let bit = 1 << (pin & 127);
                        self.levels = if high { self.levels | bit } else { self.levels & !bit };
                    }
                    Event::Said(port, bytes) => bytes.iter().for_each(|byte| self.tell(b'U', port, (*byte).into(), 0)),
                    Event::Reset => {
                        (self.levels, self.selected) = (Bits::MAX, false);
                        self.claimed = None;
                        self.tell(b'Z', 0, 0, 0);
                    }
                    Event::Transfer(transfer) => {
                        let selects = transfer.is_spi && self.setup.spi[3] != NO && !self.selected;
                        self.transfer = Some(transfer);
                        // A select of its own first, for the device to see.
                        if selects {
                            self.selected = true;
                            self.now += 500_000;
                        }
                        self.go_on()?;
                    }
                }
                return Ok(());
            }
            if self.granted >= until {
                self.now = self.now.max(until);
                return Ok(());
            }
            // The voltages are there before the program looks, one pin after the
            // other.
            if self.now >= self.measured {
                self.measured = self.now + 4 * STEP;
                if let Some(pin) = self.next_measured() {
                    self.measures = Some(pin);
                    self.tell(b'A', 0, pin.into(), 0);
                    return Ok(());
                }
            }
            let before = self.setup.clone();
            self.step()?;
            if self.setup != before {
                return Ok(());
            }
        }
    }

    /// The next of the pins with a converter that may be an analog input.
    fn next_measured(&self) -> Option<u8> {
        let setup = &self.setup;
        let (pins, [port, _]) = (self.kind.analog, setup.uart);
        let on_bus = [port.sends, port.hears, setup.i2c.0, setup.i2c.1, setup.spi[0], setup.spi[1], setup.spi[2], setup.spi[3]];
        let may = |pin: &u8| (setup.enabled | setup.up | setup.down) >> pin & 1 == 0 && !on_bus.contains(pin);
        let last = self.measures.and_then(|last| pins.iter().position(|pin| *pin == last)).map_or(0, |last| last + 1);
        pins.iter().cycle().skip(last).take(pins.len()).copied().find(may)
    }

    /// The pins as the program has them, without its buses.
    fn pins(&self) -> [Bits; 4] {
        let setup = &self.setup;
        // What is let go is told as high: a low one is driven for sure.
        let mine = ((1 << self.kind.pins) - 1) & !self.kind.flash;
        let mut driven = (setup.enabled & !setup.open | !self.levels) & mine;
        let mut high = self.levels & driven;
        let select = if setup.spi[3] == NO { 0 } else { 1 << setup.spi[3] };
        for pin in [setup.spi[0], setup.spi[2]].into_iter().filter(|pin| *pin != NO) {
            driven |= 1 << pin;
        }
        driven |= select;
        high = if self.selected { high & !select } else { high | select };
        [driven, high & driven, setup.up & !driven, setup.down & !driven]
    }

    fn told(&mut self) {
        let mut answer = self.now.to_le_bytes().to_vec();
        for pins in self.pins() {
            answer.extend(pins.to_le_bytes());
        }
        let bit = |hertz: u64| (crate::engine::SECOND / hertz.max(1)) as u32;
        let mut bus = |bit: u32, flags: u8, bits: u8, pins: [u8; 3]| {
            answer.extend(bit.to_le_bytes());
            answer.extend([flags, bits, pins[0], pins[1], pins[2], 0, 0, 0]);
        };
        let setup = &self.setup;
        for n in 0..UARTS {
            // Only the first is claimed.
            match setup.uart.get(n).filter(|_| n == 0) {
                Some(port) if port.sends != NO || port.hears != NO => {
                    let flags = port.flags | u8::from(port.sends != NO) | u8::from(port.hears != NO) << 1;
                    bus(bit(port.baud), flags, port.bits, [port.sends, port.hears, NO]);
                }
                _ => bus(0, 0, 0, [NO; 3]),
            }
        }
        for n in 0..PARTS {
            let [out, back, clock, _] = setup.spi;
            if n == 0 && clock != NO {
                bus(bit(setup.spi_hertz), u8::from(setup.rests_high) << 1 | u8::from(setup.second_edge) << 2, 8, [out, back, clock]);
            } else {
                bus(0, 0, 0, [NO; 3]);
            }
        }
        for n in 0..PARTS {
            let (data, clock, hertz) = setup.i2c;
            if n == 0 && data != NO && clock != NO { bus(bit(hertz), 0, 0, [data, clock, NO]) } else { bus(0, 0, 0, [NO; 3]) }
        }
        answer.extend([0; 4]);
        let trouble = self.trouble.as_bytes();
        let count = self.words.len().min(255);
        answer.extend([1, count as u8, trouble.len().min(255) as u8]);
        answer.extend(self.words.drain(..count).flatten());
        answer.extend(&trouble[..trouble.len().min(255)]);
        self.answer = answer.into();
    }

    /// Does one order of `remote.rs`.
    fn obey(&mut self, order: &[u8]) -> std::io::Result<()> {
        let number = |at: usize| order.get(at..at + 8).and_then(|bytes| bytes.try_into().ok()).map_or(0, u64::from_le_bytes);
        let (what, until) = (order.first().copied().unwrap_or(0), number(1));
        let levels = Bits::from(number(9)) | Bits::from(number(17)) << 64;
        let news = order.get(26..).unwrap_or_default();
        match what {
            b'r' => {
                self.drive(levels)?;
                self.run(until, news.as_chunks::<8>().0)?;
            }
            // Held in its reset it does nothing, and its time goes on with us.
            b's' => {
                if until > self.now {
                    (self.now, self.granted) = (until, until);
                    self.stopped.1 = until;
                }
            }
            b'z' => self.reset()?,
            // Nobody looks into it yet.
            _ => {
                self.answer = 0u32.to_le_bytes().into();
                return Ok(());
            }
        }
        self.told();
        Ok(())
    }

    fn reset(&mut self) -> std::io::Result<()> {
        if let Some(transfer) = self.transfer.take().filter(|transfer| transfer.asks) {
            let reply = [number(1, transfer.id), number(4, if transfer.is_spi { 2 } else { 1 })].concat();
            self.send(&inner(8, &reply))?;
            self.pass()?;
        }
        for level in [0, 1] {
            self.send(&[number(1, self.stopped.0), inner(34, &number(1, level))].concat())?;
            self.granted += LEAST;
            self.send(&inner(40, &number(1, LEAST / NANO)))?;
            while !self.pass()? {
                self.events.clear();
            }
        }
        self.events.clear();
        self.words.clear();
        (self.levels, self.selected, self.claimed) = (Bits::MAX, false, None);
        // The time that this took is none of the board's.
        (self.granted, self.stopped.1) = (self.now, self.now);
        (self.setup, self.stirred) = (Setup::of(self.kind, &[]), true);
        Ok(())
    }
}

/// How long the first claim among these bytes is, and its head.
fn claim(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut at = 0;
    let mut read = || {
        let mut value = 0usize;
        for shift in (0..35).step_by(7) {
            let byte = *bytes.get(at)?;
            at += 1;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
        }
        None
    };
    read()?;
    let length = read()?;
    Some((length, at))
}

/// Both ends of a `Side`, for a `Link` has one to write to and one to read from.
#[derive(Clone)]
struct End(std::rc::Rc<std::cell::RefCell<Side>>);

impl Write for End {
    fn write(&mut self, order: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().obey(order)?;
        Ok(order.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Read for End {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().answer.read(to)
    }
}

#[cfg(target_os = "linux")]
fn ends_with_us(command: &mut std::process::Command) {
    use std::os::unix::process::CommandExt;
    unsafe extern "C" {
        fn prctl(option: std::ffi::c_int, ...) -> std::ffi::c_int;
    }
    const PARENT_ENDS: std::ffi::c_int = 1;
    const KILL: std::ffi::c_ulong = 9;
    // Alone it would run on for ever: nobody holds its clock then.
    unsafe {
        command.pre_exec(|| {
            prctl(PARENT_ENDS, KILL);
            Ok(())
        });
    }
}

#[cfg(not(target_os = "linux"))]
fn ends_with_us(_: &mut std::process::Command) {}

fn free_port() -> std::io::Result<u16> {
    Ok(TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?.local_addr()?.port())
}

/// Starts a chip.
pub(crate) fn run(board: &Board) -> Result<Remote, String> {
    let io = |error: std::io::Error| format!("esp-emu did not start: {error}");
    std::fs::create_dir_all(&board.cache).map_err(io)?;
    let scratch = Scratch::new(&board.cache)?;
    let image = scratch.0.join("flash.bin");
    std::fs::write(&image, &board.flash).map_err(io)?;
    let (bus, gdb) = (free_port().map_err(io)?, free_port().map_err(io)?);
    let mut command = tools::command(tools::ESP_EMU);
    command.args(["--chip", board.chip.kind.called, "--firmware"]).arg(&image);
    command.args(["--cosim-tcp", &format!("127.0.0.1:{bus}"), "--gdb", &gdb.to_string(), "--gdb-halt", "--console", "usb-jtag"]);
    // The program must not reach the user's network, nor a server for names.
    command.args(["--net", "user,restrict=yes,dns=192.0.2.1,net=10.0.2.0/24"]);
    command.env("ESP_EMU_DISABLE_AUTOUPDATES", "1").env("NO_COLOR", "1");
    command.current_dir(&scratch.0).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    ends_with_us(&mut command);
    let process = command.spawn().map_err(|error| format!("esp-emu cannot run: {error}"))?;
    let mut process = Process(process);
    let end = Instant::now() + PATIENCE;
    let mut call = |port: u16| loop {
        match TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
            Ok(stream) => return stream.set_nodelay(true).and_then(|()| stream.set_read_timeout(Some(PATIENCE))).map(|()| BufReader::new(stream)).map_err(io),
            Err(_) => {
                if let Some(status) = process.0.try_wait().map_err(io)? {
                    return Err(format!("esp-emu did not start: it ended with {status}; see Settings, Tools"));
                }
                if Instant::now() > end {
                    return Err("esp-emu did not start: it takes too long".to_string());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    };
    // First to its port for GDB, which takes one caller.
    let (gdb, bus) = (call(gdb)?, call(bus)?);
    let kind = board.chip.kind;
    let mut side = Side {
        kind,
        bus,
        gdb,
        _scratch: scratch,
        answer: VecDeque::new(),
        now: 0,
        granted: 0,
        stopped: (0, 0),
        events: VecDeque::new(),
        transfer: None,
        setup: Setup::of(kind, &[]),
        read: vec![Vec::new(); LOOKS.len()],
        steps: 0,
        stirred: true,
        claimed: None,
        driven: None,
        levels: Bits::MAX,
        selected: false,
        measures: None,
        measured: 0,
        words: Vec::new(),
        trouble: String::new(),
    };
    let mut begin = || {
        side.order("?")?;
        side.answered()?;
        side.gdb.get_mut().write_all(b"+")?;
        side.order("QStartNoAckMode")?;
        side.answered()?;
        side.gdb.get_mut().write_all(b"+")?;
        side.register_first()
    };
    begin().map_err(io)?;
    let end = End(std::rc::Rc::new(std::cell::RefCell::new(side)));
    let link = Link {
        name: "esp-emu",
        _process: process,
        orders: Box::new(end.clone()),
        answers: Box::new(end),
        fixed: None,
        analog: Vec::new(),
        arch: crate::debug::Arch::RiscV,
    };
    Remote::new(link).map_err(io)
}

impl Side {
    /// The first claims, before the chip runs. It tells that it stands still
    /// only once it has been let go.
    fn register_first(&mut self) -> std::io::Result<()> {
        self.order("c")?;
        self.register()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_known_by_its_names() {
        for name in ["RF_Module:ESP32-C3-WROOM-02", "esp32c3", "MCU_Espressif:ESP32-C3", "ESP32-C3-MINI-1-N4"] {
            assert_eq!(Chip::of(name).map(|chip| chip.name()), Some("ESP32-C3"), "{name}");
        }
        for name in ["ESP32-S3", "ESP32-WROOM-32", "ESP8266", "STM32F103C8T6"] {
            assert_eq!(Chip::of(name), None, "{name}");
        }
        let chip = Chip::of("ESP32-C3").unwrap();
        let pin = |name: &str| chip.pin(name).map(|pin| pin.0);
        assert_eq!([pin("IO4"), pin("GPIO20/U0RXD"), pin("TXD"), pin("GPIO0/ADC1_CH0/XTAL_32K_P")], [Some(4), Some(20), Some(21), Some(0)]);
        assert_eq!([pin("GPIO12"), pin("IO22"), pin("3V3"), pin("EN")], [None; 4]);
    }

    #[test]
    fn a_message_reads_as_it_was_written() {
        let message = [number(1, 300), inner(7, &[number(2, 0), inner(3, b"ab")].concat())].concat();
        let all = fields(&message);
        assert_eq!(of_field(&all, 1), 300);
        let asked = fields(in_field(&all, 7).unwrap());
        assert_eq!((of_field(&asked, 2), in_field(&asked, 3)), (0, Some(&b"ab"[..])));
        assert!(fields(&message[..4]).len() == 1, "what is cut off ends it");
        assert_eq!(claim(&inner(23, &[0; 200])), Some((200, 4)));
    }
}
