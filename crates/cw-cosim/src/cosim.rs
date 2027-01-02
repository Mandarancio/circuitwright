//! The time that chips and circuit share.

use std::cell::RefCell;
use std::rc::Rc;

use cw_sim::outside::Move;
use cw_sim::stimulus::Steps;

use crate::analog::{Marked, Probe, Volts};
use crate::circuit::{Circuit, Lamp, OUTPUT, PULL, Source};
use crate::engine::{Bits, Condition, Engine, Pins, Time, engine_for, seconds};
use crate::design::{Design, Fpga};
use crate::image::Image;
use crate::model::Model;

/// How far chips that have nets in common run ahead of each other.
const WINDOW: Time = 1_000_000;
/// How far a processor may once nothing has been said between them for a while:
/// to wait for a design at each microsecond takes longer than the design.
/// The first edge after such a time may come that much late.
const QUIET_WINDOW: Time = 10_000_000;
const QUIET: Time = 100_000_000;
/// How often at least the analog nets are looked at, for the levels that they
/// are to the inputs on them: 50 µs.
const GLANCE: Time = 50_000_000;
/// How long something must be wrong before it is told: that a line is turned
/// round, or not set up yet, is no trouble. An RP2350 takes 12 ms to start.
const FOR_A_WHILE: Time = 1_000_000;
/// The most that a pin of the chips gives, in amperes.
const MOST: f64 = 0.03;
/// Where an input is low and where it is high, by its supply.
pub const LOW: f64 = 0.35;
pub const HIGH: f64 = 0.6;
/// The most changes to keep of one net.
const CHANGES: usize = 2_000_000;

/// The voltages of a net, by the second it had them since; none when nothing
/// holds it.
pub type Trace = Vec<(f64, Option<f64>)>;
/// The volts and ohms of a pin, or none when it does nothing.
type PinTrace = Vec<(f64, Option<(f64, f64)>)>;

/// What a chip runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Runs {
    Firmware(Image),
    /// An AVR, which runs its program apart from ours.
    Avr(Box<crate::avr::Board>),
    Stm32(Box<crate::stm32::Board>),
    Esp(Box<crate::esp::Board>),
    Design(Design),
    /// Only its answers on a bus.
    Model(Box<Model>),
}

/// The program of one chip.
#[derive(Debug, Clone, PartialEq)]
pub struct Program {
    pub reference: String,
    pub runs: Runs,
}

