//! Models of chips that answer on a bus: sensors, converters, memories. A
//! model is a file that says what is in the registers; how it works inside is
//! not known. It watches its pins and answers on the same edge, whoever is at
//! the other end.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use rhai::{AST, Dynamic, Scope};
use serde::Deserialize;

use crate::analog::Probe;
use crate::engine::{Condition, Engine, Pins, Time};
use crate::talk::Talk;

/// The most that one formula may do.
const WORK: u64 = 20_000;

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
            chip.evaluate(reply).map_err(|why| format!("the reply: {why}"))?;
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
    engine: rhai::Engine,
    registers: BTreeMap<u8, (Register, Option<AST>)>,
    reply: Option<AST>,
    stored: Rc<RefCell<BTreeMap<u8, i64>>>,
    /// The voltages at its pins, and the time that it is.
    probes: Rc<RefCell<BTreeMap<String, Probe>>>,
    time: Rc<Cell<Time>>,
    inputs: BTreeMap<String, f64>,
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
        let mut engine = rhai::Engine::new_raw();
        engine.register_global_module(rhai::packages::Package::as_shared_module(&rhai::packages::StandardPackage::new()));
        engine.set_max_operations(WORK);
        engine.set_max_expr_depths(64, 32);
        engine.set_max_string_size(1000);
        engine.set_max_array_size(1000);
        engine.disable_symbol("eval");
        engine.disable_symbol("while");
        engine.disable_symbol("loop");
        let stored = Rc::new(RefCell::new(BTreeMap::new()));
        let known = stored.clone();
        engine.register_fn("register", move |number: i64| -> i64 {
            u8::try_from(number).ok().and_then(|number| known.borrow().get(&number).copied()).unwrap_or(0)
        });
        let (probes, time) = (Rc::<RefCell<BTreeMap<String, Probe>>>::default(), Rc::<Cell<Time>>::default());
        let (pins, now) = (probes.clone(), time.clone());
        // Before it is on a circuit every pin has 1 V, to try the formulas.
        engine.register_fn("volts", move |pin: &str| pins.borrow().get(pin).map_or(1.0, |probe| probe.at(now.get())));
        engine.register_fn("clamp", |value: f64, low: f64, high: f64| value.max(low).min(high));
        let compile = |text: &String| engine.compile_expression(text).map_err(|error| format!("`{text}`: {error}"));
        let mut registers = BTreeMap::new();
        for (name, register) in &model.registers {
            let number = number(name).unwrap_or(0);
            let read = register.read.as_ref().map(compile).transpose()?;
            stored.borrow_mut().insert(number, register.start);
            registers.insert(number, (register.clone(), read));
        }
        let reply = model.spi.as_ref().and_then(|spi| spi.reply.as_ref()).map(compile).transpose()?;
        let inputs = model.inputs.iter().map(|(name, input)| (name.clone(), input.start)).collect();
        let whole = !registers.is_empty() && registers.values().all(|(register, _)| register.bits > 8);
        Ok(Chip { talk: Talk::default(), model, engine, registers, reply, stored, probes, time, inputs, whole, at: 0, byte: 0, held: 0 })
    }

    fn evaluate(&self, formula: &AST) -> Result<i64, String> {
        let mut scope = Scope::new();
        for (name, value) in &self.inputs {
            scope.push(name.clone(), *value);
        }
        let value: Dynamic = self.engine.eval_ast_with_scope(&mut scope, formula).map_err(|error| error.to_string())?;
        if let Some(value) = value.clone().try_cast::<f64>() {
            return if value.is_finite() { Ok(value.round() as i64) } else { Err(format!("it gives {value}")) };
        }
        if let Some(value) = value.clone().try_cast::<bool>() {
            return Ok(value.into());
        }
        value.as_int().map_err(|kind| format!("it gives no number but {kind}"))
    }

    /// What a register has now.
    fn value(&self, number: u8) -> Result<i64, String> {
        match self.registers.get(&number) {
            Some((_, Some(formula))) => self.evaluate(formula),
            _ => Ok(self.stored.borrow().get(&number).copied().unwrap_or(0xFF)),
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
            let mut stored = self.stored.borrow_mut();
            let value = stored.entry(self.at).or_default();
            *value = *value & !(0xFF << shift) | i64::from(byte) << shift;
        }
        self.go_on();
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
            chip.talk.end();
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
                if !is_mine {
                    self.turn = Turn::Out;
                } else {
                    chip.talk.begin(self.byte >> 1, self.byte & 1 == 1);
                }
                is_mine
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
            chip.talk.end();
            return;
        }
        if !was_selected {
            (self.bits, self.byte, self.left, self.reads, self.out) = (0, 0, 0, false, false);
            if let Some(reply) = &chip.reply {
                let bits = chip.model.spi.as_ref().and_then(|spi| spi.bits).unwrap_or(64);
                (self.ready, self.left) = ((chip.evaluate(reply).unwrap_or(0) as u64) << (64 - bits), bits);
            }
            if !second {
                self.speak();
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
            self.speak();
            return;
        }
        self.byte = self.byte << 1 | u8::from(now & 4 != 0);
        self.given = self.given << 1 | u8::from(self.out);
        self.bits += 1;
        if self.bits.is_multiple_of(8) {
            chip.talk.swap(self.byte.into(), self.given.into(), 8);
        }
        if !self.bits.is_multiple_of(8) || chip.reply.is_some() {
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

    fn speak(&mut self) {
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
            Bus::Spi(side) if self.inputs & 1 == 0 => Pins { driven: 8, high: u64::from(side.out) << 3, ..Pins::default() },
            Bus::Spi(_) => Pins::default(),
        }
    }

    fn probe(&mut self, gpio: u8, probe: Probe, _: f64) {
        if let Some(pin) = self.chip.model.pins().get(usize::from(gpio)) {
            self.chip.probes.borrow_mut().insert(pin.to_string(), probe);
        }
    }

    fn set_inputs(&mut self, at: Time, mask: u64, level: u64) {
        self.chip.time.set(at);
        let now = !mask | level;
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
        Condition::Running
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
        self.chip.inputs.insert(input.into(), value.clamp(low, high));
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
        chip.inputs.insert("temperature".into(), -1.0);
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
}
