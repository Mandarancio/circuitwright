//! Espressif's chips, by their own emulator, esp-emu. It runs as a program of
//! its own and lets us hold its clock. What it has to say comes over two sockets
//! of this computer: its bus for devices, with the time of each edge, and its
//! port for GDB, where we read how the program has set up its pins. `Side` makes
//! of both what `remote.rs` asks the other harnesses for.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cw_core::tools;

use crate::design::Scratch;
use crate::usb::Echo;
use crate::engine::{Bits, Time};
use crate::image::Image;
use crate::remote::{HIT, Link, PARTS, Process, RUNS, Remote, UARTS};

/// How far it runs at a time. It hears of its inputs so much later at most.
const STEP: Time = 10_000_000;
/// The least that it runs at all.
const LEAST: Time = 1_000_000;
/// The number of the USB port, after those of the serial ports.
pub(crate) const USB: u8 = 2;
/// So much later a serial port may say what came over USB: 5 ms.
const USB_ALONE: Time = 5_000_000_000;
/// How far it runs at a time while its program sets up pins, and for how long
/// after: it may use them at once.
const SHORT: Time = 2_000_000;
const BRISK: u32 = 25;
/// How long a bus is held for the chip to read on.
const HELD: Time = 50_000_000;
/// After as many steps all registers are read.
const RARELY: u64 = 10;
const NANO: Time = 1000;
const PATIENCE: Duration = Duration::from_secs(20);
/// So long an answer may take before we go on without it. The emulator itself
/// gives up after 5 s.
const MOMENT: Duration = Duration::from_millis(50);
/// By then one that is awake has done a single step.
const STEPPED: Duration = Duration::from_millis(50);
/// The clock of most of its parts.
const BUS: u64 = 80_000_000;
/// No pin.
const NO: u8 = u8::MAX;

/// One of the serial ports: its registers, its numbers in the matrix of the pins,
/// the pins that are its own without that, and where its clock is set when that
/// is not among them.
#[derive(Debug, PartialEq)]
struct Uart {
    at: u32,
    sends: u32,
    hears: usize,
    own: Option<(u8, u8)>,
}

#[derive(Debug, PartialEq)]
struct I2c {
    at: u32,
    clock: u32,
    data: u32,
}

/// A controller of SPI: what the emulator calls it, its registers, and its
/// numbers in the matrix and its own pins, each MOSI, MISO, SCK and the select.
#[derive(Debug, PartialEq)]
struct Spi {
    bus: u64,
    at: u32,
    signals: [u32; 4],
    /// Those of its second and third select.
    more: [u32; 2],
    own: [u8; 4],
    function: u32,
}

/// Where a controller of SPI that is the device has the bytes it will send: in
/// the memory, by a list whose address is in a register.
#[derive(Debug, PartialEq)]
struct Lists {
    /// The register of the first channel, how far the next one is, and the part
    /// of the memory that the address leaves out. Without channels it is one of
    /// the controller's own.
    at: u32,
    next: u32,
    memory: u32,
    /// How many channels there are, where the first says whose it is, and the
    /// number of the first controller there.
    channels: u32,
    whose: u32,
    first: u32,
}

/// How the clocks of its parts are set.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Clocks {
    /// 80 MHz, or 1 MHz that stays the same.
    Old,
    /// In the registers of each part.
    Own,
    /// In those of the PCR: the sources of the serial ports, where that of SPI
    /// is, and its sources.
    Pcr { uart: [u64; 4], spi_at: usize, spi: [u64; 4] },
}

/// Chips with the same things at the same places, by the headers of ESP-IDF.
#[derive(Debug, PartialEq)]
struct Kind {
    /// As one writes it.
    name: &'static str,
    /// What the emulator calls it, and the number that its programs have.
    called: &'static str,
    id: u16,
    pins: u8,
    /// The pads that go to its flash, and those of them which select for us
    /// before the others do: see `follow`.
    flash: Bits,
    /// The numbers that no pad has, which are in `flash` too.
    missing: Bits,
    spares: [u8; 2],
    /// Those with a converter that works beside the radio.
    analog: &'static [u8],
    /// Pins that symbols call by something else than their number.
    names: &'static [(&'static str, u8)],
    crystal: u64,
    clocks: Clocks,
    /// Where it says whether its bus has the 80 MHz yet, and by which bits; until
    /// then it goes by the crystal.
    bus: (u32, u32),
    /// The registers of its pins, and from there: the directions, the open
    /// drains, what each part hears and what each pin gives.
    gpio: u32,
    enable: u32,
    pads: u32,
    hears: u32,
    gives: u32,
    /// Of what a part hears the bit that it is from a pin, and of what a pin
    /// gives the number of the signal.
    matrix: u32,
    signals: u32,
    /// The functions and pulls of the pins: of the first one, or in an order of
    /// its own, and the function by which a pin is on the matrix.
    mux: u32,
    order: &'static [u8],
    plain: u32,
    uarts: [Uart; 2],
    i2c: &'static [I2c],
    spi: &'static [Spi],
    /// Of SPI the clock, the edges with their bit, and the selects, with those
    /// that it has beside the first.
    spi_at: [u32; 3],
    edge: u32,
    others: u32,
    /// From which bit on, beside the selects, it says which of them are high.
    high: u32,
    /// The register and the bit that make it the device, where its buffer is,
    /// and its lists.
    serves: (u32, u32),
    buffer: u32,
    lists: Lists,
}

const fn own(at: u32, sends: u32, pins: Option<(u8, u8)>) -> Uart {
    Uart { at, sends, hears: sends as usize, own: pins }
}

/// What most of them have in common: the C3.
const C3: Kind = Kind {
    name: "ESP32-C3",
    called: "esp32c3",
    id: 5,
    pins: 22,
    flash: 0x3_f800,
    missing: 0,
    spares: [11, NO],
    analog: &[0, 1, 2, 3, 4, 5],
    names: &[],
    crystal: 40_000_000,
    clocks: Clocks::Own,
    bus: (0x600c_0058, 10),
    gpio: 0x6000_4000,
    enable: 0x20,
    pads: 0x74,
    hears: 0x154,
    gives: 0x554,
    matrix: 1 << 6,
    signals: 0xff,
    mux: 0x6000_9004,
    order: &[],
    plain: 1,
    uarts: [own(0x6000_0000, 6, Some((21, 20))), own(0x6001_0000, 9, None)],
    i2c: &[I2c { at: 0x6001_3000, clock: 53, data: 54 }],
    spi: &[Spi { bus: 2, at: 0x6002_4000, signals: [65, 64, 63, 68], more: [69, 70], own: [7, 2, 6, 10], function: 2 }],
    spi_at: [0x0c, 0x10, 0x20],
    edge: 1 << 9,
    others: 0x3e,
    high: 7,
    serves: (0xe0, 26),
    buffer: 0x98,
    lists: Lists { at: 0x6003_f0e0, next: 0xc0, memory: 0x3fc0_0000, channels: 3, whose: 0x6003_f100, first: 0 },
};

const C6: Kind = Kind {
    name: "ESP32-C6",
    called: "esp32c6",
    id: 13,
    pins: 31,
    flash: 0x7f00_0000,
    spares: [27, NO],
    analog: &[0, 1, 2, 3, 4, 5, 6],
    clocks: Clocks::Pcr { uart: [0, 80_000_000, 17_500_000, 40_000_000], spi_at: 0xc4, spi: [40_000_000, 80_000_000, 17_500_000, 0] },
    gpio: 0x6009_1000,
    matrix: 1 << 7,
    mux: 0x6009_0004,
    uarts: [own(0x6000_0000, 6, Some((16, 17))), own(0x6000_1000, 9, None)],
    i2c: &[I2c { at: 0x6000_4000, clock: 45, data: 46 }],
    spi: &[Spi { bus: 2, at: 0x6008_1000, signals: [65, 64, 63, 68], more: [101, 102], own: [7, 2, 6, 16], function: 2 }],
    lists: Lists { at: 0x6008_00e0, next: 0xc0, memory: 0x4080_0000, channels: 3, whose: 0x6008_0100, first: 0 },
    ..C3
};

/// The pins of the S2 and the S3 with names of their own.
const JTAG: &[(&str, u8)] = &[
    ("XTAL_32K_P", 15), ("XTAL_32K_N", 16), ("DAC_1", 17), ("DAC_2", 18), ("USB_D-", 19), ("USB_D+", 20),
    ("MTCK", 39), ("MTDO", 40), ("MTD0", 40), ("MTDI", 41), ("MDTI", 41), ("MTMS", 42), ("SPICLK_P", 47), ("SPICLK_N", 48),
];

const S3: Kind = Kind {
    name: "ESP32-S3",
    called: "esp32s3",
    id: 9,
    pins: 49,
    flash: 0x1_fc00_0000 | 0x3c0_0000,
    missing: 0x3c0_0000,
    spares: [26, 27],
    analog: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
    names: JTAG,
    bus: (0x600c_0060, 10),
    matrix: 1 << 7,
    signals: 0x1ff,
    uarts: [own(0x6000_0000, 12, Some((43, 44))), own(0x6001_0000, 15, Some((17, 18)))],
    i2c: &[I2c { at: 0x6001_3000, clock: 89, data: 90 }, I2c { at: 0x6002_7000, clock: 91, data: 92 }],
    spi: &[
        Spi { bus: 2, at: 0x6002_4000, signals: [103, 102, 101, 110], more: [111, 112], own: [11, 13, 12, 10], function: 4 },
        Spi { bus: 3, at: 0x6002_5000, signals: [68, 67, 66, 71], more: [72, 127], own: [NO; 4], function: 0 },
    ],
    lists: Lists { at: 0x6003_f080, next: 0xc0, memory: 0x3fc0_0000, channels: 5, whose: 0x6003_f0a8, first: 0 },
    ..C3
};