/// Something that a program has said.
#[derive(Debug, Clone, PartialEq)]
pub struct Said {
    pub at: Time,
    /// The chip and which of its serial ports.
    pub reference: String,
    pub port: u8,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TroubleKind {
    /// Two outputs on one net do not agree.
    Conflict,
    /// A pin gives more current than it can.
    Overload,
    /// Nothing holds an input.
    Floating,
    /// A program has crashed.
    Stopped,
    /// One has, and the chip has begun it anew.
    Crashed,
    /// The script of a model has gone wrong.
    Model,
    /// The emulator lacks something that the program uses.
    Missing,
}

/// Something wrong between the program and the board.
#[derive(Debug, Clone, PartialEq)]
pub struct Trouble {
    pub at: Time,
    pub kind: TroubleKind,
    pub reference: String,
    pub net: Option<String>,
    pub text: String,
}

struct Running {
    engine: Box<dyn Engine>,
    held: bool,
    /// Whether the user has stopped it, which holds it in reset too.
    off: bool,
    inputs: (Bits, Bits),
    stopped: bool,
    /// Whether a debugger has set where it stops.
    watched: bool,
    /// When its pins changed, until that takes effect.
    changed: Option<Time>,
    /// What of them has.
    shown: Pins,
}

/// What may be wrong at a pin, and since when.
struct Suspect {
    chip: usize,
    pin: usize,
    kind: TroubleKind,
    since: Time,
    told: bool,
}

/// Chips with their programs on a circuit.
pub struct Cosim {
    pub circuit: Circuit,
    chips: Vec<Running>,
    now: Time,
    /// Whether chips have nets in common, which, and when one of them changed
    /// last.
    linked: bool,
    common: Vec<bool>,
    stirred: Time,
    /// The chip that has come to where a debugger wants it, and its core. The
    /// time stands still until that lets it go.
    halted: Option<(usize, usize)>,
    /// The voltages of each net, in seconds, when they are kept.
    traces: Option<Vec<Trace>>,
    /// What each pin of a chip has done, in seconds: its volts and ohms.
    pins: Vec<Vec<PinTrace>>,
    said: Vec<Said>,
    troubles: Vec<Trouble>,
    suspects: Vec<Suspect>,
    /// The charge through each light since it was last asked for, and the
    /// time of that and of the last change.
    light: Vec<f64>,
    asked: Time,
    lit: Time,
    volts: Rc<RefCell<Volts>>,
    /// The number of the first pin of each chip among all.
    numbers: Vec<usize>,
    /// When the analog nets were looked at last, and how often.
    glanced: Option<Time>,
    glances: u64,
}

impl Cosim {
    /// Puts the programs on their chips. With `trace` all changes of nets and
    /// pins are kept.
    pub fn new(mut circuit: Circuit, programs: &[Program], marked: Option<&Marked>, trace: bool) -> Result<Cosim, String> {
        let mut chips = Vec::new();
        for index in 0..circuit.chips.len() {
            let chip = &circuit.chips[index];
            let program = programs.iter().find(|program| program.reference == chip.reference);
            let program = program.ok_or_else(|| format!("`{}` has no program", chip.reference))?;
            let mut engine: Box<dyn Engine> = match &program.runs {
                Runs::Firmware(image) => engine_for(image)?,
                Runs::Stm32(board) => Box::new(crate::stm32::run(board, chip.full)?),
                Runs::Esp(board) => Box::new(crate::esp::run(board)?),
                Runs::Avr(board) => Box::new(crate::avr::run(board, chip.volts, chip.full)?),
                Runs::Model(model) => Box::new(model.start()?),
                Runs::Design(design) => {
                    // An oscillator is not simulated, so a design has its
                    // clock by itself, unless another chip makes it.
                    let others = circuit.chips.iter().enumerate().filter(|(other, _)| *other != index);
                    let theirs: Vec<usize> = others.flat_map(|(_, chip)| chip.pins.iter().map(|pin| pin.net)).collect();
                    let is_clock = |pin: &crate::circuit::ChipPin| design.ports.get(usize::from(pin.gpio)).is_some_and(|port| port.clock.is_some());
                    let outside = chip.pins.iter().filter(|pin| is_clock(pin) && theirs.contains(&pin.net));
                    let outside: Vec<usize> = outside.map(|pin| usize::from(pin.gpio)).collect();
                    let engine = Box::new(Fpga::new(design, &outside)?);
                    circuit.chips[index].pins.retain(|pin| !is_clock(pin) || outside.contains(&usize::from(pin.gpio)));
                    engine
                }
            };
            engine.wire(circuit.chips[index].pins.iter().fold(0, |all, pin| all | 1 << pin.gpio));
            chips.push(Running { engine, held: false, off: false, inputs: (0, 0), stopped: false, watched: false, changed: None, shown: Pins::default() });
        }
        let volts = Rc::new(RefCell::new(Volts::new(&circuit, marked)?));
        for (chip, running) in circuit.chips.iter().zip(&mut chips) {
            for pin in &chip.pins {
                running.engine.probe(pin.gpio, Probe::new(&volts, pin.net), chip.full);
            }
        }
        let numbers = circuit.chips.iter().scan(0, |sum, chip| Some(std::mem::replace(sum, *sum + chip.pins.len())));
        let numbers = numbers.collect();
        let groups = |chip: &crate::circuit::Chip| -> Vec<usize> {
            let nets = chip.pins.iter().map(|pin| pin.net).filter(|net| circuit.is_supply(*net).is_none());
            nets.map(|net| circuit.group_of(net)).collect()
        };
        let clocked = circuit.chips.iter().zip(&chips).filter(|(_, running)| !running.engine.reacts());
        let all: Vec<Vec<usize>> = clocked.map(|(chip, _)| groups(chip)).collect();
        let shared = |(index, mine): (usize, &Vec<usize>)| all[index + 1..].iter().any(|other| other.iter().any(|group| mine.contains(group)));
        let linked = all.iter().enumerate().any(shared);
        let on = |net: usize| all.iter().filter(|groups| groups.contains(&circuit.group_of(net))).count();
        let common = (0..circuit.nets().count()).map(|net| circuit.is_supply(net).is_none() && on(net) > 1).collect();
        let pins = circuit.chips.iter().map(|chip| vec![Vec::new(); chip.pins.len()]).collect();
        let light = vec![0.0; circuit.lamps().count() + circuit.chips.len()];
        let nets = circuit.nets().count();
        let mut new = Cosim {
            chips,
            now: 0,
            linked,
            common,
            stirred: 0,
            halted: None,
            traces: trace.then(|| (0..nets).map(|net| vec![(0.0, circuit.volts(net))]).collect()),
            pins,
            said: Vec::new(),
            troubles: Vec::new(),
            suspects: Vec::new(),
            light,
            asked: 0,
            lit: 0,
            volts,
            numbers,
            glanced: None,
            glances: 0,
            circuit,
        };
        for chip in 0..new.chips.len() {
            new.pins_changed(chip, 0);
            new.inputs(chip, 0, true);
        }
        Ok(new)
    }

