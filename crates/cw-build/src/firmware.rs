//! The firmware of a design: its files, and a run of it on the time line of
//! a test.

use std::path::PathBuf;

use cw_cosim::design::Port;
use cw_cosim::{Micro, avr, esp, stm32};
use cw_cosim::{Circuit, Cosim, Design, Family, Image, Marked, Model, Program, Runs, SECOND, Site, TroubleKind, seconds, time};
use cw_lang::Diagnostic;
use cw_lang::ast::{ActionKind, Pull, Step};
use cw_lang::units::BaseUnit;
use cw_doc::Lowered;
use cw_netlist::Netlist;
use cw_sim::outside::Loose;
use cw_sim::stimulus::{PinSource, Signal, Steps, Stimulus};

/// How often it is looked at what the firmware has said and done.
const LOOK: u64 = SECOND / 10_000;
/// The points to a round of a signal that is not only high and low.
const POINTS: f64 = 50.0;

/// The chips with their programs, to run any number of times.
pub struct Boards {
    circuit: Circuit,
    programs: Vec<Program>,
    /// What ngspice works out meanwhile.
    analog: Option<Marked>,
}

/// The model of a chip, and its pins by the numbers of its symbol.
fn model(lowered: &Lowered, netlist: &Netlist, behaviour: &cw_doc::Firmware) -> Result<(Model, Vec<Port>), String> {
    let model = Model::read(&behaviour.file)?;
    let symbol = netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == behaviour.reference);
    let drawn = symbol.and_then(|symbol| lowered.library.iter().find(|known| known.lib_id == symbol.lib_id));
    let drawn = drawn.ok_or_else(|| format!("the pins of `{}` are not known", behaviour.reference))?;
    let plain = |name: &str| name.replace("~{", "").replace('}', "").to_uppercase();
    let port = |name: &str| {
        let pin = drawn.pins.iter().find(|pin| plain(&pin.name) == plain(name) || pin.number == name);
        match pin {
            _ if name.is_empty() => Ok(Port::default()),
            Some(pin) => Ok(Port { name: name.into(), pin: pin.number.clone(), ..Port::default() }),
            None => {
                let names: Vec<&str> = drawn.pins.iter().map(|pin| pin.name.as_str()).collect();
                Err(format!("`{}` has no pin `{name}`; it has {}", behaviour.reference, names.join(", ")))
            }
        }
    };
    let ports = model.pins().into_iter().map(port).collect::<Result<_, _>>()?;
    Ok((model, ports))
}

/// The AVR or the STM32 that a part is, by its symbol or its value.
pub(crate) fn micro(netlist: &Netlist, reference: &str) -> Option<Micro> {
    let symbol = netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == reference)?;
    let value = symbol.properties.iter().find(|property| property.name == "Value");
    Micro::of(&symbol.lib_id).or_else(|| Micro::of(&value?.value))
}

/// The clock of an AVR, in hertz, or that of the crystal of an STM32, which the
/// program cannot tell: as the code has it, or by the crystal on its pins.
pub(crate) fn clock(lowered: &Lowered, netlist: &Netlist, reference: &str, chip: Micro) -> Option<f64> {
    if let Some(stated) = lowered.firmware.iter().find(|program| program.reference == reference).and_then(|program| program.clock) {
        return Some(stated);
    }
    if matches!(chip, Micro::Avr(chip) if chip.is_arduino) {
        return Some(16e6);
    }
    let symbol = netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == reference)?;
    let drawn = lowered.library.iter().find(|known| known.lib_id == symbol.lib_id)?;
    let is_input = |name: &str| match chip {
        Micro::Avr(_) => name.to_uppercase().split('/').any(|word| word == "XTAL1"),
        Micro::Stm32(chip) => chip.pin(name).is_some_and(|(pin, _)| pin == chip.crystal()),
        // All have one of 40 MHz.
        Micro::Esp(_) => false,
    };
    let input = drawn.pins.iter().find(|pin| is_input(&pin.name))?;
    let net = netlist.nets.iter().find(|net| net.pins.iter().any(|pin| pin.symbol == symbol.uuid && pin.number == input.number))?;
    net.pins.iter().filter(|pin| pin.symbol != symbol.uuid).find_map(|pin| {
        let part = netlist.symbols.iter().find(|part| part.uuid == pin.symbol)?;
        let value = part.properties.iter().find(|property| property.name == "Value")?;
        let value = cw_lang::units::parse_value(value.value.trim(), cw_lang::Span::new(0, 0))?;
        // `16MHz`, or as one writes it on a crystal, `16M`.
        let is = match value.base {
            Some(unit) => unit == BaseUnit::Hertz,
            None => part.lib_id.to_lowercase().contains("crystal") || part.lib_id.to_lowercase().contains("resonator"),
        };
        Some(value.scaled()).filter(|hertz| is && *hertz > 0.0)
    })
}

