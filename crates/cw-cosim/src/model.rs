//! Models of chips that answer on a bus: sensors, converters, memories. A
//! model is a file that says what is in the registers; how it works inside is
//! not known. It watches its pins and answers on the same edge, whoever is at
//! the other end.

use std::collections::BTreeMap;
use std::path::Path;

use rhai::{Array, Dynamic};
use serde::Deserialize;

use crate::analog::Probe;
use crate::engine::{Bits, Condition, Engine, Pins, Time};
use crate::script::{Formula, Script};
use crate::talk::Talk;

/// A model as its file has it.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    /// What it is, in a line.
    #[serde(default)]
    pub about: String,
    /// Where that is from.
    #[serde(default)]
    pub source: String,
    pub i2c: Option<I2cBus>,
    pub spi: Option<SpiBus>,
    /// What it measures, by name.
    #[serde(default, rename = "input")]
    pub inputs: BTreeMap<String, Input>,
    #[serde(default, rename = "register")]
    registers: BTreeMap<String, Register>,
    /// Functions in Rhai for what registers cannot say.
    #[serde(default)]
    script: String,
}

/// Something that a model measures: a slider in the window.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    #[serde(default)]
    pub unit: String,
    pub range: [f64; 2],
    pub start: f64,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct I2cBus {
    pub address: u8,
    #[serde(default = "sda")]
    pub sda: String,
    #[serde(default = "scl")]
    pub scl: String,
}

fn sda() -> String {
    "SDA".into()
}