    pub fn now(&self) -> Time {
        self.now
    }

    /// Lets time pass for the chips and what is around them.
    pub fn run(&mut self, until: Time) -> Result<(), String> {
        if !self.volts.borrow().is_analog() {
            return self.run_on(until);
        }
        if self.glanced.is_none() {
            self.glance(self.now)?;
        }
        while self.now < until {
            // At uneven times, by the golden ratio: even ones keep step with a
            // PWM, whose pulses they then never see.
            let less = self.glances.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32;
            let pause = GLANCE - ((GLANCE / 2 * less) >> 32);
            let next = until.min(self.glanced.unwrap_or(0) + pause).max(self.now + 1);
            self.run_on(next)?;
            if self.halted.is_some() {
                break;
            }
            self.glance(next)?;
        }
        Ok(())
    }

    /// Takes over what ngspice has for its nets.
    fn glance(&mut self, at: Time) -> Result<(), String> {
        self.glanced = Some(at);
        self.glances += 1;
        let nets = self.volts.borrow_mut().nets(at)?.to_vec();
        let changed: Vec<usize> = nets.into_iter().filter(|(net, volts)| self.circuit.measured(*net, *volts)).map(|net| net.0).collect();
        self.shine(at);
        self.tell(&changed, at);
        Ok(())
    }

    fn run_on(&mut self, until: Time) -> Result<(), String> {
        if self.halted.is_some() {
            return Ok(());
        }
        if self.linked {
            self.run_together(until)?;
        } else {
            for chip in 0..self.chips.len() {
                while !self.chips[chip].engine.reacts() && self.chips[chip].engine.reached() < until {
                    if self.advance(chip, until)? {
                        self.pins_changed(chip, self.chips[chip].engine.since());
                    }
                    if self.halted.is_some() {
                        return Ok(());
                    }
                }
            }
        }
        if self.halted.is_some() {
            return Ok(());
        }
        self.now = self.now.max(until);
        self.look();
        Ok(())
    }