/// What is wrong with the clock that the code says, or does not say.
fn clocks(lowered: &Lowered) -> Vec<Diagnostic> {
    let told = |program: &cw_doc::Firmware| {
        let reference = &program.reference;
        let text = match micro(&lowered.netlist, reference) {
            // Without a crystal it has one of its own, and the program can
            // tell which it takes.
            Some(Micro::Stm32(_) | Micro::Esp(_)) => return None,
            Some(chip) if clock(lowered, &lowered.netlist, reference, chip).is_none() => format!(
                "nothing says how fast `{reference}` runs: as it is new, at 1 MHz. With other fuses say so, as `clock 8MHz` after the file, or put a crystal on its XTAL1"
            ),
            None if program.clock.is_some() => format!("the program of `{reference}` sets its clock itself: `clock` has no effect"),
            _ => return None,
        };
        Some(Diagnostic::warning(program.span, text))
    };
    lowered.firmware.iter().filter_map(told).collect()
}

/// What is wrong with the clocks and the models of a design.
pub fn problems(lowered: &Lowered) -> Vec<Diagnostic> {
    let wrong = |behaviour: &cw_doc::Firmware| {
        let why = model(lowered, &lowered.netlist, behaviour).err()?;
        Some(Diagnostic::warning(behaviour.span, why))
    };
    clocks(lowered).into_iter().chain(lowered.behaviours.iter().filter_map(wrong)).collect()
}

/// The chips that run something: those with firmware, and FPGAs with a design
/// in Verilog or VHDL.
pub fn chips(lowered: &Lowered) -> Vec<String> {
    let firmware = lowered.firmware.iter().map(|program| &program.reference);
    firmware.chain(designs(lowered).map(|fpga| &fpga.reference)).cloned().collect()
}

/// The FPGAs whose design can run.
pub(crate) fn designs(lowered: &Lowered) -> impl Iterator<Item = &cw_doc::Fpga> {
    let runs = |file: &PathBuf| file.extension().is_some_and(|kind| ["v", "sv", "vhd", "vhdl"].iter().any(|known| kind == *known));
    lowered.fpgas.iter().filter(move |fpga| !fpga.sources.is_empty() && fpga.sources.iter().all(|(file, _)| runs(file)))
}

/// Where the programs made of designs are kept: with the user, not in the
/// project, which may be someone else's.
pub fn cache() -> Result<PathBuf, String> {
    let named = |name: &str| std::env::var_os(name).map(PathBuf::from).filter(|folder| folder.is_absolute());
    let folder = named("XDG_CACHE_HOME").or_else(|| named("LOCALAPPDATA")).or_else(|| Some(named("HOME")?.join(".cache")));
    Ok(folder.ok_or("there is no folder for what is built")?.join("circuitwright/gateware"))
}

/// The nets that are marked `analog`, and what the tests change around them.
fn analog(lowered: &Lowered, netlist: &Netlist) -> Option<Marked> {
    if lowered.analog.is_empty() {
        return None;
    }
    let mut loose = Loose::default();
    let steps = lowered.tests.iter().flat_map(|test| &test.steps);
    let actions = steps.flat_map(|step| match step {
        Step::Act(action) => std::slice::from_ref(action),
        Step::Await(event) => &event.actions,
        Step::Check(_) => &[],
    });
    for action in actions {
        let (said, to) = match &action.kind {
            ActionKind::Set { part, .. } => (part, &mut loose.settings),
            ActionKind::Drive { net, .. } => (net, &mut loose.drives),
            ActionKind::Open(part) => (part, &mut loose.open),
            ActionKind::Short(part) => (part, &mut loose.short),
            _ => continue,
        };
        let name = lowered.names.get(&said.name).filter(|name| !to.contains(name));
        to.extend(name.cloned());
    }
    Some(Marked { netlist: netlist.clone(), models: lowered.models.clone(), nets: lowered.analog.clone(), loose })
}