/// Only those that pass the program of `tests/esp.rs`.
const KINDS: [Kind; 7] = [
    C3,
    C6,
    S3,
    Kind {
        name: "ESP32",
        called: "esp32",
        id: 0,
        pins: 40,
        flash: 0xfc0 | 0xf100_0000,
        missing: 0xf100_0000,
        spares: [9, 10],
        analog: &[36, 37, 38, 39, 32, 33, 34, 35],
        names: &[("SENSOR_VP", 36), ("SENSOR_CAPP", 37), ("SENSOR_CAPN", 38), ("SENSOR_VN", 39), ("VP", 36), ("VN", 39)],
        clocks: Clocks::Old,
        bus: (0x3ff4_8070, 27),
        gpio: 0x3ff4_4000,
        pads: 0x88,
        hears: 0x130,
        gives: 0x530,
        mux: 0x3ff4_9000,
        order: &[
            0x44, 0x88, 0x40, 0x84, 0x48, 0x6c, 0x60, 0x64, 0x68, 0x54, 0x58, 0x5c, 0x34, 0x38, 0x30, 0x3c, 0x4c, 0x50, 0x70, 0x74, 0x78, 0x7c, 0x80,
            0x8c, 0x90, 0x24, 0x28, 0x2c, 0, 0, 0, 0, 0x1c, 0x20, 0x14, 0x18, 0x04, 0x08, 0x0c, 0x10,
        ],
        plain: 2,
        uarts: [own(0x3ff4_0000, 14, Some((1, 3))), own(0x3ff5_0000, 17, None)],
        i2c: &[I2c { at: 0x3ff5_3000, clock: 29, data: 30 }, I2c { at: 0x3ff6_7000, clock: 95, data: 96 }],
        spi: &[
            Spi { bus: 2, at: 0x3ff6_4000, signals: [10, 9, 8, 11], more: [61, 62], own: [13, 12, 14, 15], function: 1 },
            Spi { bus: 3, at: 0x3ff6_5000, signals: [65, 64, 63, 68], more: [69, 70], own: [23, 19, 18, 5], function: 1 },
        ],
        spi_at: [0x18, 0x1c, 0x34],
        edge: 1 << 7,
        others: 6,
        high: 6,
        serves: (0x38, 30),
        buffer: 0x80,
        lists: Lists { at: 0x104, next: 0, memory: 0x3ff0_0000, channels: 0, whose: 0, first: 0 },
        ..S3
    },
    Kind {
        name: "ESP32-S2",
        called: "esp32s2",
        id: 2,
        pins: 47,
        clocks: Clocks::Old,
        bus: (0x3f4c_008c, 10),
        gpio: 0x3f40_4000,
        mux: 0x3f40_9004,
        uarts: [own(0x3f40_0000, 14, Some((43, 44))), own(0x3f41_0000, 17, Some((17, 18)))],
        i2c: &[I2c { at: 0x3f41_3000, clock: 29, data: 30 }, I2c { at: 0x3f42_7000, clock: 95, data: 96 }],
        spi: &[
            Spi { bus: 2, at: 0x3f42_4000, signals: [110, 109, 108, 117], more: [118, 119], own: [11, 13, 12, 10], function: 4 },
            Spi { bus: 3, at: 0x3f42_5000, signals: [74, 73, 72, 76], more: [77, 78], own: [NO; 4], function: 0 },
        ],
        spi_at: [0x14, 0x18, 0x2c],
        serves: (0x30, 30),
        lists: Lists { at: 0x50, next: 0, memory: 0x3ff0_0000, channels: 0, whose: 0, first: 0 },
        ..S3
    },
    Kind {
        name: "ESP32-H2",
        called: "esp32h2",
        id: 16,
        pins: 28,
        flash: 0x3f_80c0,
        spares: [19, NO],
        analog: &[1, 2, 3, 4, 5],
        crystal: 32_000_000,
        clocks: Clocks::Pcr { uart: [0, 48_000_000, 8_000_000, 32_000_000], spi_at: 0xc0, spi: [32_000_000, 48_000_000, 8_000_000, 0] },
        uarts: [own(0x6000_0000, 6, Some((24, 23))), own(0x6000_1000, 9, None)],
        spi: &[Spi { bus: 2, at: 0x6008_1000, signals: [65, 64, 63, 68], more: [101, 102], own: [5, 0, 4, 1], function: 2 }],
        ..C6
    },
    Kind {
        name: "ESP32-C5",
        called: "esp32c5",
        id: 23,
        pins: 29,
        flash: 0x7f_0000,
        spares: [19, NO],
        analog: &[1, 2, 3, 4, 5, 6],
        crystal: 48_000_000,
        clocks: Clocks::Pcr {
            uart: [48_000_000, 17_500_000, 80_000_000, 0],
            spi_at: 0xc8,
            spi: [48_000_000, 160_000_000, 17_500_000, 120_000_000],
        },
        enable: 0x34,
        pads: 0xd4,
        hears: 0x2d4,
        gives: 0xad4,
        matrix: 1 << 8,
        signals: 0x1ff,
        mux: 0x6009_0000,
        uarts: [own(0x6000_0000, 6, Some((11, 12))), own(0x6000_1000, 9, None)],
        i2c: &[I2c { at: 0x6000_4000, clock: 46, data: 47 }],
        spi: &[Spi { bus: 2, at: 0x6008_1000, signals: [58, 57, 56, 61], more: [101, 102], own: [7, 2, 6, 10], function: 2 }],
        lists: Lists { at: 0x6008_03b8, next: 4, memory: 0, channels: 3, whose: 0x6008_0100, first: 1 },
        ..C6
    },
];
/// Where the PCR is, and in it the clocks of the serial ports and of I2C.
const PCR: u32 = 0x6009_6000;
const PCR_UARTS: [usize; 2] = [0x04, 0x10];
const PCR_I2C: usize = 0x24;
/// Where the original ESP32 has the pulls of some of its pins, for its part that
/// stays awake: the pin, the register, and the bits for up and down.
const PULLS: (u32, usize) = (0x3ff4_8484, 0x30);
const PULLED: [(u8, usize, u32, u32); 12] = [
    (25, 0x00, 27, 28), (26, 0x04, 27, 28), (33, 0x08, 27, 28), (32, 0x08, 22, 23),
    (4, 0x10, 27, 28), (0, 0x14, 27, 28), (2, 0x18, 27, 28), (15, 0x1c, 27, 28),
    (13, 0x20, 27, 28), (12, 0x24, 27, 28), (14, 0x28, 27, 28), (27, 0x2c, 27, 28),
];

impl Kind {
    fn mux(&self, pin: u8) -> u32 {
        self.mux + self.order.get(usize::from(pin)).map_or(4 * u32::from(pin), |at| u32::from(*at))
    }

    /// The registers that tell how the pins are set up: where, and how many bytes.
    /// The first two are read at each step, the others when those have changed
    /// and now and then, and those of SPI, which come last, also while it is in
    /// use.
    fn looks(&self) -> Vec<(u32, usize)> {
        let pins = usize::from(self.pins);
        let wide = if self.pins > 32 { 0x0c } else { 0 };
        let heard = self.uarts.iter().map(|uart| uart.hears).chain(self.spi.iter().flat_map(|spi| spi.signals).map(|signal| signal as usize)).max().unwrap_or(0);
        let mut looks = vec![
            (self.gpio + 4, self.enable as usize + wide), // the levels and directions
            (self.gpio + self.gives, 4 * pins),
            (self.gpio + self.hears, 4 * (heard + 1)),
            (self.gpio + self.pads, 4 * pins),
            (self.mux, if self.order.is_empty() { 4 * pins } else { 0x94 }),
            // Further clocks or pulls, for those that have them.
            match self.clocks {
                Clocks::Pcr { .. } => (PCR, 0xcc),
                _ if self.id == 0 => PULLS,
                _ => (self.gpio + 4, 4),
            },
            (if matches!(self.clocks, Clocks::Pcr { .. }) { self.gpio + 4 } else { self.bus.0 }, 4),
        ];
        looks.extend(self.uarts.iter().map(|uart| (uart.at + 0x14, if self.clocks == Clocks::Own { 0x68 } else { 0x10 })));
        looks.extend(self.i2c.iter().map(|i2c| (i2c.at, 0x58)));
        looks.extend(self.spi.iter().map(|spi| (spi.at + 8, self.set_of_spi())));
        looks
    }

    /// How many bytes those of SPI are, from its eighth on.
    fn set_of_spi(&self) -> usize {
        let last = self.spi_at[2].max(self.serves.0).max(if self.lists.channels == 0 { self.lists.at } else { 0 });
        last as usize - 4
    }

    /// The pads of the flash that stand for something else: the first ones for
    /// selects, and from the end for what a serial port lacks.
    fn pool(&self) -> Vec<u8> {
        let rest = (0..self.pins).filter(|pin| (self.flash & !self.missing) >> pin & 1 == 1 && !self.spares.contains(pin));
        self.spares.into_iter().filter(|pin| *pin != NO).chain(rest).collect()
    }
}

/// A chip of Espressif's that we know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chip {
    kind: &'static Kind,
}