    /// The same for chips that act on each other. It is always the turn of
    /// the one that is most behind, and what a pin does takes effect once all
    /// have come that far: so each hears of all in its order. One that runs
    /// ahead, by no more than a window, waits before it looks at a wire. A
    /// design looks always, so it runs ahead of no processor; two designs hear
    /// of each other up to a window late.
    fn run_together(&mut self, until: Time) -> Result<(), String> {
        let clocked: Vec<usize> = (0..self.chips.len()).filter(|chip| !self.chips[*chip].engine.reacts()).collect();
        loop {
            let nows = clocked.iter().map(|chip| {
                let engine = &self.chips[*chip].engine;
                (engine.reached(), engine.watches(), *chip)
            });
            let Some((least, watches, chip)) = nows.clone().min() else { return Ok(()) };
            let due = clocked.iter().filter_map(|chip| Some((self.chips[*chip].changed?, *chip))).min();
            if let Some((at, chip)) = due.filter(|(at, _)| *at <= least) {
                self.chips[chip].changed = None;
                self.pins_changed(chip, at);
                continue;
            }
            if least >= until {
                return Ok(());
            }
            let others = nows.filter(|(_, _, other)| *other != chip);
            let window = if !watches && least > self.stirred + QUIET { QUIET_WINDOW } else { WINDOW };
            let ahead = others.map(|(now, too, _)| if watches && !too { now } else { now + window }).min().unwrap_or(until);
            let ahead = due.map_or(ahead, |(at, _)| ahead.min(at));
            if self.advance(chip, ahead.min(until))? {
                self.chips[chip].changed = Some(self.chips[chip].engine.since());
            }
            if self.halted.is_some() {
                return Ok(());
            }
        }
    }

    /// Lets one chip run until its pins change, or a time. Says whether they
    /// have.
    fn advance(&mut self, chip: usize, until: Time) -> Result<bool, String> {
        let running = &mut self.chips[chip];
        if running.held || running.stopped {
            running.engine.skip(until);
            return Ok(false);
        }
        // Often enough for the console to have its times.
        let next = until.min(running.engine.now() + 1_000_000_000);
        let before = running.engine.pins();
        running.engine.run(next)?;
        let at = running.engine.now();
        let changed = running.engine.pins() != before;
        for (port, bytes) in running.engine.said() {
            let reference = self.circuit.chips[chip].reference.clone();
            match self.said.last_mut() {
                Some(last) if last.reference == reference && last.port == port && at - last.at < 1_000_000_000 => {
                    last.bytes.extend(bytes);
                }
                _ => self.said.push(Said { at, reference, port, bytes }),
            }
        }
        let running = &mut self.chips[chip];
        if let Some(what) = running.engine.missing() {
            let reference = self.circuit.chips[chip].reference.clone();
            let text = format!("{reference} {what}");
            self.troubles.push(Trouble { at, kind: TroubleKind::Missing, reference, net: None, text });
        }
        let running = &mut self.chips[chip];
        if let Some(why) = running.engine.crashed() {
            let reference = self.circuit.chips[chip].reference.clone();
            let text = format!("the program of {reference} crashed and begins anew: {why}");
            self.troubles.push(Trouble { at, kind: TroubleKind::Crashed, reference, net: None, text });
        }
        let running = &mut self.chips[chip];
        if running.watched && let Some(core) = running.engine.inspect().and_then(|inside| inside.hit()) {
            self.halted = Some((chip, core));
        } else if let Condition::Stopped(why) = running.engine.condition() {
            running.stopped = true;
            let reference = self.circuit.chips[chip].reference.clone();
            let text = format!("the program of {reference} stopped at {why}");
            self.troubles.push(Trouble { at, kind: TroubleKind::Stopped, reference, net: None, text });
        }
        Ok(changed)
    }

    /// Puts what a chip does with its pins on the nets.
    fn pins_changed(&mut self, chip: usize, at: Time) {
        let pins = if self.chips[chip].held { Pins::default() } else { self.chips[chip].engine.pins() };
        self.put(chip, pins, at);
    }