/// Whether a program is for this chip.
pub(crate) fn fits(image: &Image, chip: Micro) -> bool {
    match chip {
        Micro::Avr(chip) => image.family == Family::Avr && image.device.as_ref().is_none_or(|device| chip.runs(device)),
        Micro::Stm32(_) => image.family == Family::Stm32,
        Micro::Esp(chip) => image.family == Family::Esp && image.device.as_deref() == Some(chip.device()),
    }
}

/// An AVR or an STM32 with its program.
fn micro_program(
    lowered: &Lowered,
    netlist: &Netlist,
    program: &cw_doc::Firmware,
    image: &Image,
    known: Option<Micro>,
) -> Result<Program, String> {
    let (file, reference) = (program.file.display(), &program.reference);
    let of = image.device.as_deref().unwrap_or(image.family.name());
    let Some(chip) = known.or_else(|| Micro::of(of)) else {
        let (all, kind) = match image.family {
            Family::Stm32 => (stm32::Chip::all().collect::<Vec<_>>(), "STM32 chips"),
            Family::Esp => (esp::Chip::all().collect(), "ESP32 chips"),
            _ => (avr::Chip::all().collect(), "AVRs"),
        };
        return Err(format!("{file} is for an {of}, and `{reference}` is none of the {kind} that run here: {}", all.join(", ")));
    };
    if !fits(image, chip) {
        return Err(format!("{file} is for an {of}, and `{reference}` is an {}", chip.name()));
    }
    let hertz = clock(lowered, netlist, reference, chip);
    let runs = match chip {
        Micro::Avr(chip) => Runs::Avr(Box::new(avr::Board::new(chip, image, hertz.unwrap_or(avr::AS_NEW), &cache()?)?)),
        Micro::Esp(chip) => Runs::Esp(Box::new(esp::Board::new(chip, image, &cache()?)?)),
        Micro::Stm32(chip) => Runs::Stm32(Box::new(stm32::Board::new(chip, image, hertz, &cache()?)?)),
    };
    Ok(Program { reference: reference.clone(), runs })
}

/// Reads the programs of a design and puts them on its circuit.
pub fn boards(lowered: &Lowered, netlist: &Netlist) -> Result<Boards, String> {
    let program = |program: &cw_doc::Firmware| {
        let image = Image::read(&program.file)?;
        let known = micro(netlist, &program.reference);
        if matches!(image.family, Family::Avr | Family::Stm32 | Family::Esp) || known.is_some() {
            return micro_program(lowered, netlist, program, &image, known);
        }
        // A symbol of one's own may say nothing of the chip.
        let symbol = netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == program.reference);
        let chip = symbol.map(|symbol| symbol.lib_id.to_uppercase()).unwrap_or_default();
        let (is_old, is_new) = (chip.contains("RP2040"), chip.contains("RP235"));
        if (is_old && image.family != Family::Rp2040) || (is_new && image.family != Family::Rp2350) {
            let chip = if is_old { "RP2040" } else { "RP2350" };
            let (file, family) = (program.file.display(), image.family.name());
            return Err(format!("{file} is for an {family}, and `{}` is an {chip}", program.reference));
        }
        Ok(Program { reference: program.reference.clone(), runs: Runs::Firmware(image) })
    };
    let mut programs = lowered.firmware.iter().map(program).collect::<Result<Vec<_>, String>>()?;
    let site = |program: &Program| {
        let chip = match &program.runs {
            Runs::Avr(board) => Some(Micro::Avr(board.chip)),
            Runs::Stm32(board) => Some(Micro::Stm32(board.chip)),
            Runs::Esp(board) => Some(Micro::Esp(board.chip)),
            _ => None,
        };
        Site { chip, ..program.reference.as_str().into() }
    };
    let mut chips: Vec<Site> = programs.iter().map(site).collect();
    for fpga in designs(lowered) {
        let port = |port: &cw_doc::fpga::Port| Port {
            name: port.name.clone(),
            pin: cw_doc::fpga::pin_of(lowered, fpga, port).unwrap_or_default(),
            clock: port.clock,
            up: port.pull == Some(Pull::Up),
            down: port.pull == Some(Pull::Down),
        };
        let ports: Vec<Port> = fpga.ports.iter().map(port).collect();
        let sources: Vec<PathBuf> = fpga.sources.iter().map(|(file, _)| file.clone()).collect();
        let design = Design::build(&sources, fpga.top.as_deref(), ports.clone(), &cache()?);
        let design = design.map_err(|why| format!("the design of {}: {why}", fpga.reference))?;
        programs.push(Program { reference: fpga.reference.clone(), runs: Runs::Design(design) });
        chips.push(Site { reference: fpga.reference.clone(), ports: Some(ports), is_model: false, chip: None });
    }
    for behaviour in &lowered.behaviours {
        let (model, ports) = model(lowered, netlist, behaviour)?;
        programs.push(Program { reference: behaviour.reference.clone(), runs: Runs::Model(Box::new(model)) });
        chips.push(Site { reference: behaviour.reference.clone(), ports: Some(ports), is_model: true, chip: None });
    }
    let circuit = Circuit::new(netlist, &lowered.library, &chips)?;
    Ok(Boards { circuit, programs, analog: analog(lowered, netlist) })
}

