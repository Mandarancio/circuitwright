//! A chip whose emulator is a program of its own: simavr for the AVRs, Renode
//! for STM32. A crash there stays there. It is asked to run until some time, and
//! answers then or as soon as its pins or its buses have something new. Of the
//! buses it tells only bytes and steps; what that is as levels is made here.

use std::collections::{BTreeMap, VecDeque};
use std::io::{Read, Write};
use std::process::Child;
use std::sync::{Arc, Mutex};

use rp2350_emu::{I2cReply, SpiFrame, UartFrame};

use crate::debug::{Arch, Inspect, Stops};
use crate::analog::Probe;
use crate::engine::{Bits, Condition, Engine, Pins, SECOND, Time};
use crate::serial::{Hearer, Sender};
use crate::talk::Talk;
use crate::wires::{Heard, I2c, I2cDevice, Part, Served, Spi, SpiDevice};

/// After as long without a word on SPI a transfer is over: 100 µs.
const PAUSE: Time = 100_000_000;
pub(crate) const UARTS: usize = 9;
pub(crate) const PARTS: usize = 3;

/// How a bus is set up, as the other side tells it. `bit` is how long one
/// takes, in trillionths of a second, and none when it is off.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Bus {
    bit: u32,
    flags: u8,
    bits: u8,
    /// What is where: of a serial port what it sends on and what it hears, of
    /// SPI MOSI, MISO and SCK, and of I2C SDA and SCL.
    pins: [u8; 3],
    /// Of SPI the pin that selects it as a device, of I2C its second address
    /// as one, or 0. The first is in `bits`.
    extra: u8,
}

impl Bus {
    fn pin(self, n: usize) -> Bits {
        1u128.checked_shl(self.pins[n].into()).unwrap_or(0)
    }

    fn hertz(self) -> u64 {
        SECOND / u64::from(self.bit.max(1))
    }

    fn sends(self) -> bool {
        self.bit > 0 && self.flags & 1 != 0
    }

    /// A word as its bits go over the wire, the first at the top, and back.
    fn ordered(self, word: u32) -> u32 {
        if self.flags & 8 != 0 { word.reverse_bits() >> (32 - u32::from(self.bits.clamp(1, 32))) } else { word }
    }

    fn hears(self) -> bool {
        self.bit > 0 && self.flags & 2 != 0
    }

    /// An SPI that is the device.
    fn is_device(self) -> bool {
        self.bit > 0 && self.flags & 16 != 0
    }