    fn put(&mut self, chip: usize, pins: Pins, at: Time) {
        self.chips[chip].shown = pins;
        let volts = self.circuit.chips[chip].volts;
        let mut groups = Vec::new();
        for index in 0..self.circuit.chips[chip].pins.len() {
            let (gpio, net) = (self.circuit.chips[chip].pins[index].gpio, self.circuit.chips[chip].pins[index].net);
            let is = |of: Bits| of >> gpio & 1 == 1;
            let source = match (is(pins.driven), is(pins.up), is(pins.down)) {
                (true, _, _) => Some(Source { volts: if is(pins.high) { volts } else { 0.0 }, ohms: OUTPUT }),
                (_, true, true) => Some(Source { volts: volts / 2.0, ohms: PULL / 2.0 }),
                (_, true, _) => Some(Source { volts, ohms: PULL }),
                (_, _, true) => Some(Source { volts: 0.0, ohms: PULL }),
                _ => None,
            };
            if !self.circuit.put(net, (chip, gpio), source) {
                continue;
            }
            let known = source.map(|source| (source.volts, source.ohms));
            self.volts.borrow_mut().change(at, &Move::Pin(self.numbers[chip] + index, known));
            groups.push(self.circuit.group_of(net));
            if self.traces.is_some() && self.pins[chip][index].len() < CHANGES {
                self.pins[chip][index].push((seconds(at), source.map(|source| (source.volts, source.ohms))));
            }
        }
        groups.sort_unstable();
        groups.dedup();
        self.settle(groups, at);
    }

    /// Works out groups of nets anew, at a time, and tells the chips.
    fn settle(&mut self, groups: Vec<usize>, at: Time) {
        if groups.is_empty() {
            return;
        }
        self.shine(at);
        let mut changed = Vec::new();
        for group in groups {
            changed.extend(self.circuit.solve(group));
        }
        for net in &changed {
            self.volts.borrow_mut().set(*net, self.circuit.volts(*net).unwrap_or(0.0));
        }
        self.tell(&changed, at);
    }

    /// Tells of nets that have another voltage.
    fn tell(&mut self, changed: &[usize], at: Time) {
        if changed.iter().any(|net| self.common[*net]) {
            self.stirred = at;
        }
        if let Some(traces) = &mut self.traces {
            for net in changed {
                if traces[*net].len() < CHANGES {
                    traces[*net].push((seconds(at), self.circuit.volts(*net)));
                }
            }
        }
        for chip in 0..self.chips.len() {
            let known = &self.circuit.chips[chip];
            let resets = known.reset.is_some_and(|net| changed.contains(&net));
            if resets || known.pins.iter().any(|pin| changed.contains(&pin.net)) {
                self.inputs(chip, at, false);
            }
            if resets {
                self.hold(chip, at);
            }
        }
        self.suspect(at);
        // Those that only answer do so now.
        for chip in 0..self.chips.len() {
            let answered = self.chips[chip].engine.answered();
            if answered != 0 && !self.chips[chip].held {
                let pins = self.chips[chip].shown.with(answered, self.chips[chip].engine.pins());
                self.put(chip, pins, at);
            }
            let running = &self.chips[chip];
            if running.engine.reacts() && !running.held && running.engine.pins() != running.shown {
                self.pins_changed(chip, at);
            }
            let running = &self.chips[chip];
            if let Some(Condition::Stopped(why)) = (running.engine.reacts() && !running.stopped).then(|| running.engine.condition()) {
                self.chips[chip].stopped = true;
                let reference = self.circuit.chips[chip].reference.clone();
                let text = format!("the model of {reference} has a mistake: {why}");
                self.troubles.push(Trouble { at, kind: TroubleKind::Model, reference, net: None, text });
            }
        }
    }

    /// Gives a chip the levels at its pins, which they have since `at`.
    fn inputs(&mut self, chip: usize, at: Time, always: bool) {
        let known = &self.circuit.chips[chip];
        let (_, before) = self.chips[chip].inputs;
        let (mut mask, mut level) = (0, 0);
        for pin in &known.pins {
            let Some(volts) = self.circuit.volts(pin.net) else { continue };
            let bit: Bits = 1 << pin.gpio;
            mask |= bit;
            // Between the two it stays what it was.
            if volts > HIGH * known.volts || (volts > LOW * known.volts && before & bit != 0) {
                level |= bit;
            }
        }
        if always || self.chips[chip].inputs != (mask, level) {
            self.chips[chip].inputs = (mask, level);
            self.chips[chip].engine.set_inputs(at, mask, level);
        }
    }