impl Boards {
    /// Starts all chips. With `trace` all that their pins do is kept.
    pub fn start(&self, trace: bool) -> Result<Cosim, String> {
        Cosim::new(self.circuit.clone(), &self.programs, self.analog.as_ref(), trace)
    }

    /// The models of chips, by the chip.
    pub fn models(&self) -> impl Iterator<Item = (&str, &Model)> {
        self.programs.iter().filter_map(|program| match &program.runs {
            Runs::Model(model) => Some((program.reference.as_str(), model.as_ref())),
            _ => None,
        })
    }

    pub(crate) fn model(&self, chip: &str) -> Option<&Model> {
        self.models().find(|(reference, _)| *reference == chip).map(|(_, model)| model)
    }

    /// The volts of a high level on a net that a chip with firmware is on.
    pub(crate) fn logic(&self, net: &str) -> Option<f64> {
        self.circuit.logic(self.circuit.net(net)?)
    }

    pub(crate) fn player(&self, stimulus: &Stimulus, stop: f64) -> Result<Player, String> {
        let mut player = Player {
            cosim: self.start(true)?,
            deeds: Vec::new(),
            stop: time(stop),
            played: Played::default(),
        };
        player.add(stimulus, 0.0);
        Ok(player)
    }
}

/// Something done to the circuit.
#[derive(Debug, Clone, PartialEq)]
enum Deed {
    Contact(String, bool),
    Set(String, f64),
    Feel(String, String, f64),
    Drive(String, f64),
    Hurt { reference: String, short: bool },
    Send(String, String),
}

/// Where a check looks for its text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum On {
    Console,
    Bus,
}

/// What a run of the firmware has given.
#[derive(Default)]
pub(crate) struct Played {
    /// What each chip said, and when.
    said: Vec<(f64, String, Vec<u8>)>,
    /// The transfers that each chip on a bus had, and until when.
    passed: Vec<(f64, String, Vec<u8>)>,
    /// When a chip crashed, and how.
    pub stopped: Vec<(f64, String, String)>,
    pub pins: Vec<PinSource>,
    /// What the firmware and the board do not agree on.
    pub troubles: Vec<String>,
}

impl Played {
    /// Looks for a text in what a chip said, or on its bus, until a time, after so many
    /// bytes. Gives the bytes until its end and when that was said, or else
    /// what was said instead.
    pub fn find(&self, on: On, chip: &str, from: usize, until: f64, wanted: &str) -> Result<(usize, f64), String> {
        let mut all = Vec::new();
        // The numbers on a bus are written small.
        let small = wanted.to_lowercase();
        let (source, wanted) = match on {
            On::Console => (&self.said, wanted),
            On::Bus => (&self.passed, small.as_str()),
        };
        let theirs = source.iter().filter(|(at, who, _)| who == chip && *at <= until * (1.0 + 1e-9));
        for (at, _, bytes) in theirs {
            // The text may have begun in what came before.
            let start = from.max((all.len() + 1).saturating_sub(wanted.len())).min(all.len() + bytes.len());
            all.extend(bytes);
            if from > all.len() {
                continue;
            }
            if let Some(place) = place(&all[start..], wanted.as_bytes()) {
                return Ok((start + place + wanted.len(), *at));
            }
        }
        let rest = String::from_utf8_lossy(&all[from.min(all.len())..]).into_owned();
        let more = if from > 0 { " more" } else { "" };
        Err(match rest.trim().lines().last() {
            None if on == On::Bus => format!("there was no{more} transfer"),
            None => format!("it said nothing{more}"),
            Some(last) => {
                let short: String = last.chars().take(60).collect();
                match on {
                    On::Console => format!("the last it said was {short:?}"),
                    On::Bus => format!("the last transfer was {short:?}"),
                }
            }
        })
    }
}