/// The registers as the GDB of the ESP32 and that of the S2 have them: how many,
/// and of each run of them its first, where that is in what the emulator tells,
/// and its length. The emulator has those of the S3, whatever the chip.
type Registers = (usize, &'static [(usize, usize, usize)]);
#[rustfmt::skip]
const OF_ESP32: Registers = (157, &[(0, 0, 83), (87, 84, 18), (105, 152, 52)]);
#[rustfmt::skip]
const OF_S2: Registers = (155, &[(0, 0, 65), (65, 68, 7), (72, 83, 1), (73, 152, 2), (75, 156, 80)]);

/// The registers in the order of the chip's GDB, in hex as the emulator tells
/// them. What it does not tell is nought.
fn in_order((count, runs): Registers, told: &str) -> String {
    let mut all = "0".repeat(8 * count);
    for &(first, from, length) in runs {
        if let Some(run) = told.get(8 * from..8 * (from + length)) {
            all.replace_range(8 * first..8 * (first + length), run);
        }
    }
    all
}

/// And back: these registers of the chip's GDB put among what was told.
fn back((_, runs): Registers, told: &str, number: usize, new: &str) -> String {
    let mut all = told.to_string();
    for n in 0..new.len() / 8 {
        let place = runs.iter().find(|(first, _, length)| (*first..first + length).contains(&(number + n)));
        let place = place.map(|(first, from, _)| 8 * (from + number + n - first)).filter(|at| at + 8 <= all.len());
        if let (Some(at), Some(word)) = (place, new.get(8 * n..8 * n + 8)) {
            all.replace_range(at..at + 8, word);
        }
    }
    all
}

impl Kind {
    fn registers(&self) -> Option<Registers> {
        match self.name {
            "ESP32" => Some(OF_ESP32),
            "ESP32-S2" => Some(OF_S2),
            _ => None,
        }
    }

    fn is_xtensa(&self) -> bool {
        matches!(self.name, "ESP32" | "ESP32-S2" | "ESP32-S3")
    }
}

impl Chip {
    /// The chip that a part is, by the name of its symbol or its value:
    /// `ESP32-C3-WROOM-02`, `esp32c3`.
    pub fn of(name: &str) -> Option<Chip> {
        let name = name.rsplit(':').next()?.to_uppercase();
        let after = name[name.find("ESP32")? + 5..].trim_start_matches(['-', '_', ' ']);
        // Its family is a letter with a number, such as the C3 of `C3FH4`; the
        // first one has none.
        let digits = after.chars().skip(1).take_while(char::is_ascii_digit).count();
        let family = if digits > 0 && after.starts_with(['C', 'H', 'P', 'S']) { &after[..1 + digits] } else { "" };
        KINDS.iter().find(|kind| kind.name.strip_prefix("ESP32").map(|own| own.trim_start_matches('-')) == Some(family)).map(|kind| Chip { kind })
    }

    pub fn name(&self) -> &'static str {
        self.kind.name
    }

    /// Those that run here, as one writes them.
    pub fn all() -> impl Iterator<Item = &'static str> {
        let mut names = KINDS.map(|kind| kind.name);
        names.sort_unstable();
        names.into_iter()
    }

    /// What its programs are for: `esp32c3`.
    pub fn device(&self) -> &'static str {
        self.kind.called
    }

    /// The pins of its first serial port: that which sends, and that which
    /// hears.
    pub fn console(&self) -> Option<(u8, u8)> {
        self.kind.uarts[0].own
    }

    /// The number of a pin and what it is called, by its name in a symbol:
    /// `GPIO4`, `IO4`, `GPIO20/U0RXD`, `U0TXD`.
    pub fn pin(&self, name: &str) -> Option<(u8, String)> {
        let name = name.to_uppercase();
        let number = |word: &str| word.strip_prefix("GPIO").or(word.strip_prefix("IO"))?.parse::<u8>().ok();
        // As a whole word first: a symbol has `DAC_1/GPIO2_CH8/GPIO25`.
        let number = name.split('/').find_map(number).or_else(|| name.split(['/', '-', '_', '(', ')', ' ']).find_map(number));
        let (sends, hears) = self.kind.uarts[0].own?;
        // The modules call some by what they usually are.
        let number = number.or_else(|| match name.as_str() {
            "U0RXD" | "RXD0" | "RXD" | "RX" => Some(hears),
            "U0TXD" | "TXD0" | "TXD" | "TX" => Some(sends),
            _ => self.kind.names.iter().find(|(known, _)| *known == name).map(|known| known.1),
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
        let head = [0, 0x1000, 0x2000].into_iter().find(|at| bytes.get(*at) == Some(&0xe9)).unwrap_or(0);
        let size = 0x10_0000usize << (bytes.get(head + 3).copied().unwrap_or(0x20) >> 4).min(4);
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
    /// Which of its buses.
    unit: usize,
    /// The parts of I2C, and the words of SPI, that are still to come.
    parts: VecDeque<(u8, u8)>,
    /// The one that is on the wires.
    part: u8,
    /// Of I2C whether the bus is held after it, for it may be read on, and
    /// whether it is such a going on.
    holds: bool,
    goes_on: bool,
    /// Of SPI how many words go before those that are read.
    head: usize,
    wanted: usize,
    read: Vec<u8>,
    refused: bool,
    /// Of SPI which of the controller's own selects it is, and whether that
    /// stays as it is afterwards.
    slot: usize,
    selects: bool,
    /// The last bit of each byte goes first. The registers may be from before
    /// the program said so.
    reversed: bool,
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
    i2c: [(u8, u8, u64); 2],
    spi: [Lead; 2],
    /// Whether the program is a device on I2C.
    answers: bool,
}

/// A controller of SPI.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lead {
    /// MOSI, MISO, SCK and, where it is the device, what selects it.
    pins: [u8; 4],
    serves: bool,
    /// What it selects with itself, and which of these are high for that.
    chosen: [u8; 3],
    high: u32,
    /// The last bit of a byte goes first.
    reversed: bool,
    hertz: u64,
    rests_high: bool,
    second_edge: bool,
    /// The select of the controller that it has left on for no reason.
    selects: u32,
}

impl Default for Lead {
    fn default() -> Lead {
        let (pins, chosen) = ([NO; 4], [NO; 3]);
        Lead { pins, serves: false, chosen, high: 0, reversed: false, hertz: 1_000_000, rests_high: false, second_edge: false, selects: 0 }
    }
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

fn word(bytes: &[u8], at: usize) -> u32 {
    bytes.get(at..at + 4).map_or(0, |four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

impl Setup {
    /// Reads the registers of `looks`.
    fn of(kind: &Kind, read: &[Vec<u8>]) -> Setup {
        let mut new = Setup { i2c: [(NO, NO, 100_000); 2], ..Setup::default() };
        // Its first words come before anything can be read.
        let (sends, hears) = kind.uarts[0].own.unwrap_or((NO, NO));
        new.uart[0] = Port { sends, hears, ..Port::default() };
        let Some(([pins, gives, hears, pads, mux, more, bus], parts)) = read.split_first_chunk() else { return new };
        if parts.len() < 2 + kind.i2c.len() + kind.spi.len() {
            return new;
        }
        let (uarts, parts) = parts.split_at(2);
        let (i2cs, spis) = parts.split_at(kind.i2c.len());
        let enable = kind.enable as usize - 4;
        let bus = if word(bus, 0) >> kind.bus.1 & 3 == 1 { BUS } else { kind.crystal };
        new.enabled = Bits::from(word(pins, enable)) | if kind.pins > 32 { Bits::from(word(pins, enable + 0x0c)) << 32 } else { 0 };
        let gives = |pin: u8| word(gives, 4 * usize::from(pin)) & kind.signals;
        let mux = |pin: u8| word(mux, (kind.mux(pin) - kind.mux) as usize);
        let function = |pin: u8| mux(pin) >> 12 & 7;
        let all = || (0..kind.pins).filter(|pin| kind.flash >> pin & 1 == 0);
        // By the matrix, or as the function that a pin has of its own.
        let giver = |signal: u32, own: Option<(u8, u32)>| {
            let given = all().find(|pin| function(*pin) == kind.plain && gives(*pin) == signal);
            given.or(own.filter(|(pin, needs)| *pin != NO && function(*pin) == *needs).map(|(pin, _)| pin)).unwrap_or(NO)
        };
        let hearer = |signal: usize, own: Option<(u8, u32)>| {
            let set = word(hears, 4 * signal);
            let heard = (set & kind.matrix != 0).then_some((set & (kind.matrix / 2 - 1)) as u8).filter(|pin| *pin < kind.pins && kind.flash >> pin & 1 == 0);
            heard.or(own.filter(|(pin, needs)| *pin != NO && function(*pin) == *needs).map(|(pin, _)| pin)).unwrap_or(NO)
        };
        for pin in all() {
            let bit = 1 << pin;
            let (mut up, mut down) = (mux(pin) >> 8 & 1, mux(pin) >> 7 & 1);
            if let Some((_, at, high, low)) = PULLED.iter().find(|pulled| kind.id == 0 && pulled.0 == pin) {
                (up, down) = (word(more, *at) >> high & 1, word(more, *at) >> low & 1);
            }
            new.up |= if up != 0 { bit } else { 0 };
            new.down |= if down != 0 { bit } else { 0 };
            new.open |= if word(pads, 4 * usize::from(pin)) & 4 != 0 { bit } else { 0 };
        }
        for (n, (uart, set)) in kind.uarts.iter().zip(uarts).enumerate() {
            let (divider, form) = (word(set, 0), word(set, 0x0c));
            let clock = match kind.clocks {
                Clocks::Old => 0,
                Clocks::Own => word(set, 0x64),
                Clocks::Pcr { .. } => word(more, PCR_UARTS[n]),
            };
            let sources = match kind.clocks {
                Clocks::Old if form >> 27 & 1 != 0 => [bus; 4],
                Clocks::Old => [1_000_000; 4],
                Clocks::Own => [0, bus, 17_500_000, kind.crystal],
                Clocks::Pcr { uart, .. } => uart,
            };
            let source = sources[(clock >> 20 & 3) as usize];
            let whole = divider & if kind.clocks == Clocks::Old { 0xf_ffff } else { 0xfff };
            // The function of a pin by which it has the port without the matrix.
            let direct = if n == 0 { 0 } else { 2 };
            // In sixteenths.
            let by = (u64::from(whole) * 16 + u64::from(divider >> 20 & 0xf)) * (u64::from(clock >> 12 & 0xff) + 1);
            let parity = if form & 2 == 0 { 0 } else { 4 | (form as u8 & 1) << 3 };
            let stops = if form >> 4 & 3 > 1 { 16 } else { 0 };
            new.uart[n] = Port {
                sends: giver(uart.sends, uart.own.map(|own| (own.0, direct))),
                hears: hearer(uart.hears, uart.own.map(|own| (own.1, direct))),
                baud: (source * 16).checked_div(by).filter(|baud| *baud > 0).unwrap_or(115_200),
                flags: parity | stops,
                bits: 5 + (form >> 2 & 3) as u8,
            };
        }
        for (n, (i2c, set)) in kind.i2c.iter().zip(i2cs).enumerate() {
            let (low, high) = (word(set, 0) & 0x3fff, word(set, 0x38));
            let (source, period) = match kind.clocks {
                // The first one has its delays beside what is set.
                Clocks::Old if kind.id == 0 => (bus, low + 1 + (high & 0x3fff) + 7),
                Clocks::Old => (if word(set, 4) >> 11 & 1 != 0 { bus } else { 1_000_000 }, low + 1 + (high & 0x3fff) + (high >> 14 & 0x3fff)),
                _ => {
                    let own = word(set, 0x54);
                    let (slow, by) = match kind.clocks {
                        Clocks::Pcr { .. } => (word(more, PCR_I2C) >> 20 & 1, word(more, PCR_I2C) >> 12 & 0xff),
                        _ => (own >> 20 & 1, own & 0xff),
                    };
                    let source = if slow == 0 { kind.crystal } else { 17_500_000 };
                    (source / (u64::from(by) + 1), (low & 0x1ff) + 1 + (high & 0x1ff) + (high >> 9 & 0x7f))
                }
            };
            new.answers |= word(set, 4) & 16 == 0 && word(set, 0x10) & 0x7fff != 0 && giver(i2c.data, None) != NO;
            new.i2c[n] = (giver(i2c.data, None), giver(i2c.clock, None), if low == 0 { 100_000 } else { source / u64::from(period) });
        }
        for (n, (spi, set)) in kind.spi.iter().zip(spis).enumerate() {
            let own = |n: usize| Some((spi.own[n], spi.function));
            let [clock, edges, selects] = kind.spi_at.map(|at| word(set, at as usize - 8));
            let source = match kind.clocks {
                Clocks::Pcr { spi_at, spi, .. } => {
                    let set = word(more, spi_at);
                    // Only the C5 divides it there.
                    spi[(set >> 20 & 3) as usize] / if kind.id == 23 { u64::from(set >> 12 & 0xff) + 1 } else { 1 }
                }
                _ => bus,
            };
            let before = clock >> 18 & if kind.clocks == Clocks::Old { 0x1fff } else { 0xf };
            let serves = word(set, kind.serves.0 as usize - 8) >> kind.serves.1 & 1 != 0;
            let mut rests_high = selects >> 29 & 1 != 0;
            // As the device it has other bits for the edges.
            let edge = match (serves, kind.id) {
                (false, _) => kind.edge,
                (true, 0) => 1 << 6,
                (true, _) => 1 << 8,
            };
            let mut second_edge = rests_high != (edges & edge != 0);
            if serves && kind.id == 0 {
                // It has these the other way round, and once more with lists.
                let by_lists = word(set, kind.lists.at as usize - 8) & 0xf_ffff != 0;
                (rests_high, second_edge) = (rests_high == (by_lists && second_edge), !second_edge);
            }
            let hears = |n: usize| hearer(spi.signals[n] as usize, own(n));
            let gives = |n: usize| giver(spi.signals[n], own(n));
            new.spi[n] = Lead {
                pins: if serves { [hears(0), gives(1), hears(2), hears(3)] } else { [gives(0), hears(1), gives(2), NO] },
                serves,
                chosen: if serves { [NO; 3] } else { [gives(3), giver(spi.more[0], None), giver(spi.more[1], None)] },
                high: selects >> kind.high & 7,
                reversed: word(set, 0) >> 25 & 3 != 0,
                hertz: if clock >> 31 != 0 { source } else { source / (u64::from(before) + 1) / (u64::from(clock >> 12 & 0x3f) + 1) },
                rests_high,
                second_edge,
                selects,
            };
            // As the device it keeps the others off, though they are routed as
            // outputs too.
            let Lead { pins: [out, _, clock, select], .. } = new.spi[n];
            for pin in [out, clock, select].into_iter().filter(|pin| serves && *pin != NO) {
                new.enabled &= !(1 << pin);
            }
        }
        new
    }

    /// The pins that are on a bus.
    fn buses(&self) -> Bits {
        let pins = self.uart[..1].iter().flat_map(|port| [port.sends, port.hears]);
        let pins = pins.chain(self.i2c.iter().flat_map(|i2c| [i2c.0, i2c.1])).chain(self.spi.iter().flat_map(|spi| spi.pins.into_iter().chain(spi.chosen)));
        pins.filter(|pin| *pin != NO).fold(0, |all, pin| all | 1 << pin)
    }
}

/// The emulator, as `remote.rs` speaks to it: an order comes in, and the answer
/// is there to be read.
struct Side {
    kind: &'static Kind,
    bus: BufReader<TcpStream>,
    /// The same for the second serial port, for the emulator gives one to each
    /// connection. It holds the clock too, so that what it says has its order.
    second: BufReader<TcpStream>,
    usb: Option<Cable>,
    echo: Echo,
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
    /// A bus of I2C that is held after a byte, and until when the chip may read
    /// on. Drivers read in pieces, and the original ESP32 takes the last byte by
    /// itself.
    open: Option<(usize, Time)>,
    setup: Setup,
    looks: Vec<(u32, usize)>,
    /// What was read for it, how often, and whether the rest has to be read.
    read: Vec<Vec<u8>>,
    steps: u64,
    stirred: bool,
    /// How many steps are still to be short, for the program is setting up pins.
    brisk: u32,
    /// What was told of the wiring, and the levels at the pins.
    claimed: Option<Vec<u8>>,
    driven: Option<Bits>,
    levels: Bits,
    /// Which of its own selects each controller of SPI gives now.
    selected: [Option<usize>; 2],
    /// What each has heard as the device since it was selected.
    heard: [Vec<u8>; 2],
    sent: u64,
    /// Whose voltage is asked for, when, and which is next.
    measures: Option<u8>,
    measured: Time,
    words: Vec<[u8; 8]>,
    trouble: String,
    /// Where a debugger wants it to stop, and whether it may come to that.
    breaks: Vec<u32>,
    watched: bool,
    /// What it has answered while we waited for that.
    replies: VecDeque<String>,
    /// Whether it is held for the debugger, and the core that came to a stop.
    halted: bool,
    fresh: bool,
    hit: Option<usize>,
    /// It was stopped before it came to the end of what it was granted.
    amid: bool,
    /// What was asked at the port for GDB and has no answer yet, in its order:
    /// which of `looks`, or none where nobody wants it any more.
    owed: VecDeque<Option<usize>>,
    owed_since: Instant,
    /// Where its grant ends, by its own clock: it may run over that a little, and
    /// the next one counts from there all the same.
    ends: u64,
    /// It began anew, and where the end of its grant is then is not known.
    anew: bool,
}

fn broken(why: impl Into<String>) -> std::io::Error {
    std::io::Error::other(why.into())
}

fn send_to(bus: &mut BufReader<TcpStream>, message: &[u8]) -> std::io::Result<()> {
    let mut frame = (message.len() as u32).to_le_bytes().to_vec();
    frame.extend(message);
    bus.get_mut().write_all(&frame)
}

fn hear_from(bus: &mut BufReader<TcpStream>) -> std::io::Result<Vec<u8>> {
    let mut length = [0; 4];
    bus.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length) as usize;
    if !(2..1 << 24).contains(&length) {
        return Err(broken("it speaks otherwise than we know"));
    }
    let mut frame = vec![0; length];
    bus.read_exact(&mut frame)?;
    let topic = usize::from(u16::from_le_bytes([frame[0], frame[1]]));
    Ok(frame.split_off((2 + topic).min(length)))
}

impl Side {
    fn send(&mut self, message: &[u8]) -> std::io::Result<()> {
        send_to(&mut self.bus, message)
    }

    /// A message from the emulator, without its topic.
    fn hear(&mut self) -> std::io::Result<Vec<u8>> {
        hear_from(&mut self.bus)
    }

    /// Lets the chip run so much further. It goes as far as both have said.
    fn grant(&mut self, time: Time) -> std::io::Result<()> {
        self.granted += time;
        self.ends += time / NANO;
        let message = inner(40, &number(1, time / NANO));
        send_to(&mut self.bus, &message)?;
        send_to(&mut self.second, &message)
    }

    /// Takes what the second serial port has said, up to where the chip stands
    /// still; that it does is told on each connection.
    fn pass_second(&mut self) -> std::io::Result<()> {
        loop {
            let heard = hear_from(&mut self.second)?;
            let all = fields(&heard);
            if in_field(&all, 41).is_some() {
                if of_field(&all, 1) + LEAST / NANO / 2 >= self.stopped.0 {
                    return Ok(());
                }
                continue;
            }
            if let Some(said) = in_field(&all, 10) {
                let bytes = in_field(&fields(said), 2).unwrap_or_default().to_vec();
                // It was before the chip came to its stop.
                let at = self.stopped.1.saturating_sub(self.stopped.0.saturating_sub(of_field(&all, 1)) * NANO);
                let after = self.events.partition_point(|(other, _)| *other <= at);
                self.events.insert(after, (at, Event::Said(1, bytes)));
            }
        }
    }

    /// The second connection says which pins its port has.
    fn register_second(&mut self) -> std::io::Result<()> {
        let mut claims = inner(3, &inner(23, &[]));
        if let Some((sends, hears)) = self.line(1) {
            claims.extend(inner(3, &inner(4, &[number(1, sends.into()), number(2, hears.into())].concat())));
        }
        if let Some(n) = self.devices().nth(1) {
            claims.extend(inner(3, &inner(22, &number(1, self.setup.spi[n].pins[3].into()))));
        }
        send_to(&mut self.second, &inner(4, &[number(1, 1), inner(2, b"circuitwright second"), claims].concat()))?;
        loop {
            let heard = hear_from(&mut self.second)?;
            if let Some(told) = in_field(&fields(&heard), 5) {
                let told = fields(told);
                if of_field(&told, 5) == 0 {
                    return Err(broken("it does not take the pins of the second serial port"));
                }
                return self.pass_second();
            }
        }
    }

    /// The pins of a serial port for the emulator, which wants both: for one
    /// that the program does not use, a pad of the flash stands in.
    fn line(&self, n: usize) -> Option<(u8, u8)> {
        let port = self.setup.uart[n];
        let spare = self.kind.pool().into_iter().rev().nth(n).unwrap_or(NO);
        match (port.sends, port.hears) {
            (NO, NO) => None,
            (NO, hears) => Some((spare, hears)),
            (sends, NO) => Some((sends, spare)),
            (sends, hears) => (sends != hears).then_some((sends, hears)),
        }
    }

    /// Takes what has come over USB, as far as no serial port says it too.
    fn listen(&mut self) {
        let mut heard = Vec::new();
        let mut piece = [0; 1024];
        // Nothing more is there, or it has ended, which is seen elsewhere.
        while let Some(count) = self.usb.as_mut().and_then(|usb| usb.read(&mut piece).ok()).filter(|count| *count > 0) {
            heard.extend(&piece[..count]);
        }
        let told = self.echo.usb(&heard, self.granted, USB_ALONE);
        if !told.is_empty() {
            self.events.push_back((self.granted, Event::Said(USB, told)));
        }
    }

    /// Which pad of the flash stands for which select of which controller: the
    /// first ones, those that are at a pin, and the others while there are pads.
    fn selects(&self) -> Vec<(u8, usize, usize)> {
        let leads: Vec<usize> = (0..self.kind.spi.len()).filter(|n| self.setup.spi[*n].pins[2] != NO && !self.setup.spi[*n].serves).collect();
        let mut all: Vec<(usize, usize)> = (0..3).flat_map(|slot| leads.iter().map(move |n| (*n, slot))).collect();
        all.sort_by_key(|(n, slot)| *slot > 0 && self.setup.spi[*n].chosen[*slot] == NO);
        let pool = self.kind.pool();
        pool[..pool.len().saturating_sub(2)].iter().zip(all).map(|(pad, (n, slot))| (*pad, n, slot)).collect()
    }

    /// The controllers of SPI that are the device, for each connection one.
    fn devices(&self) -> impl Iterator<Item = usize> {
        let spi = self.setup.spi;
        (0..spi.len()).filter(move |n| spi[*n].serves && spi[*n].pins[3] != NO)
    }

    fn order(&mut self, packet: &str) -> std::io::Result<()> {
        let sum = packet.bytes().fold(0u8, |sum, byte| sum.wrapping_add(byte));
        self.gdb.get_mut().write_all(format!("${packet}#{sum:02x}").as_bytes())
    }

    /// The next answer at the port for GDB. That it has come to a stop may come
    /// in between.
    fn answered(&mut self) -> std::io::Result<String> {
        loop {
            let text = match self.replies.pop_front() {
                Some(text) => text,
                None => self.packet()?,
            };
            if !text.starts_with('T') || !self.watched {
                return Ok(text);
            }
            self.stopped_at(&text);
        }
    }

    /// Asks it something whose answer `collect` takes.
    fn ask(&mut self, packet: &str, what: Option<usize>) -> std::io::Result<()> {
        if self.owed.is_empty() {
            self.owed_since = Instant::now();
        }
        self.owed.push_back(what);
        self.order(packet)
    }

    /// Takes the answers that are there, and tells whether a register is another
    /// than before. Mostly all are: it hears us before it runs on. But its two
    /// ports are two connections, and a busy computer may bring it what it was
    /// granted first. When the program then begins a transfer, there is no answer
    /// before that has its own, for which it does not wait long: so neither do we.
    fn collect(&mut self) -> std::io::Result<bool> {
        let end = Instant::now() + MOMENT;
        let mut changed = false;
        while let Some(what) = self.owed.front().copied() {
            while self.replies.is_empty() && !is_there(&self.gdb)? {
                let now = Instant::now();
                if now > self.owed_since + PATIENCE {
                    return Err(broken("it does not answer"));
                }
                if now > end {
                    return Ok(changed);
                }
                std::thread::yield_now();
            }
            let text = self.answered()?;
            self.owed.pop_front();
            self.owed_since = Instant::now();
            let Some(n) = what else { continue };
            let read = bytes_of(&text);
            // The levels themselves come as events.
            let from = if n == 0 { self.kind.enable as usize - 4 } else { 0 };
            let is_new = self.read[n].get(from..) != read.get(from..);
            self.stirred |= is_new && n < 2;
            changed |= is_new;
            self.read[n] = read;
        }
        Ok(changed)
    }

    /// `T05swbreak:;thread:2;`
    fn stopped_at(&mut self, text: &str) {
        let thread = text.split("thread:").nth(1).and_then(|rest| usize::from_str_radix(rest.split(';').next()?, 16).ok());
        (self.halted, self.hit) = (true, Some(thread.unwrap_or(1).max(1) - 1));
    }

    /// Waits until the emulator has something to say, or has come to where the
    /// debugger wants it: then there is nothing to hear.
    fn has_come(&mut self) -> std::io::Result<bool> {
        let end = Instant::now() + PATIENCE;
        while self.hit.is_none() {
            if is_there(&self.bus)? {
                return Ok(false);
            }
            if is_there(&self.gdb)? {
                let text = self.packet()?;
                match text.starts_with('T') {
                    true => self.stopped_at(&text),
                    false => self.replies.push_back(text),
                }
            } else if Instant::now() > end {
                return Err(broken("it does not answer"));
            } else {
                std::thread::yield_now();
            }
        }
        // What it did until then is on its way.
        while is_there(&self.bus)? {
            let heard = self.hear()?;
            self.take(&fields(&heard));
        }
        Ok(true)
    }

    fn packet(&mut self) -> std::io::Result<String> {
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
        let pins = ((1u64 << self.kind.pins) - 1) & !(self.kind.missing as u64);
        let mut claims = [inner(1, &[number(1, pins), number(2, pins)].concat()), inner(23, &[]), inner(19, &[])].concat();
        for pin in self.kind.analog {
            claims.extend(inner(5, &number(1, (*pin).into())));
        }
        let is = |pins: &[u8]| pins.iter().all(|pin| *pin != NO);
        if let Some((sends, hears)) = self.line(0) {
            claims.extend(inner(4, &[number(1, sends.into()), number(2, hears.into())].concat()));
        }
        for (data, clock, _) in setup.i2c {
            if is(&[data, clock]) {
                for address in 0..128 {
                    claims.extend(inner(2, &[number(1, address), number(2, clock.into()), number(3, data.into())].concat()));
                }
            }
        }
        for (pad, n, _) in self.selects() {
            claims.extend(inner(3, &[number(1, pad.into()), number(2, setup.spi[n].pins[2].into())].concat()));
        }
        if let Some(n) = self.devices().next() {
            claims.extend(inner(22, &number(1, setup.spi[n].pins[3].into())));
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
        loop {
            let heard = self.hear()?;
            let all = fields(&heard);
            if in_field(&all, 41).is_some() {
                // All grants before are forgotten.
                self.ends = of_field(&all, 1);
                return Ok(());
            }
        }
    }

    /// Takes a message in which something has happened. Whether it stands still
    /// now: for a grant, or for the answer to a transfer.
    fn take(&mut self, all: &[(u32, Field)]) -> Option<bool> {
        let stamp = of_field(all, 1);
        let at = self.stopped.1 + stamp.saturating_sub(self.stopped.0) * NANO;
        if in_field(all, 41).is_some() {
            // After a debugger it may tell of the same stop again.
            if std::mem::take(&mut self.anew) {
                self.ends = stamp.saturating_sub(2000);
            } else if stamp + LEAST / NANO / 2 < self.ends {
                return None;
            }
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
            self.anew = true;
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
            new.unit = (of_field(&i2c, 1) as usize).min(1);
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
                // Whether the last byte is taken or refused, for the device to
                // let go, is known by what comes after: see `open`.
                new.parts.extend((1..read).map(|_| (b'R', 1)));
                new.parts.push_back((b'L', 0));
                (new.holds, new.goes_on) = (true, goes_on);
                return new;
            }
            new.parts.push_back((b'P', 0));
        } else if let Some(spi) = in_field(asked, 3) {
            let spi = fields(spi);
            (new.is_spi, new.wanted) = (true, of_field(&spi, 4) as usize);
            let bus = of_field(&spi, 1);
            new.unit = self.kind.spi.iter().position(|spi| spi.bus == bus).unwrap_or(0);
            new.asks = new.wanted > 0;
            for phase in [6, 7] {
                new.parts.extend(in_field(&spi, phase).and_then(|phase| in_field(&fields(phase), 3)).unwrap_or_default().iter().map(|byte| (b'X', *byte)));
            }
            new.parts.extend((0..of_field(&spi, 8) / 8).map(|_| (b'X', 0)));
            new.head = new.parts.len();
            let sent = in_field(&spi, 3).unwrap_or_default();
            new.parts.extend((0..sent.len().max(new.wanted)).map(|n| (b'X', sent.get(n).copied().unwrap_or(0))));
            new.reversed = of_field(&spi, 11) != 0;
            (new.slot, new.selects) = ((of_field(&spi, 2) as usize).min(2), of_field(&spi, 12) != 0);
        }
        new
    }

    /// Hears what happens until the chip stands still.
    fn pass(&mut self) -> std::io::Result<bool> {
        loop {
            if self.watched && self.has_come()? {
                self.amid = true;
                self.listen();
                return Ok(false);
            }
            let heard = self.hear()?;
            if let Some(stands) = self.take(&fields(&heard)) {
                if stands {
                    self.pass_second()?;
                    self.listen();
                }
                return Ok(stands);
            }
        }
    }

    /// Lets the chip run on, and looks how its pins are set up. That is as it
    /// was when it began, for it answers this before anything else.
    fn step(&mut self) -> std::io::Result<()> {
        let behind = self.now.saturating_sub(self.granted);
        self.brisk = if self.stirred { BRISK } else { self.brisk.saturating_sub(1) };
        let step = if self.brisk > 0 { SHORT } else { STEP }.max(behind).next_multiple_of(LEAST);
        // Just let go by the debugger it would answer one step late.
        if std::mem::take(&mut self.fresh) {
            self.grant(step)?;
            return if self.pass()? { self.follow() } else { Ok(()) };
        }
        self.steps += 1;
        let all = self.stirred || self.steps.is_multiple_of(RARELY);
        let uses_spi = self.setup.spi.iter().any(|spi| spi.pins[2] != NO);
        let (count, spis) = (self.looks.len(), self.kind.spi.len());
        let looks = |n: usize| n < 2 || all || (n + spis >= count && uses_spi);
        if self.owed.is_empty() {
            for n in (0..count).filter(|n| looks(*n)) {
                let (at, length) = self.looks[n];
                self.ask(&format!("m{at:x},{length:x}"), Some(n))?;
            }
        }
        self.grant(step)?;
        let stands = self.pass()?;
        self.stirred = false;
        let changed = self.collect()?;
        // All of them again, once it has answered.
        self.stirred |= !self.owed.is_empty();
        if changed {
            self.setup = Setup::of(self.kind, &self.read);
            // The emulator has neither: it would be silent, and nobody knew why.
            if self.setup.answers {
                self.trouble = "is a device on I2C here, which its emulator does not have: nobody answers at its address".into();
            } else if self.setup.spi.iter().any(|spi| spi.serves) && matches!(self.kind.id, 0 | 2) {
                self.trouble = format!("is a device on SPI here, which its emulator does not have for the {}: its program hears nothing", self.kind.name);
            }
        }
        if stands { self.follow() } else { Ok(()) }
    }

    /// Writes to a register. It takes a moment of its time to hear of it.
    fn put(&mut self, at: u32, value: u32) -> std::io::Result<()> {
        let bytes: String = value.to_le_bytes().iter().map(|byte| format!("{byte:02x}")).collect();
        self.ask(&format!("M{at:x},4:{bytes}"), None)
    }

    /// Goes after the program when it has given a bus other pins.
    fn follow(&mut self) -> std::io::Result<()> {
        let setup = &self.setup;
        let pins = setup.uart.iter().flat_map(|uart| [uart.sends, uart.hears]).chain(setup.i2c.iter().flat_map(|i2c| [i2c.0, i2c.1]));
        let of_spi = setup.spi.iter().flat_map(|spi| [spi.pins[2], spi.pins[3], spi.serves.into()].into_iter().chain(spi.chosen));
        let now: Vec<u8> = pins.chain(of_spi).collect();
        // All at once: the program may begin a transfer at any time, and then the
        // chip hears nothing more until that has its answer.
        let mut puts = Vec::new();
        if self.claimed.as_ref() != Some(&now) {
            self.claimed = Some(now);
            // Both while it stands at one place: what each grants counts from
            // there, and only who has granted least is told of a stop.
            self.register()?;
            self.register_second()?;
            for (spare, n, slot) in self.selects() {
                let spi = &self.kind.spi[n];
                let signal = [spi.signals[3], spi.more[0], spi.more[1]][slot];
                puts.push((self.kind.mux(spare), self.kind.plain << 12));
                // Its own select goes there, whatever the program does with it.
                puts.push((self.kind.gpio + self.kind.gives + 4 * u32::from(spare), signal));
                puts.push((self.kind.gpio + self.kind.enable + 4, 1 << spare));
            }
        }
        // Arduino leaves all selects of the controller on, of which a board has
        // one at a pin. The emulator takes that for no device.
        for (n, spi) in self.kind.spi.iter().enumerate() {
            let Lead { pins, serves, chosen, selects: on, .. } = self.setup.spi[n];
            if pins[2] != NO && !serves && on & (self.kind.others | 1) == 0 {
                let one = chosen.iter().position(|pin| *pin != NO).unwrap_or(0);
                puts.push((spi.at + self.kind.spi_at[2], on | (self.kind.others | 1) & !(1 << one)));
            }
        }
        if puts.is_empty() {
            return Ok(());
        }
        for (at, value) in &puts {
            self.put(*at, *value)?;
        }
        // It does this before anything else.
        self.grant(LEAST)?;
        self.pass()?;
        // That one of them is not done yet is no change of what was read.
        let changed = self.collect()?;
        self.stirred |= changed || !self.owed.is_empty();
        Ok(())
    }

    /// Gives the chip the levels at its pins.
    fn drive(&mut self, levels: Bits) -> std::io::Result<()> {
        // What it drives itself is no input, and a bus is told as bytes.
        let setup = &self.setup;
        let buses = setup.i2c.iter().flat_map(|i2c| [i2c.0, i2c.1]).filter(|pin| *pin != NO).fold(0, |all, pin| all | 1 << pin);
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
            let unit = transfer.unit as u8;
            match what {
                b'X' => {
                    let value = if transfer.reversed { value.reverse_bits() } else { value };
                    self.tell(b'X', unit, value.into(), 0);
                }
                _ => self.tell(b'T', unit, value.into(), what.into()),
            }
            return Ok(());
        }
        let Some(done) = self.transfer.take() else { return Ok(()) };
        if done.is_spi {
            self.selected[done.unit] = done.selects.then_some(done.slot);
        } else if done.holds {
            self.open = Some((done.unit, self.now + HELD));
        }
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
            (b'x', _) => transfer.read.push(if transfer.reversed { (value as u8).reverse_bits() } else { value as u8 }),
            (b't', 0) if matches!(transfer.part, b'R' | b'L') => transfer.read.push(more as u8),
            (b't', 0) => {}
            _ => {
                (transfer.refused, transfer.holds) = (true, false);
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
                    match (news[1], &mut self.usb) {
                        (USB, Some(usb)) => usb.write_all(&[value as u8])?,
                        (1, _) => send_to(&mut self.second, &bytes)?,
                        _ => self.send(&bytes)?,
                    }
                }
                b'a' if news[1] == 0 => {
                    let pin = self.measures.unwrap_or(0);
                    let volts = [number(1, pin.into()), number(2, ((more as i32).max(0) as u64 + 500) / 1000)].concat();
                    self.send(&[number(1, self.stopped.0), inner(13, &volts)].concat())?;
                }
                // As the device: a byte has come, or the select has gone.
                b'x' if self.setup.spi[usize::from(news[1] & 1)].serves => self.heard[usize::from(news[1] & 1)].push(value as u8),
                b'y' if value == 1 => self.hand_over(news[1].into())?,
                b'y' => {}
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
        if self.hit.is_none() && std::mem::take(&mut self.amid) && self.pass()? {
            self.follow()?;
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
                    Event::Said(port, bytes) => {
                        if port != USB {
                            self.echo.uart(&bytes);
                        }
                        bytes.iter().for_each(|byte| self.tell(b'U', port, (*byte).into(), 0));
                    }
                    Event::Reset => {
                        (self.levels, self.selected) = (Bits::MAX, [None; 2]);
                        (self.claimed, self.open) = (None, None);
                        self.tell(b'Z', 0, 0, 0);
                    }
                    Event::Transfer(mut transfer) => {
                        if let Some((_, _)) = self.open.take_if(|(unit, _)| !transfer.is_spi && *unit == transfer.unit) {
                            if !transfer.goes_on {
                                transfer.parts.push_front((b'P', 0));
                            }
                            transfer.parts.push_front((b'A', transfer.goes_on.into()));
                        }
                        let (unit, slot) = (transfer.unit, transfer.slot);
                        let selects = transfer.is_spi && self.setup.spi[unit].chosen[slot] != NO && self.selected[unit] != Some(slot);
                        self.transfer = Some(transfer);
                        // A select of its own first, for the device to see.
                        if selects {
                            self.selected[unit] = Some(slot);
                            self.now += 500_000;
                        }
                        self.go_on()?;
                    }
                }
                return Ok(());
            }
            if self.hit.is_some() {
                return Ok(());
            }
            // It has read all that it wants.
            if let Some((unit, _)) = self.open.take_if(|(_, end)| self.granted >= *end && *end <= until.max(self.now)) {
                self.transfer = Some(Transfer { unit, parts: [(b'A', 0), (b'P', 0)].into(), ..Transfer::default() });
                self.go_on()?;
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
        let pins = self.kind.analog;
        let used = setup.enabled | setup.up | setup.down | setup.buses();
        let may = |pin: &u8| used >> pin & 1 == 0;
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
        for (spi, selected) in setup.spi.iter().zip(self.selected) {
            if spi.serves {
                // What it answers is made by who knows the wires.
                let back = if spi.pins[1] != NO { 1 << spi.pins[1] } else { 0 };
                (driven, high) = (driven | back, high & !back);
                continue;
            }
            for pin in [spi.pins[0], spi.pins[2]].into_iter().filter(|pin| *pin != NO) {
                driven |= 1 << pin;
            }
            for (slot, pin) in spi.chosen.into_iter().enumerate().filter(|(_, pin)| *pin != NO) {
                let select = 1 << pin;
                driven |= select;
                let is_high = (spi.high >> slot & 1 == 1) == (selected == Some(slot));
                high = if is_high { high | select } else { high & !select };
            }
        }
        [driven, high & driven, setup.up & !driven, setup.down & !driven]
    }

    fn told(&mut self) {
        let mut answer = self.now.to_le_bytes().to_vec();
        for pins in self.pins() {
            answer.extend(pins.to_le_bytes());
        }
        let bit = |hertz: u64| (crate::engine::SECOND / hertz.max(1)) as u32;
        let mut bus = |bit: u32, flags: u8, bits: u8, pins: [u8; 4]| {
            answer.extend(bit.to_le_bytes());
            answer.extend([flags, bits, pins[0], pins[1], pins[2], pins[3], 0, 0]);
        };
        let setup = &self.setup;
        for n in 0..UARTS {
            match setup.uart.get(n) {
                Some(port) if port.sends != NO || port.hears != NO => {
                    let flags = port.flags | u8::from(port.sends != NO) | u8::from(port.hears != NO) << 1;
                    bus(bit(port.baud), flags, port.bits, [port.sends, port.hears, NO, 0]);
                }
                _ => bus(0, 0, 0, [NO; 4]),
            }
        }
        for n in 0..PARTS {
            match setup.spi.get(n).filter(|spi| spi.pins[2] != NO) {
                Some(spi) => {
                    let flags = u8::from(spi.rests_high) << 1 | u8::from(spi.second_edge) << 2 | u8::from(spi.reversed && spi.serves) << 3 | u8::from(spi.serves) << 4;
                    bus(bit(spi.hertz), flags, 8, spi.pins);
                }
                None => bus(0, 0, 0, [NO; 4]),
            }
        }
        for n in 0..PARTS {
            match setup.i2c.get(n).filter(|i2c| i2c.0 != NO && i2c.1 != NO) {
                Some((data, clock, hertz)) => bus(bit(*hertz), 0, 0, [*data, *clock, NO, 0]),
                None => bus(0, 0, 0, [NO; 4]),
            }
        }
        // The core that has come to a stop, once the board knows all before it.
        let hit = self.hit.filter(|_| self.events.is_empty() && self.transfer.is_none());
        answer.extend((hit.unwrap_or(0) as u32).to_le_bytes());
        let trouble = self.trouble.as_bytes();
        let count = self.words.len().min(255);
        answer.extend([if hit.is_some() { HIT } else { RUNS }, count as u8, trouble.len().min(255) as u8]);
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
            _ => {
                let told = self.look_inside(what, number(1), news)?;
                let mut answer = (told.len() as u32).to_le_bytes().to_vec();
                answer.extend(told);
                self.answer = answer.into();
                return Ok(());
            }
        }
        self.told();
        Ok(())
    }

    /// Whether the chip waits for what a device answers: then it does not hear
    /// a debugger.
    fn is_waiting(&self) -> bool {
        let waits = |event: &Event| matches!(event, Event::Transfer(transfer) if transfer.asks);
        self.transfer.as_ref().is_some_and(|transfer| transfer.asks) || self.events.iter().any(|(_, event)| waits(event))
    }

    /// Holds it for the debugger, if that can be.
    fn halt(&mut self) -> std::io::Result<bool> {
        if !self.halted && !self.is_waiting() {
            self.gdb.get_mut().write_all(&[3])?;
            // What it still owed comes before that.
            while !self.packet()?.starts_with('T') {}
            (self.halted, self.stirred) = (true, self.stirred || !self.owed.is_empty());
            self.owed.clear();
        }
        // At a breakpoint it answers at once.
        while self.halted && !self.owed.is_empty() {
            self.answered()?;
            self.owed.pop_front();
            self.stirred = true;
        }
        Ok(self.halted)
    }

    fn asked(&mut self, packet: &str) -> std::io::Result<String> {
        self.order(packet)?;
        self.packet()
    }

    /// It was selected as the device on SPI: the bytes that it will send. The
    /// emulator tells them only once it has all that it hears.
    fn will_send(&mut self, n: usize) -> std::io::Result<Vec<u8>> {
        let (Some(spi), lists) = (self.kind.spi.get(n), &self.kind.lists) else { return Ok(Vec::new()) };
        let link = if lists.channels == 0 {
            self.peek(spi.at + lists.at, 4)?.map(|link| word(&link, 0))
        } else {
            let whose = self.peek(lists.whose, 0xc0 * (lists.channels as usize - 1) + 4)?.unwrap_or_default();
            let channel = (0..lists.channels).find(|channel| word(&whose, 0xc0 * *channel as usize) & 63 == lists.first + n as u32);
            match channel {
                Some(channel) => self.peek(lists.at + lists.next * channel, 4)?.map(|link| word(&link, 0)),
                None => None,
            }
        };
        let mut next = match link.unwrap_or(0) {
            link if lists.memory == 0 => link,
            link if link & 0xf_ffff != 0 => lists.memory | link & 0xf_ffff,
            _ => 0,
        };
        if next == 0 {
            return Ok(self.peek(spi.at + self.kind.buffer, 64)?.unwrap_or_default());
        }
        let mut all = Vec::new();
        // No transfer is longer than this.
        while next != 0 && all.len() < 32768 {
            let Some(piece) = self.peek(next, 12)? else { break };
            let (about, from) = (word(&piece, 0), word(&piece, 4));
            let length = (about >> 12 & 0xfff) as usize;
            if length > 0 {
                all.extend(self.peek(from, length)?.unwrap_or_default());
            }
            next = if about >> 30 & 1 != 0 || length == 0 { 0 } else { word(&piece, 8) };
        }
        Ok(all)
    }

    /// Reads from its memory while it runs on for a moment, if it can answer.
    fn peek(&mut self, at: u32, length: usize) -> std::io::Result<Option<Vec<u8>>> {
        if self.is_waiting() || self.halted || self.amid {
            return Ok(None);
        }
        if std::mem::take(&mut self.fresh) {
            self.grant(LEAST)?;
            if !self.pass()? {
                return Ok(None);
            }
        }
        // What it owes from before comes first.
        while !self.owed.is_empty() {
            self.grant(LEAST)?;
            let stands = self.pass()?;
            self.stirred |= self.collect()?;
            if !stands {
                return Ok(None);
            }
        }
        self.ask(&format!("m{at:x},{length:x}"), None)?;
        self.grant(LEAST)?;
        let mut stands = self.pass()?;
        let end = Instant::now() + MOMENT;
        loop {
            if !self.replies.is_empty() || is_there(&self.gdb)? {
                let text = self.answered()?;
                self.owed.pop_front();
                return Ok(Some(bytes_of(&text)).filter(|read| read.len() == length));
            }
            if Instant::now() < end {
                std::thread::yield_now();
            } else if stands && Instant::now() < self.owed_since + PATIENCE {
                self.grant(LEAST)?;
                stands = self.pass()?;
            } else {
                return Ok(None);
            }
        }
    }

    /// What it has heard as the device on SPI, all at once: its program looks
    /// at that only when the select has gone.
    fn hand_over(&mut self, n: usize) -> std::io::Result<()> {
        let Some(heard) = self.heard.get_mut(n).map(std::mem::take).filter(|heard| !heard.is_empty()) else { return Ok(()) };
        let Some(connection) = self.devices().position(|other| other == n) else { return Ok(()) };
        self.sent += 1;
        let transfer = inner(38, &[number(1, self.sent), inner(2, &heard)].concat());
        let message = [number(1, self.stopped.0), transfer].concat();
        send_to(if connection == 0 { &mut self.bus } else { &mut self.second }, &message)
    }

    /// What a debugger asks, by the orders of `remote.rs`. An empty answer is
    /// that there is none.
    fn look_inside(&mut self, what: u8, number: u64, more: &[u8]) -> std::io::Result<Vec<u8>> {
        if what == b'e' {
            return self.will_send(number as usize);
        }
        if what == b'b' {
            return self.let_go(number, more).map(|()| Vec::new());
        }
        if !self.halt()? {
            return Ok(Vec::new());
        }
        let hex = |bytes: &[u8]| bytes.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
        let (low, high) = (number as u32, (number >> 32) as u32);
        // The memory is that of both cores.
        if matches!(what, b'G' | b'P' | b'p' | b'q') {
            self.asked(&format!("Hg{:x}", (low & 0xffff) + 1))?;
        }
        let order = self.kind.registers();
        let text = match what {
            b'h' => return Ok(vec![1]),
            b'G' => {
                let told = self.asked("g")?;
                order.map_or(told.clone(), |order| in_order(order, &told))
            }
            b'P' => {
                let told = self.asked("g")?;
                let all = match order {
                    Some(order) => back(order, &told, 0, &hex(&more[..(4 * order.0).min(more.len())])),
                    // Filled up to whole words.
                    None => hex(&more[..(told.len() / 2).min(more.len())]),
                };
                self.asked(&format!("G{all}"))?
            }
            b'p' => match order {
                Some(order) => in_order(order, &self.asked("g")?).get(8 * high as usize..8 * high as usize + 8).unwrap_or_default().into(),
                None => self.asked(&format!("p{high:x}"))?,
            },
            b'q' => {
                let value = hex(&more[..((low >> 16) as usize).min(more.len())]);
                match order {
                    Some(order) => {
                        let told = self.asked("g")?;
                        self.asked(&format!("G{}", back(order, &told, high as usize, &value)))?
                    }
                    None => self.asked(&format!("P{high:x}={value}"))?,
                }
            }
            b'm' => self.asked(&format!("m{low:x},{high:x}"))?,
            b'M' => self.asked(&format!("M{low:x},{high:x}:{}", hex(&more[..(high as usize).min(more.len())])))?,
            _ => String::new(),
        };
        // `E14` and `OK` are no bytes.
        let pair = |pair: &[u8]| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok();
        let all: Option<Vec<u8>> = text.as_bytes().chunks(2).map(pair).collect();
        Ok(all.filter(|_| text.len().is_multiple_of(2)).unwrap_or_default())
    }

    /// Lets it go on, to where the debugger wants it next.
    fn let_go(&mut self, number: u64, at: &[u8]) -> std::io::Result<()> {
        let count = (number as u32 as usize).min(at.len() / 4);
        let wanted: Vec<u32> = (0..count).map(|n| word(at, 4 * n)).collect();
        let (steps, core, alone) = (number >> 32 & 1 != 0, number >> 40 & 0xff, number >> 48 & 1 != 0);
        if !self.halted && !steps && wanted == self.breaks {
            return Ok(());
        }
        if !self.halt()? {
            return Ok(());
        }
        for (sign, all, others) in [('z', self.breaks.clone(), &wanted), ('Z', wanted.clone(), &self.breaks.clone())] {
            for at in all.iter().filter(|at| !others.contains(at)) {
                self.asked(&format!("{sign}0,{at:x},2"))?;
            }
        }
        self.watched = steps || !wanted.is_empty();
        self.breaks = wanted;
        (self.halted, self.hit, self.fresh) = (false, None, true);
        if !steps {
            return self.order("c");
        }
        self.order(&format!("vCont;s:{:x}{}", core + 1, if alone { "" } else { ";c" }))?;
        // That takes none of its time, unless it sleeps.
        self.gdb.get_ref().set_read_timeout(Some(STEPPED))?;
        let there = self.gdb.fill_buf().is_ok();
        self.gdb.get_ref().set_read_timeout(Some(PATIENCE))?;
        if there {
            let text = self.packet()?;
            self.stopped_at(&text);
        }
        Ok(())
    }

    fn reset(&mut self) -> std::io::Result<()> {
        // No debugger holds it in this.
        if self.halted || !self.breaks.is_empty() {
            self.let_go(0, &[])?;
        }
        (self.watched, self.hit) = (false, None);
        if std::mem::take(&mut self.amid) {
            self.pass()?;
        }
        if let Some(transfer) = self.transfer.take().filter(|transfer| transfer.asks) {
            let reply = [number(1, transfer.id), number(4, if transfer.is_spi { 2 } else { 1 })].concat();
            self.send(&inner(8, &reply))?;
            self.pass()?;
        }
        for level in [0, 1] {
            self.send(&[number(1, self.stopped.0), inner(34, &number(1, level))].concat())?;
            self.grant(LEAST)?;
            while !self.pass()? {
                self.events.clear();
            }
        }
        self.events.clear();
        self.open = None;
        self.words.clear();
        (self.levels, self.selected, self.claimed) = (Bits::MAX, [None; 2], None);
        self.heard = Default::default();
        // The time that this took is none of the board's.
        (self.granted, self.stopped.1) = (self.now, self.now);
        (self.setup, self.stirred) = (Setup::of(self.kind, &[]), true);
        // What it still tells is of the time before.
        self.owed.iter_mut().for_each(|what| *what = None);
        Ok(())
    }
}

/// What the port for GDB tells as digits.
fn bytes_of(text: &str) -> Vec<u8> {
    let byte = |at: usize| u8::from_str_radix(text.get(at..at + 2)?, 16).ok();
    (0..text.len()).step_by(2).map_while(byte).collect()
}

/// Whether there is something to read, or it has ended, which shows when it is
/// read.
fn is_there(from: &BufReader<TcpStream>) -> std::io::Result<bool> {
    if !from.buffer().is_empty() {
        return Ok(true);
    }
    let stream = from.get_ref();
    stream.set_nonblocking(true)?;
    let there = stream.peek(&mut [0]);
    stream.set_nonblocking(false)?;
    match there {
        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => Ok(false),
        other => other.map(|_| true),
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

/// The console at the USB port of the chip, which the emulator has as its own.
/// Read like this it never waits.
#[cfg(unix)]
type Cable = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type Cable = TcpStream;

#[cfg(unix)]
fn cable(command: &mut std::process::Command) -> std::io::Result<Option<Cable>> {
    let (ours, theirs) = Cable::pair()?;
    ours.set_nonblocking(true)?;
    command.stdin(std::os::fd::OwnedFd::from(theirs.try_clone()?)).stdout(std::os::fd::OwnedFd::from(theirs));
    Ok(Some(ours))
}

#[cfg(not(unix))]
fn cable(command: &mut std::process::Command) -> std::io::Result<Option<Cable>> {
    command.stdin(Stdio::null()).stdout(Stdio::null());
    Ok(None)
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

/// What the emulator takes for the port at USB: that of TinyUSB, which the S2
/// alone has, or the one in the chip. The S3 has one plug for both, and the
/// program decides.
fn console(board: &Board) -> &'static str {
    let has_tiny = || board.flash.windows(7).any(|piece| piece == b"TinyUSB");
    match board.chip.kind.called {
        "esp32s2" => "usb-cdc",
        "esp32s3" if has_tiny() => "usb-cdc",
        _ => "usb-jtag",
    }
}

/// Starts a chip. Its ports are free when we look, and another program may have
/// one a moment later: then it is tried once more with others.
pub(crate) fn run(board: &Board) -> Result<Remote, String> {
    start(board).or_else(|_| start(board))
}

fn start(board: &Board) -> Result<Remote, String> {
    let io = |error: std::io::Error| format!("esp-emu did not start: {error}");
    std::fs::create_dir_all(&board.cache).map_err(io)?;
    let scratch = Scratch::new(&board.cache)?;
    let image = scratch.0.join("flash.bin");
    std::fs::write(&image, &board.flash).map_err(io)?;
    let (bus, gdb) = (free_port().map_err(io)?, free_port().map_err(io)?);
    let mut command = tools::command(tools::ESP_EMU);
    command.args(["--chip", board.chip.kind.called, "--firmware"]).arg(&image);
    command.args(["--cosim-tcp", &format!("127.0.0.1:{bus}"), "--gdb", &gdb.to_string(), "--gdb-halt", "--console", console(board)]);
    // The program must not reach the user's network, nor a server for names.
    command.args(["--net", "user,restrict=yes,dns=192.0.2.1,net=10.0.2.0/24"]);
    command.env("ESP_EMU_DISABLE_AUTOUPDATES", "1").env("NO_COLOR", "1");
    command.current_dir(&scratch.0).stderr(Stdio::piped());
    let usb = cable(&mut command).map_err(io)?;
    ends_with_us(&mut command);
    let process = command.spawn().map_err(|error| format!("esp-emu cannot run: {error}"))?;
    let mut process = Process(process);
    let words = Arc::new(Mutex::new(String::new()));
    if let Some(told) = process.0.stderr.take() {
        let words = words.clone();
        // It ends with the emulator.
        std::thread::spawn(move || {
            for line in BufReader::new(told).split(b'\n').map_while(Result::ok) {
                let line: String = String::from_utf8_lossy(&line).trim().chars().take(300).collect();
                if !line.is_empty() {
                    *words.lock().unwrap_or_else(|held| held.into_inner()) = line;
                }
            }
        });
    }
    let end = Instant::now() + PATIENCE;
    let mut call = |port: u16| loop {
        match TcpStream::connect((Ipv4Addr::LOCALHOST, port)) {
            // While nobody listens there, a call may reach itself.
            Ok(stream) if stream.local_addr().ok() == stream.peer_addr().ok() => {}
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
    let (gdb, second, bus) = (call(gdb)?, call(bus)?, call(bus)?);
    let kind = board.chip.kind;
    let mut side = Side {
        kind,
        bus,
        second,
        usb,
        echo: Echo::default(),
        gdb,
        _scratch: scratch,
        answer: VecDeque::new(),
        now: 0,
        granted: 0,
        stopped: (0, 0),
        events: VecDeque::new(),
        transfer: None,
        open: None,
        brisk: 0,
        setup: Setup::of(kind, &[]),
        read: vec![Vec::new(); kind.looks().len()],
        looks: kind.looks(),
        steps: 0,
        stirred: true,
        claimed: None,
        driven: None,
        levels: Bits::MAX,
        selected: [None; 2],
        heard: Default::default(),
        sent: 0,
        measures: None,
        measured: 0,
        words: Vec::new(),
        trouble: String::new(),
        breaks: Vec::new(),
        watched: false,
        replies: VecDeque::new(),
        halted: false,
        fresh: false,
        hit: None,
        amid: false,
        owed: VecDeque::new(),
        owed_since: Instant::now(),
        ends: 0,
        anew: false,
    };
    let mut begin = || {
        side.order("?")?;
        side.answered()?;
        side.gdb.get_mut().write_all(b"+")?;
        side.order("QStartNoAckMode")?;
        side.answered()?;
        side.gdb.get_mut().write_all(b"+")?;
        side.register_first()?;
        // It ran on by itself until it heard of us: from its start again, so that
        // nothing is missed and each run is as the one before.
        side.reset()
    };
    begin().map_err(|error| {
        std::thread::sleep(Duration::from_millis(50));
        let said = words.lock().unwrap_or_else(|held| held.into_inner()).clone();
        format!("esp-emu did not start: {error}. It said: {said}")
    })?;
    let end = End(std::rc::Rc::new(std::cell::RefCell::new(side)));
    let link = Link {
        name: "esp-emu",
        _process: process,
        orders: Box::new(end.clone()),
        answers: Box::new(end),
        fixed: None,
        analog: Vec::new(),
        arch: if kind.is_xtensa() { crate::debug::Arch::Xtensa } else { crate::debug::Arch::RiscV },
        cores: if matches!(kind.name, "ESP32" | "ESP32-S3") { 2 } else { 1 },
        words,
    };
    Remote::new(link).map_err(io)
}

impl Side {
    /// The first claims, before the chip runs. It tells that it stands still
    /// only once it has been let go.
    fn register_first(&mut self) -> std::io::Result<()> {
        self.order("c")?;
        self.register()?;
        self.register_second()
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
        for (name, chip) in [
            ("RF_Module:ESP32-WROOM-32E", "ESP32"), ("ESP32-D0WD", "ESP32"), ("ESP32-PICO-D4", "ESP32"), ("esp32", "ESP32"), ("ESP32-S3FN8", "ESP32-S3"),
            ("ESP32-S2-SOLO", "ESP32-S2"), ("ESP32-C6-MINI-1", "ESP32-C6"),
        ] {
            assert_eq!(Chip::of(name).map(|chip| chip.name()), Some(chip), "{name}");
        }
        for name in ["ESP32-P4", "ESP32-C61", "ESP32-C2", "ESP8266", "STM32F103C8T6"] {
            assert_eq!(Chip::of(name), None, "{name}");
        }
        let chip = Chip::of("ESP32-C3").unwrap();
        let pin = |name: &str| chip.pin(name).map(|pin| pin.0);
        assert_eq!([pin("IO4"), pin("GPIO20/U0RXD"), pin("TXD"), pin("GPIO0/ADC1_CH0/XTAL_32K_P")], [Some(4), Some(20), Some(21), Some(0)]);
        assert_eq!([pin("GPIO12"), pin("IO22"), pin("3V3"), pin("EN")], [None; 4]);
        // As KiCad's symbols have them, one of them with a slip.
        for (chip, name, wanted) in [
            ("ESP32", "SENSOR_VP", Some(36)), ("ESP32", "TXD0/IO1", Some(1)), ("ESP32", "SD_CLK/GPIO6", None), ("ESP32", "GPIO24", None),
            ("ESP32", "DAC_1/GPIO2_CH8/GPIO25", Some(25)), ("ESP32", "32K_XN/GPIO33/ADC1_CH5", Some(33)), ("ESP32-S3", "U0TXD/PROG/GPIO43", Some(43)),
            ("ESP32-S3", "RXD0", Some(44)), ("ESP32-S3", "USB_D-", Some(19)), ("ESP32-S2", "IO05", Some(5)), ("ESP32-C6", "TXD0", Some(16)),
        ] {
            assert_eq!(Chip::of(chip).unwrap().pin(name).map(|pin| pin.0), wanted, "{chip} {name}");
        }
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