    /// Holds a chip in reset, or lets it go, by its pin for that.
    fn hold(&mut self, chip: usize, at: Time) {
        let known = &self.circuit.chips[chip];
        let low = known.reset.and_then(|net| self.circuit.volts(net)).is_some_and(|volts| volts < LOW * known.volts);
        let low = low || self.chips[chip].off;
        if low == self.chips[chip].held {
            return;
        }
        self.chips[chip].held = low;
        if low {
            self.chips[chip].engine.reset();
            self.chips[chip].stopped = false;
        }
        self.pins_changed(chip, at);
        self.inputs(chip, at, true);
    }

    /// Notes what may be wrong at the pins of the chips.
    fn suspect(&mut self, at: Time) {
        let mut found = Vec::new();
        for (chip, known) in self.circuit.chips.iter().enumerate() {
            // What has taken effect: the nets have nothing of the rest yet.
            let pins = self.chips[chip].shown;
            if self.chips[chip].held {
                continue;
            }
            for (index, pin) in known.pins.iter().enumerate() {
                if pins.driven >> pin.gpio & 1 == 0 {
                    if self.circuit.floats(pin.net) {
                        found.push((chip, index, TroubleKind::Floating));
                    }
                    continue;
                }
                let own = if pins.high >> pin.gpio & 1 == 1 { known.volts } else { 0.0 };
                let against = |volts: f64| (volts - own).abs() > known.volts / 2.0;
                let others = self.circuit.outputs(pin.net).any(|(other, volts)| other != (chip, pin.gpio) && against(volts));
                let supply = self.circuit.is_supply(pin.net).is_some_and(|(_, volts)| against(volts));
                let amps = self.circuit.volts(pin.net).map_or(0.0, |volts| (volts - own).abs() / OUTPUT);
                if others || supply {
                    found.push((chip, index, TroubleKind::Conflict));
                } else if amps > MOST {
                    found.push((chip, index, TroubleKind::Overload));
                }
            }
        }
        self.report(at);
        self.suspects.retain(|known| known.told || found.contains(&(known.chip, known.pin, known.kind)));
        for (chip, pin, kind) in found {
            if !self.suspects.iter().any(|known| (known.chip, known.pin, known.kind) == (chip, pin, kind)) {
                self.suspects.push(Suspect { chip, pin, kind, since: at, told: false });
            }
        }
    }

    fn look(&mut self) {
        self.report(self.now);
    }

    /// Tells what has been wrong for long enough. Each only once.
    fn report(&mut self, now: Time) {
        // That of the slowest, for it may be the one to hold the net.
        let set_up = self.chips.iter().map(|chip| chip.engine.sets_up()).max().unwrap_or(0);
        for suspect in self.suspects.iter_mut().filter(|suspect| !suspect.told) {
            let wait = if suspect.kind == TroubleKind::Floating { set_up } else { FOR_A_WHILE };
            if now.saturating_sub(suspect.since) < wait {
                continue;
            }
            suspect.told = true;
            let known = &self.circuit.chips[suspect.chip];
            let pin = &known.pins[suspect.pin];
            let net = self.circuit.nets().nth(pin.net).unwrap_or_default().to_string();
            let own = self.chips[suspect.chip].shown;
            let level = if own.high >> pin.gpio & 1 == 1 { "high" } else { "low" };
            let amps = |volts: f64| (volts - if level == "high" { known.volts } else { 0.0 }).abs() / OUTPUT;
            let text = match suspect.kind {
                TroubleKind::Floating => format!("nothing holds `{net}`, and {} has no pull-up or pull-down on: it floats", pin.name),
                TroubleKind::Conflict => {
                    let other = self.circuit.outputs(pin.net).find(|(other, _)| *other != (suspect.chip, pin.gpio));
                    let other = other.and_then(|((chip, gpio), _)| {
                        let pins = &self.circuit.chips[chip].pins;
                        pins.iter().find(|pin| pin.gpio == gpio).map(|pin| pin.name.clone())
                    });
                    let supply = self.circuit.is_supply(pin.net).map(|(name, _)| format!("the supply `{name}`"));
                    let other = other.or(supply).unwrap_or_else(|| "another output".into());
                    format!("{} drives `{net}` {level} against {other}", pin.name)
                }
                _ => {
                    let milliamps = self.circuit.volts(pin.net).map_or(0.0, amps) * 1e3;
                    format!("{} drives `{net}` {level} with about {milliamps:.0} mA, more than the pin can give", pin.name)
                }
            };
            let reference = known.reference.clone();
            self.troubles.push(Trouble { at: suspect.since, kind: suspect.kind, reference, net: Some(net), text });
        }
    }