fn place(text: &[u8], wanted: &[u8]) -> Option<usize> {
    if wanted.is_empty() {
        return Some(0);
    }
    text.windows(wanted.len()).position(|part| part == wanted)
}

/// The firmware on the time line of one test.
pub(crate) struct Player {
    cosim: Cosim,
    /// By time, the next one last.
    deeds: Vec<(u64, Deed)>,
    stop: u64,
    played: Played,
}

impl Player {
    pub fn now(&self) -> f64 {
        seconds(self.cosim.now())
    }

    fn put(&mut self, at: f64, deed: Deed) {
        let at = time(at);
        if at <= self.stop {
            // Of those at one time the later added comes later.
            let place = self.deeds.partition_point(|known| known.0 > at);
            self.deeds.insert(place, (at, deed));
        }
    }

    pub fn send(&mut self, at: f64, chip: &str, text: &str) {
        self.put(at, Deed::Send(chip.into(), text.into()));
    }

    /// Adds what a test does from a time on.
    pub fn add(&mut self, stimulus: &Stimulus, from: f64) {
        for (reference, steps) in &stimulus.contacts {
            for (at, closed) in steps.iter().filter(|(at, _)| *at >= from) {
                self.put(*at, Deed::Contact(reference.clone(), *closed > 0.5));
            }
        }
        for (reference, steps) in &stimulus.settings {
            for (at, value) in steps.iter().filter(|(at, _)| *at >= from) {
                self.put(*at, Deed::Set(reference.clone(), *value));
            }
        }
        for ((chip, input), steps) in &stimulus.senses {
            for (at, value) in steps.iter().filter(|(at, _)| *at >= from) {
                self.put(*at, Deed::Feel(chip.clone(), input.clone(), *value));
            }
        }
        let stop = seconds(self.stop);
        for (net, drives) in &stimulus.drives {
            for (index, (at, signal)) in drives.iter().enumerate() {
                let end = drives.get(index + 1).map_or(stop, |next| next.0);
                for (at, volts) in sampled(signal, *at, end) {
                    self.put(at, Deed::Drive(net.clone(), volts));
                }
            }
        }
        for (parts, short) in [(&stimulus.open, false), (&stimulus.short, true)] {
            for (reference, at) in parts {
                self.put(*at, Deed::Hurt { reference: reference.clone(), short });
            }
        }
    }

    /// Runs on a little. Says whether there is more to come.
    pub fn step(&mut self) -> Result<bool, String> {
        let now = self.cosim.now();
        while self.deeds.last().is_some_and(|deed| deed.0 <= now) {
            match self.deeds.pop().map(|deed| deed.1) {
                Some(Deed::Contact(reference, closed)) => self.cosim.contact(&reference, closed),
                Some(Deed::Set(reference, value)) => self.cosim.set(&reference, value),
                Some(Deed::Feel(chip, input, value)) => {
                    self.cosim.feel(&chip, &input, value);
                }
                Some(Deed::Drive(net, volts)) => self.cosim.drive(&net, volts),
                Some(Deed::Hurt { reference, short }) => self.cosim.hurt(&reference, short),
                Some(Deed::Send(chip, text)) => self.cosim.send(&chip, format!("{text}\n").as_bytes()),
                None => {}
            }
        }
        if now >= self.stop {
            return Ok(false);
        }
        let next = self.deeds.last().map_or(self.stop, |deed| deed.0);
        self.cosim.run((now + LOOK).min(next).min(self.stop))?;
        let at = self.now();
        self.played.said.extend(self.cosim.said().into_iter().map(|said| (at, said.reference, said.bytes)));
        self.played.passed.extend(self.cosim.passed().into_iter().map(|(chip, text)| (at, chip, text.into_bytes())));
        for trouble in self.cosim.troubles() {
            match trouble.kind {
                TroubleKind::Stopped | TroubleKind::Crashed => self.played.stopped.push((seconds(trouble.at), trouble.reference, trouble.text)),
                _ => self.played.troubles.push(trouble.text),
            }
        }
        Ok(true)
    }