    /// An I2C that answers, to an address or with an acknowledge.
    fn answers(self) -> bool {
        self.hears()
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

const BUSES: usize = UARTS + 2 * PARTS;
const ANSWER: usize = 8 + 4 * 16 + BUSES * 12 + 4 + 3;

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

/// States of a processor, by simavr's numbers.
const SLEEPING: u8 = 3;
/// It sleeps with its interrupts off.
const DONE: u8 = 6;
const CRASHED: u8 = 7;
/// And one of ours: it has come to where a debugger wants it.
pub(crate) const HIT: u8 = 9;
/// It runs.
pub(crate) const RUNS: u8 = 1;
/// As much of the memory as is asked for and told at once.
const CHUNK: usize = 1024;

/// How one speaks to the other side, and what has to be known of it here.
pub(crate) struct Link {
    /// What runs there: `simavr`.
    pub name: &'static str,
    pub _process: Process,
    pub orders: Box<dyn Write>,
    pub answers: Box<dyn Read>,
    /// Where the buses are, in the order of the answers, if the other side does
    /// not say so.
    pub fixed: Option<[[u8; 4]; BUSES]>,
    /// The pin of each channel of the converter. Without any the other side
    /// speaks of pins.
    pub analog: Vec<Option<u8>>,
    /// Whose registers a debugger sees, and of how many cores.
    pub arch: Arch,
    pub cores: usize,
    /// The last that it has said of itself, which may be why it ended.
    pub words: Arc<Mutex<String>>,
}

impl Link {
    fn broke(&self, error: &std::io::Error) -> String {
        // What it says as it ends may come after the end itself.
        std::thread::sleep(std::time::Duration::from_millis(50));
        let words = self.words.lock().unwrap_or_else(|held| held.into_inner()).clone();
        let words = if words.is_empty() { String::new() } else { format!(". It said: {words}") };
        format!("{} broke off: {error}{words}", self.name)
    }
}

/// A chip that runs in a process of its own.
pub(crate) struct Remote {
    link: Link,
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
    /// The same where the program is the device, what it has to be told once
    /// the clock waits, whether it was called, and what it sends next.
    i2c_devices: [I2cDevice; PARTS],
    spi_devices: [SpiDevice; PARTS],
    /// Whether what it sends was looked up since it was selected.
    looked: [bool; PARTS],
    hearing: [Option<(u8, u16)>; PARTS],
    called: [bool; PARTS],
    outgoing: [VecDeque<u16>; PARTS],
    /// The pins that it has changed by answering.
    answered: Bits,
    /// What goes over I2C and SPI, and what is on its way there.
    talks: [Talk; 2 * PARTS],
    parts: [Option<Part>; PARTS],
    /// Whether the next byte on I2C is an address.
    addresses: [bool; PARTS],
    words: [u16; PARTS],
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
    /// Whether the program spoke last over USB, where an answer then goes.
    by_usb: bool,
    trouble: String,
    /// What of that has been passed on.
    passed_on: String,
    /// The line that each port is at, and what one said of a crash.
    lines: [Vec<u8>; UARTS],
    crash: Option<String>,
    has_crashed: bool,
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

impl Remote {
    /// The first order is that which it takes before it starts.
    pub fn new(link: Link) -> std::io::Result<Remote> {
        let mut new = Remote {
            link,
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
            i2c_devices: Default::default(),
            spi_devices: Default::default(),
            looked: [false; PARTS],
            hearing: [None; PARTS],
            called: [false; PARTS],
            outgoing: Default::default(),
            answered: 0,
            talks: Default::default(),
            parts: [None; PARTS],
            addresses: [false; PARTS],
            words: [0; PARTS],
            swapped: 0,
            selects: 0,
            waited: false,
            measures: None,
            probes: BTreeMap::new(),
            news: Vec::new(),
            said: Default::default(),
            typed: VecDeque::new(),
            typed_at: 0,
            by_usb: false,
            trouble: String::new(),
            passed_on: String::new(),
            lines: Default::default(),
            crash: None,
            has_crashed: false,
        };
        new.ask(b's', 0)?;
        new.shown = new.told;
        new.pins = new.look();
        Ok(new)
    }

    /// The level at each pin, as the chip reads it.
    fn level(&self) -> Bits {
        let (mask, level) = self.inputs;
        mask & level | !mask & self.told.pins.up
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
        self.link.orders.write_all(&order)?;
        let mut answer = [0u8; ANSWER];
        self.link.answers.read_exact(&mut answer)?;
        let mut rest = &answer[..];
        self.now = Time::from_le_bytes(take(&mut rest));
        let [driven, high, up, down] = std::array::from_fn(|_| Bits::from_le_bytes(take(&mut rest)));
        let mut bus = |_| {
            let [a, b, c, d, flags, bits, one, two, three, extra, ..]: [u8; 12] = take(&mut rest);
            Bus { bit: u32::from_le_bytes([a, b, c, d]), flags, bits, pins: [one, two, three], extra }
        };
        let mut buses: [Bus; BUSES] = std::array::from_fn(&mut bus);
        if let Some(fixed) = &self.link.fixed {
            buses.iter_mut().zip(fixed).for_each(|(bus, [one, two, three, extra])| (bus.pins, bus.extra) = ([*one, *two, *three], *extra));
        }
        let (uart, spi, twi) =
            (std::array::from_fn(|n| buses[n]), std::array::from_fn(|n| buses[UARTS + n]), std::array::from_fn(|n| buses[UARTS + PARTS + n]));
        let pc = u32::from_le_bytes(take(&mut rest));
        let [state, count, length] = take(&mut rest);
        self.told = Told { pins: Pins { driven, high, up, down }, uart, spi, twi, pc, state };
        let mut words = vec![0; 8 * usize::from(count)];
        self.link.answers.read_exact(&mut words)?;
        let mut trouble = vec![0; usize::from(length)];
        self.link.answers.read_exact(&mut trouble)?;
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

    /// Asks for what only a debugger wants to know: `what` with a number, and
    /// bytes for it.
    fn ask_inside(&mut self, what: u8, number: u64, bytes: &[u8]) -> Result<Vec<u8>, String> {
        let mut order = vec![what];
        order.extend(number.to_le_bytes());
        order.extend([0; 16]);
        order.push(bytes.len().div_ceil(8) as u8);
        order.extend(bytes);
        // In whole words, as all orders have them.
        order.extend(std::iter::repeat_n(0, bytes.len().next_multiple_of(8) - bytes.len()));
        let mut told = || {
            self.link.orders.write_all(&order)?;
            let mut length = [0; 4];
            self.link.answers.read_exact(&mut length)?;
            let mut answer = vec![0; u32::from_le_bytes(length) as usize];
            self.link.answers.read_exact(&mut answer)?;
            Ok(answer)
        };
        told().map_err(|error: std::io::Error| self.link.broke(&error))
    }

    fn uart(&self, n: usize) -> (UartFrame, Time) {
        let bus = self.told.uart[n];
        let even = (bus.flags & 4 != 0).then_some(bus.flags & 8 == 0);
        let frame = UartFrame { data: bus.bits.min(8), even, stops: 1 + (bus.flags >> 4 & 1) };
        (frame, bus.bit.into())
    }

    fn hears(&self, n: usize) -> bool {
        self.told.uart[n].hears()
    }

    fn spi_frame(&self, n: usize) -> Option<SpiFrame> {
        let bus = self.told.spi[n];
        let is = |flag: u8| bus.flags & flag != 0;
        (bus.bit > 0).then(|| SpiFrame { bits: bus.bits, rests_high: is(2), second_edge: is(4), hz: bus.hertz() })
    }

    /// Takes what the program has for its buses, from now on.
    fn take(&mut self, word: Word) {
        let n = usize::from(word.unit);
        match word.what {
            b'U' => {
                let byte = word.value as u8;
                self.said[n].push(byte);
                self.by_usb = n == usize::from(crate::esp::USB) && self.link.name == "esp-emu";
                if self.told.uart[n].pin(0) & self.wired != 0 {
                    let (frame, bit) = self.uart(n);
                    self.ports[n].0.send(byte, frame, bit, self.now);
                }
            }
            b'X' => {
                if let Some(frame) = self.spi_frame(n) {
                    self.words[n] = word.value;
                    self.spi[n].begin(self.told.spi[n].ordered(word.value.into()), frame, self.now);
                }
            }
            b'T' => {
                let part = match word.more as u8 {
                    b'K' => return self.i2c[n].acknowledge(word.value != 0),
                    b'S' => Part::Start,
                    b'W' => Part::Send(word.value as u8),
                    b'R' => Part::Read { acknowledge: word.value != 0 },
                    b'L' => Part::Listen,
                    b'A' => Part::Answer { acknowledge: word.value != 0 },
                    b'P' => Part::Stop,
                    // It is off, and lets go.
                    _ => {
                        (self.i2c[n], self.parts[n]) = (I2c::default(), None);
                        self.i2c_devices[n].let_go();
                        self.talks[n].end();
                        return;
                    }
                };
                self.parts[n] = Some(part);
                let hertz = self.told.twi[n].hertz();
                self.i2c[n].part(part, hertz, self.now);
            }
            // As a device it has done with what it was told, and has a byte for
            // a read; or it takes no more part.
            b'D' if word.more as u8 == b'G' => {
                let device = &mut self.i2c_devices[n];
                if device.waits {
                    if device.sends() {
                        self.talks[n].byte(word.value as u8);
                    }
                    device.go(word.value as u8);
                }
            }
            b'D' => self.i2c_devices[n].let_go(),
            // What it sends next as a device on SPI, instead of what it had.
            b'Y' => {
                if word.more != 0 {
                    self.outgoing[n].clear();
                }
                self.outgoing[n].push_back(word.value);
            }
            b'A' => self.measures = Some((self.now, word.value, (n == 1).then_some(word.more as u8))),
            // Its program or its watchdog has reset it.
            b'Z' => self.clear(),
            _ => {}
        }
    }

    fn clear(&mut self) {
        (self.ports, self.i2c, self.spi) = Default::default();
        (self.i2c_devices, self.spi_devices, self.hearing, self.called, self.outgoing) = Default::default();
        self.parts = [None; PARTS];
        self.measures = None;
        self.waited = false;
        self.news.clear();
        self.talks.iter_mut().for_each(Talk::end);
    }

    /// The pins as they are seen from outside.
    fn look(&self) -> Pins {
        let mut pins = self.shown.pins;
        for (n, bus) in self.shown.uart.iter().enumerate() {
            if bus.sends() {
                let of = bus.pin(0);
                pins.driven |= of;
                pins.high = if self.ports[n].0.low { pins.high & !of } else { pins.high | of };
                pins.up &= !of;
            }
            if bus.hears() {
                pins.driven &= !bus.pin(1);
            }
        }
        for n in 0..PARTS {
            if self.shown.spi[n].bit > 0 {
                let [out, back, clock] = [0, 1, 2].map(|line| self.shown.spi[n].pin(line));
                if self.shown.spi[n].is_device() {
                    let device = &self.spi_devices[n];
                    pins.driven &= !(out | clock | if device.is_selected() { 0 } else { back });
                    pins.high = if device.out { pins.high | back } else { pins.high & !back };
                    continue;
                }
                // Its program says by the direction of a pin whether it is
                // used at all.
                let level = if self.spi[n].is_busy() { self.spi[n].clock } else { self.shown.spi[n].flags & 2 != 0 };
                for (of, high) in [(out, self.spi[n].out), (clock, level)] {
                    pins.high = if high { pins.high | of & pins.driven } else { pins.high & !of };
                }
                pins.driven &= !back;
            }
        }
        for n in 0..PARTS {
            if self.shown.twi[n].bit > 0 {
                let [data, clock] = [0, 1].map(|line| self.shown.twi[n].pin(line));
                let (leads, serves) = (&self.i2c[n], &self.i2c_devices[n]);
                for (of, low) in [(data, leads.data_low || serves.data_low), (clock, leads.clock_low || serves.clock_low)] {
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
        // Where it is the device itself, another selects.
        let spi = self.told.spi;
        let mut leads = self.talks[PARTS..].iter_mut().zip(spi).filter(|(_, bus)| !bus.is_device()).map(|(talk, _)| talk);
        if now.high & self.selects != 0 {
            leads.for_each(Talk::end);
            self.selects = 0;
        } else if fell != 0 && leads.any(|talk| talk.goes_on()) {
            return;
        }
        if fell != 0 {
            self.selects = fell;
        }
    }

    /// Does what is due on the buses. Says whether the others are to hear of
    /// it, or to come this far, before it goes on.
    fn talk(&mut self, until: Time) -> bool {
        self.serve();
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
                    let [data, clock] = [0, 1].map(|line| self.level() & self.told.twi[n].pin(line) != 0);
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
                    let input = self.level() & self.told.spi[n].pin(1) != 0;
                    if let Some(word) = self.spi[n].step(input) {
                        let bus = self.told.spi[n];
                        let word = bus.ordered(word);
                        self.tell(b'x', n, word as u16, 0);
                        self.talks[PARTS + n].swap(self.words[n].into(), word, bus.bits.into());
                        self.swapped = at;
                    }
                }
                At::Adc => {
                    if let Some((at, plus, minus)) = self.measures.take() {
                        let volts = |channel: usize| {
                            let of = self.link.analog.get(channel).copied();
                            let bit = if self.link.analog.is_empty() { u8::try_from(channel).ok() } else { of.flatten() };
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

    /// The buses on which the program is the device: what the wires tell it.
    fn serve(&mut self) {
        for n in 0..PARTS {
            let bus = self.told.twi[n];
            if bus.bit == 0 {
                if self.i2c_devices[n].is_in_use() {
                    self.i2c_devices[n].let_go();
                }
                continue;
            }
            // What it says itself as the controller is not for it.
            if self.parts[n].is_some() || (!bus.answers() && !self.i2c_devices[n].is_in_use()) {
                continue;
            }
            let [data, clock] = [0, 1].map(|line| self.level() & bus.pin(line) != 0);
            let device = &mut self.i2c_devices[n];
            let sends = device.sends();
            let mut news = None;
            match device.level(data, clock) {
                Some(heard @ (Heard::Start | Heard::Stop)) => {
                    self.talks[n].end();
                    self.hearing[n] = None;
                    news = std::mem::take(&mut self.called[n]).then_some((b'P', u16::from(heard == Heard::Start)));
                }
                Some(Heard::Address { address, read }) => {
                    let is_ours = bus.answers() && (address == bus.bits || (address == bus.extra && address != 0));
                    device.acknowledge(is_ours);
                    if is_ours {
                        self.talks[n].begin(address, read);
                        self.hearing[n] = Some((b'C', u16::from(read) | u16::from(address) << 8));
                        self.called[n] = true;
                    }
                }
                Some(Heard::Byte(byte)) => {
                    self.talks[n].byte(byte);
                    device.acknowledge(bus.answers());
                    if bus.answers() {
                        self.hearing[n] = Some((b'B', byte.into()));
                    } else {
                        // The last that it takes.
                        self.talks[n].add("refused");
                        news = Some((b'L', byte.into()));
                    }
                }
                Some(Heard::Waits) => news = self.hearing[n].take().or(sends.then_some((b'K', 0))),
                Some(Heard::Refused) => news = Some((b'N', 0)),
                None => {}
            }
            if let Some((what, value)) = news {
                self.tell(b'd', n, value, what.into());
            }
        }
        for n in 0..PARTS {
            let bus = self.told.spi[n];
            let Some(frame) = self.spi_frame(n).filter(|_| bus.is_device()) else {
                self.outgoing[n].clear();
                continue;
            };
            let select = 1u128.checked_shl(bus.extra.into()).unwrap_or(0);
            // Its program may say so itself, or a pin that is not in the air.
            let selected = bus.flags & 32 != 0 || (self.inputs.0 & select != 0 && self.level() & select == 0);
            let [input, clock] = [0, 2].map(|line| self.level() & bus.pin(line) != 0);
            let was_selected = self.spi_devices[n].is_selected();
            self.looked[n] &= selected;
            // When the first bit is due: with the clock, or before it.
            let is_due = selected && (!frame.second_edge || clock != frame.rests_high);
            if is_due && !self.looked[n] && self.link.name == "esp-emu" {
                // We are not told what the program has ready, but can look.
                self.looked[n] = true;
                let ready = self.ask_inside(b'e', n as u64, &[]).unwrap_or_default();
                self.outgoing[n] = ready.into_iter().map(u16::from).collect();
            }
            let next = self.outgoing[n].front().copied().unwrap_or(0);
            match self.spi_devices[n].level(selected, clock, input, frame, bus.ordered(next.into())) {
                Served::Nothing => {}
                Served::Begins => {
                    let had = self.outgoing[n].pop_front().is_some();
                    self.words[n] = next;
                    self.tell(b'y', n, if had { 0 } else { 2 }, 0);
                }
                Served::Word(word) => {
                    let word = bus.ordered(word);
                    self.tell(b'x', n, word as u16, 0);
                    self.talks[PARTS + n].swap(word, self.words[n].into(), bus.bits.into());
                    self.swapped = self.now;
                    // With one register for both ways that is what goes next.
                    if self.link.arch == Arch::Avr {
                        self.outgoing[n] = VecDeque::from([word as u16]);
                    }
                }
            }
            if was_selected && !selected {
                self.tell(b'y', n, 1, 0);
                self.talks[PARTS + n].end();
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
            (Part::Read { .. } | Part::Listen, I2cReply::Byte(byte)) => talk.byte(byte),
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

/// A program of ours, which ends when this does.
pub(crate) struct Process(pub Child);

impl Drop for Process {
    fn drop(&mut self) {
        // It may have ended by itself.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Inspect for Remote {
    fn arch(&self) -> Arch {
        self.link.arch
    }

    fn cores(&self) -> usize {
        self.link.cores
    }

    fn is_ready(&mut self) -> bool {
        self.link.name != "esp-emu" || self.ask_inside(b'h', 0, &[]).is_ok_and(|ready| ready == [1])
    }

    fn register(&mut self, core: usize, number: usize) -> Result<Vec<u8>, String> {
        let value = self.ask_inside(b'p', core as u64 | (number as u64) << 32, &[])?;
        if value.is_empty() { Err("there is no such register".into()) } else { Ok(value) }
    }

    fn set_register(&mut self, core: usize, number: usize, value: &[u8]) -> Result<(), String> {
        // How long it is goes along, for an order is made of whole words.
        let about = core as u64 | (value.len() as u64) << 16 | (number as u64) << 32;
        self.ask_inside(b'q', about, value).map(drop)
    }

    fn registers(&mut self, core: usize) -> Result<Vec<u8>, String> {
        let all = self.ask_inside(b'G', core as u64, &[])?;
        let wanted: usize = self.link.arch.registers().iter().sum();
        if all.len() == wanted || wanted == 0 && !all.is_empty() { Ok(all) } else { Err("these are not all registers".into()) }
    }

    fn set_registers(&mut self, core: usize, all: &[u8]) -> Result<(), String> {
        self.ask_inside(b'P', core as u64, all).map(drop)
    }

    fn read(&mut self, at: u32, length: usize) -> Result<Vec<u8>, String> {
        let mut found = Vec::new();
        while found.len() < length {
            let more = (length - found.len()).min(CHUNK);
            let part = self.ask_inside(b'm', (u64::from(at) + found.len() as u64) | (more as u64) << 32, &[])?;
            found.extend(&part);
            if part.len() < more {
                break;
            }
        }
        Ok(found)
    }

    fn write(&mut self, at: u32, bytes: &[u8]) -> Result<(), String> {
        for (part, at) in bytes.chunks(CHUNK).zip((u64::from(at)..).step_by(CHUNK)) {
            self.ask_inside(b'M', at | (part.len() as u64) << 32, part)?;
        }
        Ok(())
    }

    fn stops(&mut self, stops: &Stops) -> Result<(), String> {
        if self.told.state == HIT {
            self.told.state = RUNS;
        }
        // As many as an order holds.
        let at: Vec<u8> = stops.at.iter().take(500).flat_map(|at| at.to_le_bytes()).collect();
        let mut number = (at.len() / 4) as u64 | u64::from(stops.step.is_some()) << 32;
        if self.link.cores > 1 {
            number |= (stops.step.unwrap_or(0) as u64) << 40 | u64::from(stops.alone) << 48;
        }
        self.ask_inside(b'b', number, &at).map(drop)
    }

    fn hit(&self) -> Option<usize> {
        let core = if self.link.cores > 1 { self.told.pc as usize } else { 0 };
        (self.told.state == HIT).then_some(core)
    }
}

/// What ESP-IDF prints at a crash, before it starts the program again. The last
/// comes with any of them.
const CRASHES: [&str; 5] = ["Guru Meditation Error", "abort() was called", "assert failed:", "***ERROR***", "Rebooting..."];

impl Remote {
    /// Reads what the program says for the words of a crash, of which the first
    /// is told and not each time that it comes again.
    fn look_for_crash(&mut self) {
        for (line, bytes) in self.lines.iter_mut().zip(&self.said) {
            for byte in bytes {
                if *byte != b'\n' {
                    if line.len() < 300 {
                        line.push(*byte);
                    }
                    continue;
                }
                let text = String::from_utf8_lossy(&std::mem::take(line)).into_owned();
                let from = CRASHES.iter().find_map(|words| text.find(words)).filter(|_| !self.has_crashed);
                if let Some(from) = from {
                    self.has_crashed = true;
                    self.crash = Some(text[from..].trim().to_string());
                }
            }
        }
    }
}

impl Engine for Remote {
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
        (self.lines, self.crash, self.has_crashed) = Default::default();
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
            if self.talk(until) || self.now >= until || self.told.state == HIT {
                return Ok(());
            }
            let to = self.news_at().map_or(until, |at| at.min(until)).max(self.now + 1);
            self.ask(b'r', to).map_err(|error| self.link.broke(&error))?;
        }
    }

    fn pins(&self) -> Pins {
        self.pins
    }

    fn set_inputs(&mut self, at: Time, mask_: Bits, level: Bits) {
        self.inputs = (mask_, level);
        for n in 0..UARTS {
            // A wire that nothing holds is at rest.
            let of = self.told.uart[n].pin(1) & mask_;
            if of != 0 && self.hears(n) {
                let (frame, bit) = self.uart(n);
                self.ports[n].1.level(level & of != 0, at, frame, bit);
            }
        }
        // As a device it answers at this time, and not when its clock is.
        let mut mine = 0;
        for n in 0..PARTS {
            let (twi, spi) = (self.told.twi[n], self.told.spi[n]);
            mine |= if twi.answers() || self.i2c_devices[n].is_in_use() { twi.pin(0) | twi.pin(1) } else { 0 };
            mine |= if spi.is_device() { spi.pin(1) } else { 0 };
        }
        if mine & self.wired != 0 {
            self.serve();
            let pins = self.pins.with(mine, self.look());
            if pins != self.pins {
                self.pins = pins;
                self.answered |= mine;
            }
        }
    }

    fn answered(&mut self) -> Bits {
        std::mem::take(&mut self.answered)
    }

    fn wire(&mut self, pins: Bits) {
        self.wired = pins;
    }

    fn probe(&mut self, gpio: u8, probe: Probe, _: f64) {
        self.probes.insert(gpio, probe);
    }

    fn sets_up(&self) -> Time {
        // An ESP32 reads its program out of the flash first.
        if self.link.name == "esp-emu" { SECOND / 5 } else { SECOND / 50 }
    }

    fn passed(&mut self) -> String {
        if self.now > self.swapped + PAUSE {
            self.talks[PARTS..].iter_mut().for_each(Talk::end);
        }
        self.talks.iter_mut().map(Talk::take).collect()
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        if self.link.name == "esp-emu" {
            self.look_for_crash();
        }
        let said = self.said.iter_mut().enumerate().filter(|(_, bytes)| !bytes.is_empty());
        said.map(|(n, bytes)| (n as u8, std::mem::take(bytes))).collect()
    }

    fn send(&mut self, bytes: &[u8]) {
        if self.by_usb {
            return bytes.iter().for_each(|byte| self.tell(b'u', crate::esp::USB.into(), (*byte).into(), 0));
        }
        if self.typed.is_empty() {
            self.typed_at = self.typed_at.max(self.now);
        }
        self.typed.extend(bytes);
    }

    fn inspect(&mut self) -> Option<&mut dyn Inspect> {
        Some(self)
    }

    fn crashed(&mut self) -> Option<String> {
        self.crash.take()
    }

    fn missing(&mut self) -> Option<String> {
        let is_new = self.link.name == "esp-emu" && self.trouble != self.passed_on;
        is_new.then(|| self.passed_on.clone_from(&self.trouble)).map(|()| self.trouble.clone()).filter(|what| !what.is_empty())
    }

    fn condition(&self) -> Condition {
        match self.told.state {
            SLEEPING | DONE => Condition::Asleep,
            CRASHED => {
                let why = if self.trouble.is_empty() { "the processor has stopped" } else { self.trouble.trim_start_matches("CORE: ") };
                let at = if why.contains(", at ") || self.link.name != "simavr" { String::new() } else { format!(", at {:#06x}", self.told.pc) };
                Condition::Stopped(format!("{why}{at}"))
            }
            _ => Condition::Running,
        }
    }
}