    /// Adds up the light until now.
    fn shine(&mut self, at: Time) {
        let passed = seconds(at.saturating_sub(self.lit));
        let count = self.light.len() - self.circuit.chips.len();
        for (sum, (_, amps)) in self.light.iter_mut().zip(self.circuit.lamps()) {
            *sum += amps * passed;
        }
        for (index, chip) in self.circuit.chips.iter().enumerate() {
            let pins = self.chips[index].engine.pins();
            let on = chip.light.is_some_and(|gpio| pins.driven & pins.high & 1 << gpio != 0) && !self.chips[index].held;
            self.light[count + index] += if on { 0.003 * passed } else { 0.0 };
        }
        self.lit = self.lit.max(at);
    }

    /// The mean current through each light since the last call.
    pub fn lamps(&mut self) -> Vec<Lamp> {
        self.shine(self.now);
        let passed = seconds(self.now - self.asked).max(1e-12);
        self.asked = self.now;
        let names = self.circuit.lamps().map(|(name, _)| (name.to_string(), true));
        let own = self.circuit.chips.iter().map(|chip| (chip.reference.clone(), chip.light.is_some()));
        let names: Vec<_> = names.chain(own).collect();
        let sums = self.light.iter_mut().map(std::mem::take);
        let lamps = names.into_iter().zip(sums).filter(|((_, is_light), _)| *is_light);
        lamps.map(|((reference, _), sum)| Lamp { reference, amps: sum / passed }).collect()
    }

    /// Presses or lets go a button, or turns a switch.
    pub fn contact(&mut self, reference: &str, closed: bool) {
        let groups = self.circuit.contact(reference, closed);
        self.volts.borrow_mut().change(self.now, &Move::Contact(reference, closed));
        self.settle(groups, self.now);
    }

    /// The ohms of a resistor, or where a potentiometer stands, 0 to 1.
    pub fn set(&mut self, reference: &str, value: f64) {
        let groups = self.circuit.set(reference, value);
        self.volts.borrow_mut().change(self.now, &Move::Set(reference, value));
        self.settle(groups, self.now);
    }

    /// Gives what a model measures a value. Says whether it measures that.
    pub fn feel(&mut self, reference: &str, input: &str, value: f64) -> bool {
        let chip = self.chip(reference);
        chip.is_some_and(|chip| self.chips[chip].engine.feel(input, value))
    }

    /// Breaks a part, or bridges it.
    pub fn hurt(&mut self, reference: &str, short: bool) {
        let groups = self.circuit.hurt(reference, short);
        self.volts.borrow_mut().change(self.now, &if short { Move::Short(reference) } else { Move::Open(reference) });
        self.settle(groups, self.now);
    }

    /// Holds a net at a voltage.
    pub fn drive(&mut self, net: &str, volts: f64) {
        self.volts.borrow_mut().change(self.now, &Move::Drive(net, volts));
        if let Some(net) = self.circuit.net(net) {
            let groups = self.circuit.drive(net, volts);
            self.settle(groups, self.now);
        }
    }

    /// Sends bytes to the serial port of a chip.
    pub fn send(&mut self, reference: &str, bytes: &[u8]) {
        if let Some(chip) = self.chip(reference) {
            self.chips[chip].engine.send(bytes);
        }
    }

    /// Resets all chips, as their reset pins do.
    pub fn reset(&mut self) {
        (0..self.chips.len()).for_each(|chip| self.begin(chip));
    }

    /// Resets one chip, and the others go on.
    pub fn reset_one(&mut self, reference: &str) {
        if let Some(chip) = self.chip(reference) {
            self.begin(chip);
        }
    }