    /// Whether a chip has said something since a time, or its bus had it.
    pub fn said(&self, on: On, chip: &str, since: f64, wanted: &str) -> bool {
        let source = if on == On::Bus { &self.played.passed } else { &self.played.said };
        let before = source.iter().filter(|(at, who, _)| who == chip && *at < since);
        let before = before.map(|(_, _, bytes)| bytes.len()).sum();
        self.played.find(on, chip, before, f64::INFINITY, wanted).is_ok()
    }

    /// Whether a net has had such a voltage since a time.
    pub fn was(&self, net: &str, since: f64, right: impl Fn(f64) -> bool) -> bool {
        let Some(trace) = self.cosim.trace(net) else { return false };
        let from = trace.partition_point(|(at, _)| *at <= since).saturating_sub(1);
        trace[from..].iter().any(|(_, volts)| volts.is_some_and(&right))
    }

    pub fn done(mut self) -> Played {
        let sources = self.cosim.sources().into_iter();
        self.played.pins = sources.map(|(net, volts, ohms)| PinSource { net, volts, ohms }).collect();
        self.played
    }
}

/// A signal as steps, from `from` until `end`.
fn sampled(signal: &Signal, from: f64, end: f64) -> Steps {
    let mut steps = Steps::new();
    match signal {
        Signal::Pwm { frequency, duty, high } if (0.0..1.0).contains(duty) && *duty > 0.0 => {
            for round in 0..((end - from) * frequency).ceil() as u64 {
                let at = from + round as f64 / frequency;
                steps.extend([(at, *high), (at + duty / frequency, 0.0)]);
            }
        }
        Signal::Pwm { duty, high, .. } => steps.push((from, duty.round() * high)),
        Signal::Sine { frequency, amplitude, offset } => {
            for point in 0..((end - from) * frequency * POINTS).ceil() as u64 {
                let part = point as f64 / POINTS;
                steps.push((from + part / frequency, offset + amplitude * (std::f64::consts::TAU * part).sin()));
            }
        }
        Signal::Points(points) => {
            for pair in points.windows(2) {
                let ((start, a), (stop, b)) = (pair[0], pair[1]);
                let count = if a == b || stop - start < 1e-6 { 1.0 } else { POINTS };
                steps.extend((0..count as u32).map(|index| {
                    let part = f64::from(index) / count;
                    (from + start + part * (stop - start), a + part * (b - a))
                }));
            }
            steps.extend(points.last().map(|(at, volts)| (from + at, *volts)));
        }
    }
    steps.retain(|(at, _)| *at < end || *at == from);
    steps
}

/// Adds what was done at `now` to what is planned: what the plan has for later
/// still comes.
pub(crate) fn merge(into: &mut Stimulus, done: Stimulus, now: f64) {
    let steps = |into: &mut Steps, done: Steps| {
        into.extend(done.into_iter().filter(|(at, _)| *at >= now));
        into.sort_by(|a, b| a.0.total_cmp(&b.0));
    };
    for (reference, done) in done.contacts {
        // It has what was planned until then as well.
        let known = into.contacts.entry(reference).or_insert_with(|| vec![(0.0, 0.0)]);
        known.retain(|step| step.0 < now || !done.contains(step));
        steps(known, done);
    }
    for (reference, done) in done.settings {
        let first = done[0];
        steps(into.settings.entry(reference).or_insert_with(|| vec![first]), done);
    }
    for (input, done) in done.senses {
        steps(into.senses.entry(input).or_default(), done);
    }
    for (net, done) in done.drives {
        let known = into.drives.entry(net).or_default();
        known.extend(done);
        known.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    for (reference, at) in done.open {
        into.open.entry(reference).or_insert(at);
    }
    for (reference, at) in done.short {
        into.short.entry(reference).or_insert(at);
    }
}