fn scl() -> String {
    "SCL".into()
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpiBus {
    pub select: String,
    pub clock: String,
    /// The pin that hears, which a chip that is only read does not have.
    #[serde(rename = "in")]
    pub input: Option<String>,
    #[serde(rename = "out")]
    pub output: Option<String>,
    #[serde(default)]
    pub mode: u8,
    /// The bit of the first byte that says that a register is read.
    #[serde(default = "read_bit")]
    pub read_bit: u8,
    /// Bits of the first byte that are not of the register's number.
    #[serde(default)]
    pub other_bits: u8,
    /// For a chip without registers: what it shifts out when it is selected,
    /// and how many bits of it.
    pub reply: Option<String>,
    pub bits: Option<u32>,
}

fn read_bit() -> u8 {
    0x80
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Register {
    #[serde(default)]
    #[allow(dead_code)]
    about: String,
    #[serde(default = "eight")]
    bits: u32,
    /// What it has when it is read.
    read: Option<String>,
    /// What it has at the start.
    #[serde(default)]
    start: i64,
    /// The firmware can write it.
    #[serde(default)]
    write: bool,
    /// The lowest byte goes first.
    #[serde(default)]
    low_first: bool,
}

fn eight() -> u32 {
    8
}

/// The number of a register, as `0x1F` or `31`.
fn number(text: &str) -> Option<u8> {
    match text.strip_prefix("0x").or(text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

impl Model {
    pub fn read(file: &Path) -> Result<Model, String> {
        let text = std::fs::read_to_string(file).map_err(|error| format!("{}: {error}", file.display()))?;
        Model::parse(&text).map_err(|why| format!("{}: {why}", file.display()))
    }

    /// Reads a model and checks that it can run.
    pub fn parse(text: &str) -> Result<Model, String> {
        let model: Model = toml::from_str(text).map_err(|error| error.to_string().trim_end().to_string())?;
        if model.i2c.is_some() == model.spi.is_some() {
            return Err("a model has either [i2c] or [spi]".into());
        }
        if let Some(i2c) = model.i2c.as_ref().filter(|i2c| i2c.address > 0x7F) {
            return Err(format!("the address {:#04x} has more than 7 bits: is it the one with the bit for reading?", i2c.address));
        }
        if let Some(spi) = &model.spi {
            if spi.mode > 3 {
                return Err(format!("there is no SPI mode {}, only 0 to 3", spi.mode));
            }
            match (&spi.reply, spi.bits) {
                (Some(_), Some(1..=64)) | (None, None) => {}
                (Some(_), _) => return Err("a reply needs its `bits`, 1 to 64".into()),
                _ => return Err("`bits` goes with a `reply`".into()),
            }
        }
        for (name, input) in &model.inputs {
            let [low, high] = input.range;
            if !(low < high && (low..=high).contains(&input.start)) {
                return Err(format!("the start of `{name}` is not within its range"));
            }
        }
        for (name, register) in &model.registers {
            if number(name).is_none() {
                return Err(format!("`{name}` is no number of a register, 0x00 to 0xff"));
            }
            if ![8, 16, 24, 32].contains(&register.bits) {
                return Err(format!("the register {name} has {} bits; it can have 8, 16, 24 or 32", register.bits));
            }
        }
        // Each formula once, with what it finds at the start.
        let chip = Chip::new(model.clone())?;
        for number in chip.registers.keys() {
            chip.value(*number).map_err(|why| format!("the register {number:#04x}: {why}"))?;
        }
        if let Some(reply) = &chip.reply {
            chip.script.evaluate(reply).map_err(|why| format!("the reply: {why}"))?;
        }
        Ok(model)
    }

    /// The pins that it needs, by their names, as its engine numbers them. An
    /// empty name is one that it does without.
    pub fn pins(&self) -> Vec<&str> {
        let mut pins = self.bus_pins();
        for pin in self.measured() {
            if !pins.contains(&pin) {
                pins.push(pin);
            }
        }
        pins
    }

    /// The pins whose voltage its formulas ask for, as `volts("AIN0")`.
    fn measured(&self) -> Vec<&str> {
        let formulas = self.registers.values().filter_map(|register| register.read.as_deref());
        let formulas = formulas.chain(self.spi.as_ref().and_then(|spi| spi.reply.as_deref()));
        let formulas = formulas.chain([self.script.as_str()]);
        let names = formulas.flat_map(|formula| formula.split("volts(").skip(1));
        names.filter_map(|rest| rest.trim_start().strip_prefix('"')?.split_once('"').map(|(name, _)| name)).collect()
    }

    fn bus_pins(&self) -> Vec<&str> {
        match (&self.i2c, &self.spi) {
            (Some(i2c), _) => vec![&i2c.sda, &i2c.scl],
            (_, Some(spi)) => {
                vec![&spi.select, &spi.clock, spi.input.as_deref().unwrap_or(""), spi.output.as_deref().unwrap_or("")]
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn start(&self) -> Result<Answers, String> {
        let bus = match &self.spi {
            Some(spi) => Bus::Spi(SpiSide { mode: spi.mode, ..SpiSide::default() }),
            None => Bus::I2c(I2cSide::default()),
        };
        Ok(Answers { chip: Chip::new(self.clone())?, bus, now: 0, inputs: u64::MAX })
    }
}

/// What the registers have, whatever the bus.
struct Chip {
    talk: Talk,
    model: Model,
    script: Script,
    registers: BTreeMap<u8, (Register, Option<Formula>)>,
    reply: Option<Formula>,
    /// The script hears the bytes, or bits, and no registers do.
    is_told: bool,
    /// What the script has heard, and what it gives, in this transfer.
    heard: Vec<u8>,
    gives: Option<std::vec::IntoIter<u8>>,
    /// Each number is a whole register: reading goes on in the same one.
    whole: bool,
    /// The register that is read or written, the byte of it, and what it had
    /// when the first byte was read.
    at: u8,
    byte: u32,
    held: u64,
}

impl Chip {
    fn new(model: Model) -> Result<Chip, String> {
        let inputs = model.inputs.iter().map(|(name, input)| (name.clone(), input.start)).collect();
        let script = Script::new(&model.script, inputs, model.spi.is_some())?;
        let is_told = ["write", "read", "bit", "byte"].iter().any(|hook| script.has(hook));
        let reply = model.spi.as_ref().and_then(|spi| spi.reply.as_ref());
        if is_told && !(model.registers.is_empty() && reply.is_none()) {
            return Err("the script hears all that goes over the bus: there can be no registers and no `reply` beside it, or else use `written`".into());
        }
        let reply = reply.map(|text| script.formula(text)).transpose()?;
        let mut registers = BTreeMap::new();
        for (name, register) in &model.registers {
            let number = number(name).unwrap_or(0);
            let read = register.read.as_deref().map(|text| script.formula(text)).transpose()?;
            script.world.registers.borrow_mut().insert(number, register.start);
            registers.insert(number, (register.clone(), read));
        }
        let _ = script.call("start", ())?;
        let whole = !registers.is_empty() && registers.values().all(|(register, _)| register.bits > 8);
        let talk = Talk::default();
        Ok(Chip { talk, model, script, registers, reply, is_told, heard: Vec::new(), gives: None, whole, at: 0, byte: 0, held: 0 })
    }

    /// What a register has now.
    fn value(&self, number: u8) -> Result<i64, String> {
        match self.registers.get(&number) {
            Some((_, Some(formula))) => self.script.evaluate(formula),
            _ => Ok(self.script.world.registers.borrow().get(&number).copied().unwrap_or(0xFF)),
        }
    }

    /// The bytes of a register.
    fn size(&self, number: u8) -> u32 {
        self.registers.get(&number).map_or(1, |(register, _)| register.bits / 8)
    }

    fn point(&mut self, number: u8) {
        // In the middle of a register of several bytes.
        let inside = (1..4).find_map(|back| {
            let first = number.checked_sub(back)?;
            (!self.whole && !self.registers.contains_key(&number) && u32::from(back) < self.size(first)).then_some((first, back))
        });
        (self.at, self.byte) = inside.map_or((number, 0), |(first, back)| (first, back.into()));
        self.hold();
    }

    /// Keeps what the register has, for its bytes to be of one moment.
    fn hold(&mut self) {
        // It has been tried with the values at the start; what fails later,
        // such as a division by zero, gives nothing.
        self.held = self.value(self.at).unwrap_or(0) as u64;
    }

    fn shift(&self) -> u32 {
        let size = self.size(self.at);
        let low_first = self.registers.get(&self.at).is_some_and(|(register, _)| register.low_first);
        8 * if low_first { self.byte } else { size - 1 - self.byte.min(size - 1) }
    }

    fn go_on(&mut self) {
        self.byte += 1;
        if self.byte >= self.size(self.at) {
            self.byte = 0;
            if !self.whole {
                self.at = self.at.wrapping_add(self.size(self.at) as u8);
            }
        }
    }

    /// The next byte for the bus.
    fn give(&mut self) -> u8 {
        if self.is_told {
            return self.gives.get_or_insert_with(|| self.script.read().into_iter()).next().unwrap_or(0xFF);
        }
        if self.byte == 0 {
            self.hold();
        }
        let byte = (self.held >> self.shift()) as u8;
        self.go_on();
        byte
    }

    /// A byte from the bus.
    fn take(&mut self, byte: u8) {
        if self.registers.get(&self.at).is_some_and(|(register, _)| register.write) {
            let shift = self.shift();
            let value = {
                let mut stored = self.script.world.registers.borrow_mut();
                let value = stored.entry(self.at).or_default();
                *value = *value & !(0xFF << shift) | i64::from(byte) << shift;
                *value
            };
            if self.byte + 1 == self.size(self.at) {
                self.script.on("written", (i64::from(self.at), value));
            }
        }
        self.go_on();
    }

    /// A transfer is over, or the next one begins.
    fn end(&mut self) {
        self.talk.end();
        self.gives = None;
        let heard = std::mem::take(&mut self.heard);
        if !heard.is_empty() {
            let bytes: Array = heard.into_iter().map(|byte| Dynamic::from_int(byte.into())).collect();
            self.script.on("write", (bytes,));
        }
    }
}

/// A model as it runs.
pub(crate) struct Answers {
    chip: Chip,
    bus: Bus,
    now: Time,
    /// The levels at its pins; one that nothing holds counts as high.
    inputs: u64,
}

enum Bus {
    I2c(I2cSide),
    Spi(SpiSide),
}

#[derive(Default, PartialEq)]
enum Turn {
    /// The transfer is not for it, or there is none.
    #[default]
    Out,
    Address,
    /// It hears bytes; the first is the register.
    Hears { first: bool },
    Speaks,
}

/// The device's side of I2C: pin 0 is the data, pin 1 the clock.
#[derive(Default)]
struct I2cSide {
    turn: Turn,
    /// The rises of the clock within this byte.
    clocks: u8,
    byte: u8,
    pulls: bool,
}

impl I2cSide {
    fn change(&mut self, chip: &mut Chip, before: (bool, bool), now: (bool, bool)) {
        let ((data_before, clock_before), (data, clock)) = (before, now);
        if clock && clock_before && data != data_before {
            // A start or a stop.
            chip.end();
            (self.turn, self.clocks, self.pulls) = (if data { Turn::Out } else { Turn::Address }, 0, false);
        } else if clock && !clock_before && self.turn != Turn::Out {
            self.clocks += 1;
            match self.clocks {
                1..=8 if self.turn != Turn::Speaks => self.byte = self.byte << 1 | u8::from(data),
                9 if self.turn == Turn::Speaks => {
                    chip.talk.byte(self.byte);
                    // Not acknowledged: that was the last.
                    if data {
                        self.turn = Turn::Out;
                    }
                }
                _ => {}
            }
        } else if !clock && clock_before && self.turn != Turn::Out {
            match self.clocks {
                8 => self.pulls = self.heard(chip),
                9 => {
                    (self.clocks, self.pulls) = (0, false);
                    if self.turn == Turn::Address {
                        let first = Turn::Hears { first: true };
                        self.turn = if self.byte & 1 == 1 { Turn::Speaks } else { first };
                    }
                    if self.turn == Turn::Speaks {
                        self.byte = chip.give();
                        self.pulls = self.byte & 0x80 == 0;
                    }
                }
                1..=7 if self.turn == Turn::Speaks => self.pulls = self.byte << self.clocks & 0x80 == 0,
                _ => {}
            }
        }
    }

    /// A byte is through. Says whether to acknowledge it.
    fn heard(&mut self, chip: &mut Chip) -> bool {
        match self.turn {
            Turn::Address => {
                let is_mine = chip.model.i2c.as_ref().is_some_and(|i2c| i2c.address == self.byte >> 1);
                let reads = self.byte & 1 == 1;
                if is_mine && chip.script.ready(reads) {
                    chip.talk.begin(self.byte >> 1, reads);
                    return true;
                }
                if is_mine {
                    chip.talk.begin(self.byte >> 1, reads);
                    chip.talk.add("no answer");
                }
                self.turn = Turn::Out;
                false
            }
            Turn::Hears { .. } if chip.is_told => {
                chip.talk.byte(self.byte);
                chip.heard.push(self.byte);
                true
            }
            Turn::Hears { first: true } => {
                chip.talk.byte(self.byte);
                chip.point(self.byte);
                self.turn = Turn::Hears { first: false };
                true
            }
            Turn::Hears { first: false } => {
                chip.talk.byte(self.byte);
                chip.take(self.byte);
                true
            }
            Turn::Speaks | Turn::Out => false,
        }
    }
}

/// The device's side of SPI: pin 0 selects, pin 1 is the clock, pin 2 hears
/// and pin 3 speaks.
#[derive(Default)]
struct SpiSide {
    mode: u8,
    /// How many bits it has heard since it was selected.
    bits: u32,
    byte: u8,
    /// What it has said meanwhile.
    given: u8,
    /// The bits to come, the next one first, and how many.
    ready: u64,
    left: u32,
    reads: bool,
    out: bool,
}

impl SpiSide {
    fn change(&mut self, chip: &mut Chip, before: u64, now: u64) {
        let (selected, was_selected) = (now & 1 == 0, before & 1 == 0);
        let second = self.mode & 1 == 1;
        if !selected {
            if was_selected && !self.bits.is_multiple_of(8) {
                let bits = self.bits % 8;
                let some = |byte: u8| u32::from(byte) & ((1 << bits) - 1);
                chip.talk.swap(some(self.byte), some(self.given), bits);
            }
            if was_selected {
                chip.end();
                chip.script.on("deselect", ());
            }
            return;
        }
        if !was_selected {
            chip.script.world.sends.borrow_mut().clear();
            chip.script.on("select", ());
            (self.bits, self.byte, self.left, self.reads, self.out) = (0, 0, 0, false, false);
            if let Some(reply) = &chip.reply {
                let bits = chip.model.spi.as_ref().and_then(|spi| spi.bits).unwrap_or(64);
                (self.ready, self.left) = ((chip.script.evaluate(reply).unwrap_or(0) as u64) << (64 - bits), bits);
            }
            if !second {
                self.speak(chip);
            }
            return;
        }
        let (clock, was) = (now & 2 != 0, before & 2 != 0);
        if clock == was {
            return;
        }
        // The edge away from the level at rest comes first.
        let is_first = clock != (self.mode & 2 != 0);
        if is_first == second {
            self.speak(chip);
            return;
        }
        self.byte = self.byte << 1 | u8::from(now & 4 != 0);
        self.given = self.given << 1 | u8::from(self.out);
        self.bits += 1;
        chip.script.on("bit", (i64::from(self.byte & 1),));
        if self.bits.is_multiple_of(8) {
            chip.talk.swap(self.byte.into(), self.given.into(), 8);
            chip.script.on("byte", (i64::from(self.byte),));
        }
        if !self.bits.is_multiple_of(8) || chip.reply.is_some() || chip.is_told {
            return;
        }
        if self.bits == 8 {
            let (read_bit, other) = chip.model.spi.as_ref().map_or((0x80, 0), |spi| (spi.read_bit, spi.other_bits));
            self.reads = self.byte & read_bit != 0;
            chip.point(self.byte & !read_bit & !other);
        } else if !self.reads {
            chip.take(self.byte);
        }
        if self.reads {
            (self.ready, self.left) = (u64::from(chip.give()) << 56, 8);
        }
    }

    fn speak(&mut self, chip: &Chip) {
        if chip.is_told {
            self.out = chip.script.world.sends.borrow_mut().pop_front().unwrap_or(false);
            return;
        }
        self.out = self.left > 0 && self.ready >> 63 == 1;
        self.ready <<= 1;
        self.left = self.left.saturating_sub(1);
    }
}

impl Engine for Answers {
    fn now(&self) -> Time {
        self.now
    }

    fn reset(&mut self) {}

    fn skip(&mut self, until: Time) {
        self.now = self.now.max(until);
    }

    fn run(&mut self, until: Time) -> Result<(), String> {
        self.skip(until);
        Ok(())
    }

    fn pins(&self) -> Pins {
        match &self.bus {
            Bus::I2c(side) => Pins { driven: side.pulls.into(), ..Pins::default() },
            Bus::Spi(side) if self.inputs & 1 == 0 => Pins { driven: 8, high: Bits::from(side.out) << 3, ..Pins::default() },
            Bus::Spi(_) => Pins::default(),
        }
    }

    fn probe(&mut self, gpio: u8, probe: Probe, _: f64) {
        if let Some(pin) = self.chip.model.pins().get(usize::from(gpio)) {
            self.chip.script.world.probes.borrow_mut().insert(pin.to_string(), probe);
        }
    }

    fn set_inputs(&mut self, at: Time, mask: Bits, level: Bits) {
        self.chip.script.world.time.set(at);
        // It has few pins.
        let now = (!mask | level) as u64;
        let before = std::mem::replace(&mut self.inputs, now);
        let is = |of: u64| (of & 1 != 0, of & 2 != 0);
        match &mut self.bus {
            Bus::I2c(side) => side.change(&mut self.chip, is(before), is(now)),
            Bus::Spi(side) => side.change(&mut self.chip, before, now),
        }
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        Vec::new()
    }

    fn send(&mut self, _: &[u8]) {}

    fn condition(&self) -> Condition {
        self.chip.script.wrong().map_or(Condition::Running, Condition::Stopped)
    }

    fn passed(&mut self) -> String {
        self.chip.talk.take()
    }

    fn reacts(&self) -> bool {
        true
    }

    fn feel(&mut self, input: &str, value: f64) -> bool {
        let Some(known) = self.chip.model.inputs.get(input) else { return false };
        let [low, high] = known.range;
        self.chip.script.world.inputs.borrow_mut().insert(input.into(), value.clamp(low, high));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TMP: &str = r#"
about = "A temperature sensor"
[i2c]
address = 0x48
[input.temperature]
unit = "C"
range = [-40, 125]
start = 25
[register.0x00]
bits = 16
read = "temperature / 0.0078125"
[register.0x01]
bits = 16
write = true
start = 0x0220
"#;

    #[test]
    fn registers_have_what_the_formulas_say() {
        let mut chip = Chip::new(Model::parse(TMP).unwrap()).unwrap();
        chip.point(0);
        // 25 degrees are 3200, and it reads the same register again.
        assert_eq!([chip.give(), chip.give(), chip.give(), chip.give()], [0x0C, 0x80, 0x0C, 0x80]);
        chip.script.world.inputs.borrow_mut().insert("temperature".into(), -1.0);
        chip.point(0);
        assert_eq!([chip.give(), chip.give()], [0xFF, 0x80]);
        chip.point(1);
        assert_eq!([chip.give(), chip.give()], [2, 0x20]);
        chip.point(1);
        chip.take(0xAB);
        chip.take(0xCD);
        chip.point(1);
        assert_eq!([chip.give(), chip.give()], [0xAB, 0xCD]);
        // One that cannot be written stays.
        chip.point(0);
        chip.take(9);
        chip.point(0);
        assert_eq!(chip.give(), 0xFF);
    }

    #[test]
    fn small_registers_follow_each_other() {
        let text = "[i2c]\naddress = 0x76\n[input.p]\nrange = [0, 1e6]\nstart = 0x123456\n\
            [register.0xF7]\nbits = 24\nread = \"p\"\n[register.0xFA]\nread = \"register(0xFB) * 2\"\n\
            [register.0xFB]\nstart = 7\n[register.0x10]\nbits = 16\nlow_first = true\nstart = 0x1234\n";
        let text = text.replace("1e6", "2e6");
        let mut chip = Chip::new(Model::parse(&text).unwrap()).unwrap();
        chip.point(0xF7);
        let all: Vec<u8> = (0..6).map(|_| chip.give()).collect();
        assert_eq!(all, [0x12, 0x34, 0x56, 14, 7, 0xFF]);
        chip.point(0xF8);
        assert_eq!([chip.give(), chip.give()], [0x34, 0x56]);
        chip.point(0x10);
        assert_eq!([chip.give(), chip.give()], [0x34, 0x12]);
    }

    #[test]
    fn what_is_wrong_with_a_model_is_told() {
        let told = |text: &str| Model::parse(text).unwrap_err();
        let with = |old: &str, new: &str| told(&TMP.replace(old, new));
        assert!(told("about = \"x\"").contains("either [i2c] or [spi]"));
        assert!(with("0x48", "0x90").contains("more than 7 bits"));
        assert!(with("start = 25", "start = 250").contains("`temperature` is not within"));
        assert!(with("bits = 16", "bits = 12").contains("has 12 bits"));
        assert!(with("temperature / 0.0078125", "temprature * 2").contains("temprature"));
        assert!(with("temperature / 0.0078125", "temperature / 0").contains("0x00"), "{}", with("temperature / 0.0078125", "temperature / 0"));
        assert!(with("temperature / 0.0078125", "temperature +").contains("temperature +"));
        assert!(with("0x01]", "one]").contains("`one` is no number"));
        assert!(with("write = true", "writes = true").contains("writes"));
        // Neither files nor endless work.
        assert!(with("temperature / 0.0078125", "open(1)").contains("open"));
    }

    /// A controller that moves the pins of a model one by one.
    struct Bench {
        model: Answers,
        at: Time,
        pins: u64,
    }

    impl Bench {
        fn new(text: &str) -> Bench {
            let model = Model::parse(text).unwrap().start().unwrap();
            Bench { model, at: 0, pins: 0b11 }
        }

        fn set(&mut self, pin: u64, high: bool) {
            self.at += 1_000_000;
            self.pins = self.pins & !(1 << pin) | u64::from(high) << pin;
            // On I2C the model pulls the line too.
            let pulled = if self.model.chip.model.i2c.is_some() { self.model.pins().driven } else { 0 };
            self.model.set_inputs(self.at, Bits::MAX, Bits::from(self.pins) & !pulled);
        }

        fn wait(&mut self, ms: u64) {
            self.at += ms * crate::engine::SECOND / 1000;
        }

        /// A bit on I2C, and what was on the line.
        fn bit(&mut self, high: bool) -> bool {
            self.set(0, high);
            self.set(1, true);
            let was = high && self.model.pins().driven & 1 == 0;
            self.set(1, false);
            was
        }

        /// Starts a transfer, and says whether it was acknowledged.
        fn start(&mut self, address: u8, reads: bool) -> bool {
            self.set(0, true);
            self.set(1, true);
            self.set(0, false);
            self.set(1, false);
            self.byte(address << 1 | u8::from(reads))
        }

        fn byte(&mut self, byte: u8) -> bool {
            (0..8).rev().for_each(|bit| _ = self.bit(byte >> bit & 1 == 1));
            !self.bit(true)
        }

        fn stop(&mut self) {
            self.set(0, false);
            self.set(1, true);
            self.set(0, true);
        }

        fn write(&mut self, address: u8, bytes: &[u8]) -> bool {
            let heard = self.start(address, false) && bytes.iter().all(|byte| self.byte(*byte));
            self.stop();
            heard
        }

        fn read(&mut self, address: u8, count: usize) -> Option<Vec<u8>> {
            let mut all = self.start(address, true).then(Vec::new);
            for left in (0..count).rev() {
                if let Some(all) = &mut all {
                    all.push((0..8).fold(0, |byte, _| byte << 1 | u8::from(self.bit(true))));
                    self.bit(left == 0);
                }
            }
            self.stop();
            all
        }

        /// A transfer on SPI in mode 0.
        fn swap(&mut self, bytes: &[u8]) -> Vec<u8> {
            self.set(1, false);
            self.set(0, false);
            let mut back = Vec::new();
            for byte in bytes {
                let mut got = 0;
                for bit in (0..8).rev() {
                    self.set(2, byte >> bit & 1 == 1);
                    got = got << 1 | (self.model.pins().high >> 3 & 1) as u8;
                    self.set(1, true);
                    self.set(1, false);
                }
                back.push(got);
            }
            self.set(0, true);
            back
        }
    }

    const SHT: &str = r#"
about = "Temperature and humidity, by commands"
script = """
const TAKES = 15.0;

fn start() { this.due = -1.0; }
fn write(bytes) {
    if bytes == [0x24, 0x00] { this.due = now() + TAKES; }
}
fn ready(reading) { !reading || this.due >= 0.0 && now() >= this.due }
fn word(value) {
    let bytes = [value >> 8, value & 255];
    bytes + [crc8(bytes, 0x31, 0xFF)]
}
fn read() {
    this.due = -1.0;
    word(((temperature + 45.0) / 175.0 * 65535.0).round().to_int()) + word((humidity / 100.0 * 65535.0).to_int())
}
"""
[i2c]
address = 0x44
[input.temperature]
range = [-40, 125]
start = 25
[input.humidity]
range = [0, 100]
start = 50
"#;

    #[test]
    fn a_script_takes_commands_and_its_time() {
        let mut bench = Bench::new(SHT);
        assert_eq!(bench.read(0x44, 6), None, "nothing is asked of it yet");
        assert!(bench.write(0x44, &[0x24, 0x00]) && !bench.write(0x45, &[0x24]));
        bench.wait(10);
        assert_eq!(bench.read(0x44, 6), None, "it still measures");
        bench.wait(6);
        // 25 degrees are 0x6666, whose sum the data sheet's method gives.
        let said = bench.read(0x44, 7).unwrap();
        assert_eq!((&said[..3], &said[3..5], said[6]), (&[0x66, 0x66, 0x93][..], &[0x7F, 0xFF][..], 0xFF));
        assert_eq!(bench.read(0x44, 6), None, "each measurement is read once");
        assert!(bench.model.passed().starts_with("read 44: no answer\nwrite 44: 24 00\nread 44: no answer\nread 44: 66 66 93"));
        assert_eq!(bench.model.condition(), Condition::Running);
        // The example of the data sheet: 0xBEEF has 0x92.
        let sum = Script::new("fn sum() { crc8([0xBE, 0xEF], 0x31, 0xFF) }", BTreeMap::new(), false).unwrap();
        assert_eq!(sum.evaluate(&sum.formula("sum()").unwrap()), Ok(0x92));
    }

    #[test]
    fn a_script_is_a_memory() {
        let mut bench = Bench::new(
            r#"
script = """
fn start() { this.cells = []; this.cells.pad(4096, 0xFF); this.at = 0; this.due = 0.0; }
fn ready(reading) { now() >= this.due }
fn write(bytes) {
    this.at = (bytes[0] << 8 | bytes[1]) % 4096;
    for i in 2..bytes.len() {
        this.cells[this.at & ~31 | (this.at + i - 2) & 31] = bytes[i];
        this.due = now() + 5.0;
    }
}
fn read() { this.cells.extract(this.at) }
"""
[i2c]
address = 0x50
"#
            .replace("~31", "4064")
            .as_str(),
        );
        assert!(bench.write(0x50, &[0x01, 0x1F, 7, 8]));
        assert!(!bench.write(0x50, &[0x01, 0x1F]), "it is busy for 5 ms");
        bench.wait(5);
        assert!(bench.write(0x50, &[0x01, 0x1F]));
        assert_eq!(bench.read(0x50, 2).unwrap(), [7, 0xFF]);
        // Past the end of a page it goes on at its start.
        bench.write(0x50, &[0x01, 0x00]);
        assert_eq!(bench.read(0x50, 2).unwrap(), [8, 0xFF]);
        // One byte is no address: the script fails, which is told.
        bench.write(0x50, &[1]);
        assert!(matches!(bench.model.condition(), Condition::Stopped(why) if why.contains("`write`") && why.contains("line")));
    }

    #[test]
    fn a_script_hears_each_bit_on_spi() {
        let text = r#"
script = """
fn select() { this.bits = -1; this.channel = 0; }
fn bit(value) {
    if this.bits < 0 {
        if value == 1 { this.bits = 0; }
        return;
    }
    this.bits += 1;
    this.channel = this.channel << 1 | value;
    if this.bits == 4 {
        let volts = switch this.channel & 7 { 0 => volts("CH0"), 5 => level, _ => 0.0 };
        // The time of the sample and the null bit come first.
        send((volts / 4.096 * 4096.0).to_int(), 14);
    }
}
"""
[spi]
select = "CS"
clock = "CLK"
in = "DIN"
out = "DOUT"
[input.level]
range = [0, 4]
start = 3.0
"#;
        let mut bench = Bench::new(text);
        assert_eq!(bench.model.chip.model.pins(), ["CS", "CLK", "DIN", "DOUT", "CH0"]);
        // As its data sheet has it with three bytes.
        assert_eq!(bench.swap(&[0x06, 0x00, 0x00]), [0, 1000u16.to_be_bytes()[0], 1000u16.to_be_bytes()[1]]);
        let [high, low] = 3000u16.to_be_bytes();
        assert_eq!(bench.swap(&[0x07, 0x40, 0x00]), [0, high, low]);
        assert_eq!(bench.model.passed(), "06 00 00 -> 00 03 e8\n07 40 00 -> 00 0b b8\n");
    }

    #[test]
    fn a_script_beside_registers_hears_of_what_is_written() {
        let mut bench = Bench::new(
            r#"
script = """
fn start() { this.due = 0.0; }
fn written(number, value) {
    if number == 0xF4 && (value & 3) == 1 {
        this.due = now() + 8.0;
        register(0xFA, 42);
        register(0xF4, value & 0xFC);
    }
}
fn busy() { now() < this.due }
"""
[i2c]
address = 0x76
[register.0xF3]
read = "if this.busy() { 8 } else { 0 }"
[register.0xF4]
write = true
[register.0xFA]
"#,
        );
        bench.write(0x76, &[0xF4, 0x25]);
        bench.write(0x76, &[0xF3]);
        assert_eq!(bench.read(0x76, 2).unwrap(), [8, 0x24]);
        bench.wait(8);
        bench.write(0x76, &[0xF3]);
        assert_eq!(bench.read(0x76, 1).unwrap(), [0]);
        bench.write(0x76, &[0xFA]);
        assert_eq!(bench.read(0x76, 1).unwrap(), [42]);
        assert_eq!(bench.model.condition(), Condition::Running);
    }

    #[test]
    fn what_is_wrong_with_a_script_is_told() {
        let told = |script: &str, rest: &str| {
            let text = format!("script = '''\n{script}\n'''\n{rest}");
            Model::parse(&text).unwrap_err()
        };
        let (i2c, spi) = ("[i2c]\naddress = 1\n", "[spi]\nselect = \"a\"\nclock = \"b\"\n");
        assert!(told("fn write(bytes) {\n let }", i2c).contains("line 2"));
        assert!(told("fn write() { }", i2c).contains("`fn write(bytes)`"));
        assert!(told("fn bit(value) { }", i2c).contains("`bit` is not for I2C"));
        assert!(told("fn read() { [] }", spi).contains("`read` is not for SPI"));
        assert!(told("let a = 1;", i2c).contains("this.a"));
        assert!(told("fn start() { this.a = b; }", i2c).contains("Variable not found: b"));
        assert!(told("fn read() { [] }", &format!("{i2c}[register.0]\n")).contains("beside it"));
        // Nothing endless, and nothing outside.
        assert!(told("fn start() { for i in 0..9999999 { this.a = i; } }", i2c).contains("operations"));
        assert!(told("fn start() { start() }", i2c).contains("`start`"));
        assert!(told("fn start() { while true { } }", i2c).contains("while"));
        assert!(told("fn a() { this.b }", &format!("{i2c}[register.0]\nread = \"a()\"\n")).contains("`this.name()`"));
        assert!(told("import \"a\" as b;", i2c).contains("import"));
    }
}