    fn begin(&mut self, chip: usize) {
        self.chips[chip].engine.reset();
        self.chips[chip].stopped = false;
        self.pins_changed(chip, self.now);
        self.inputs(chip, self.now, true);
    }

    /// Stops a chip, whose pins then do nothing, or starts it anew.
    pub fn power(&mut self, reference: &str, on: bool) {
        if let Some(chip) = self.chip(reference) {
            self.chips[chip].off = !on;
            self.hold(chip, self.now);
        }
    }

    /// What the programs have said since the last call.
    pub fn said(&mut self) -> Vec<Said> {
        std::mem::take(&mut self.said)
    }

    /// The transfers on the buses since the last call, as each chip on them
    /// knows them: a line for each.
    pub fn passed(&mut self) -> Vec<(String, String)> {
        let chips = self.circuit.chips.iter().zip(&mut self.chips);
        let passed = chips.map(|(chip, running)| (chip.reference.clone(), running.engine.passed()));
        passed.filter(|(_, text)| !text.is_empty()).collect()
    }

    /// What has gone wrong since the last call.
    pub fn troubles(&mut self) -> Vec<Trouble> {
        std::mem::take(&mut self.troubles)
    }

    fn chip(&self, reference: &str) -> Option<usize> {
        self.circuit.chips.iter().position(|chip| chip.reference == reference)
    }

    /// A chip for a debugger to look into.
    pub fn inspect(&mut self, reference: &str) -> Option<&mut dyn crate::debug::Inspect> {
        let chip = self.chip(reference)?;
        self.chips[chip].engine.inspect()
    }

    /// Lets a chip go on until it comes to one of `stops`, or for good.
    pub fn debug(&mut self, reference: &str, stops: Option<&crate::debug::Stops>) {
        let Some(chip) = self.chip(reference) else { return };
        if self.halted.is_some_and(|(halted, _)| halted == chip) {
            self.halted = None;
        }
        self.chips[chip].watched = stops.is_some();
        let stops = stops.cloned().unwrap_or_default();
        // What is wrong shows when it runs next.
        let _ = self.chips[chip].engine.inspect().map(|inside| inside.stops(&stops));
    }

    /// The core of a chip that has come to where a debugger wants it.
    pub fn halted(&self, reference: &str) -> Option<usize> {
        self.halted.filter(|(chip, _)| self.circuit.chips[*chip].reference == reference).map(|(_, core)| core)
    }

    pub fn condition(&self, reference: &str) -> Option<Condition> {
        let chip = self.chip(reference)?;
        Some(self.chips[chip].engine.condition())
    }

    /// The voltages of a net so far, by the second.
    pub fn trace(&self, net: &str) -> Option<&Trace> {
        Some(&self.traces.as_ref()?[self.circuit.net(net)?])
    }

    /// What the nets have done since the last call, for those that have. What
    /// the pins did until then is forgotten too.
    pub fn take_traces(&mut self) -> Vec<(String, Trace)> {
        self.pins.iter_mut().flatten().for_each(Vec::clear);
        let Some(traces) = &mut self.traces else { return Vec::new() };
        let changed = self.circuit.nets().zip(traces).filter(|(_, trace)| !trace.is_empty());
        changed.map(|(net, trace)| (net.to_string(), std::mem::take(trace))).collect()
    }

    /// What the pins of the chips have done to their nets: for each its net,
    /// and its volts and ohms by the second.
    pub fn sources(&self) -> Vec<(String, Steps, Steps)> {
        let names: Vec<&str> = self.circuit.nets().collect();
        let mut sources = Vec::new();
        for (chip, pins) in self.circuit.chips.iter().zip(&self.pins) {
            for (pin, changes) in chip.pins.iter().zip(pins).filter(|(_, changes)| !changes.is_empty()) {
                let volts = changes.iter().map(|(at, is)| (*at, is.map_or(0.0, |is| is.0))).collect();
                let ohms = changes.iter().map(|(at, is)| (*at, is.map_or(1e12, |is| is.1))).collect();
                sources.push((names[pin.net].to_string(), volts, ohms));
            }
        }
        sources
    }
}
