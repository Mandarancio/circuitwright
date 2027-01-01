//! What the nets make of the levels on them: voltages, worked out from
//! resistors, contacts, lights, diodes and transistors as if nothing took
//! time. Capacitors and parts with models of their own are not in it.

use std::collections::BTreeMap;

use cw_core::schematic::SymbolInstance;
use cw_kicad::sch::LibSymbol;
use cw_netlist::Netlist;

/// What the output of a chip is like, and its own pull-ups and pull-downs.
pub(crate) const OUTPUT: f64 = 40.0;
pub(crate) const PULL: f64 = 50e3;
/// A closed contact, or a wire across a part.
const CLOSED: f64 = 0.05;
/// Holds a net that nothing holds, so that the sums have a result.
const LEAK: f64 = 1e-9;
/// Voltages closer than this are the same.
const SAME: f64 = 1e-3;

/// A pin of a chip that runs firmware.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ChipPin {
    /// The number that the firmware calls it by.
    pub gpio: u8,
    pub net: usize,
    /// As in the code: `U3.GPIO14`.
    pub name: String,
}

/// A chip that runs a program.
#[derive(Debug, Clone, PartialEq)]
pub struct Site {
    pub reference: String,
    /// The ports of an FPGA's design, as the engine numbers them. The pins of
    /// a microcontroller say by their names which they are.
    pub ports: Option<Vec<crate::design::Port>>,
    /// It is a model: its supply may have any of the usual names.
    pub is_model: bool,
    /// It is one of a family with many, whose pins have names of their own.
    pub chip: Option<Micro>,
}

impl From<&str> for Site {
    fn from(reference: &str) -> Site {
        Site { reference: reference.into(), ports: None, is_model: false, chip: None }
    }
}

/// A chip as the circuit sees it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Chip {
    pub reference: String,
    pub pins: Vec<ChipPin>,
    /// The net on which a low level holds the chip in reset.
    pub reset: Option<usize>,
    /// The volts of a high level.
    pub volts: f64,
    /// The volts at which its analog inputs are full.
    pub full: f64,
    /// The GPIO of a light that is on the module itself.
    pub light: Option<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Kind {
    Resistor,
    Contact,
    /// Lets current through one way, from its first end.
    Diode { drop: f64 },
    /// From the collector to the emitter of the transistor whose base is the
    /// diode of that number.
    Collector { base: usize },
}

#[derive(Debug, Clone)]
struct Element {
    part: usize,
    kind: Kind,
    ends: [usize; 2],
    ohms: f64,
    conducts: bool,
}

#[derive(Debug, Clone)]
struct Part {
    reference: String,
    elements: Vec<usize>,
    /// The whole track of a potentiometer, and where it stands, 0 to 1.
    track: Option<f64>,
    at: f64,
    is_light: bool,
    is_contact: bool,
    open: bool,
    short: bool,
    closed: bool,
}

/// A source at a net: the output of a chip, a pull, or what a test drives.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Source {
    pub volts: f64,
    pub ohms: f64,
}

#[derive(Debug, Clone)]
struct Net {
    name: String,
    /// The volts of a supply.
    supply: Option<f64>,
    /// What a test drives it to.
    driven: Option<f64>,
    /// Those of the chips, by their pin.
    sources: Vec<((usize, u8), Source)>,
    volts: Option<f64>,
    /// What ngspice makes of it, when it is one of its nets.
    analog: Option<f64>,
    group: usize,
    /// Whether all on it is known here, so that nothing else can hold it.
    known: bool,
    pins: usize,
}

impl Net {
    fn held(&self) -> Option<f64> {
        self.driven.or(self.supply)
    }
}

/// How bright a light is: the current through it, in amperes.
#[derive(Debug, Clone, PartialEq)]
pub struct Lamp {
    pub reference: String,
    pub amps: f64,
}

/// The nets and what joins them.
#[derive(Debug, Clone)]
pub struct Circuit {
    nets: Vec<Net>,
    elements: Vec<Element>,
    parts: Vec<Part>,
    /// The nets that can have to do with each other, supplies left out.
    groups: Vec<Vec<usize>>,
    /// The elements at each group.
    joined: Vec<Vec<usize>>,
    pub(crate) chips: Vec<Chip>,
}

pub(crate) fn property<'a>(symbol: &'a SymbolInstance, name: &str) -> Option<&'a str> {
    symbol.properties.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
}

fn quantity(text: &str) -> Option<f64> {
    cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0)).map(|value| value.scaled())
}

/// The GPIO that a pin is, by its name: `GPIO26/ADC0`, `GP4`.
fn gpio_of(name: &str) -> Option<u8> {
    let rest = name.strip_prefix("GPIO").or_else(|| name.strip_prefix("GP"))?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    rest[..digits].parse().ok().filter(|gpio| *gpio < 64)
}

impl Circuit {
    /// The circuit around the chips named in `running`.
    pub fn new(netlist: &Netlist, library: &[LibSymbol], running: &[Site]) -> Result<Circuit, String> {
        let supplies: BTreeMap<&str, f64> = netlist
            .symbols
            .iter()
            .filter(|symbol| symbol.lib_id.ends_with(":PWR_FLAG"))
            .filter_map(|flag| Some((property(flag, "Value")?, property(flag, "Voltage")?.parse().ok()?)))
            .collect();
        let mut nets: Vec<Net> = netlist
            .nets
            .iter()
            .map(|net| Net {
                supply: match net.name.as_str() {
                    "GND" => Some(0.0),
                    name => supplies.get(name).copied(),
                },
                name: net.name.clone(),
                driven: None,
                sources: Vec::new(),
                volts: None,
                analog: None,
                group: usize::MAX,
                known: true,
                pins: net.pins.len(),
            })
            .collect();
        let mut on: BTreeMap<uuid::Uuid, BTreeMap<&str, usize>> = BTreeMap::new();
        for (index, net) in netlist.nets.iter().enumerate() {
            for pin in &net.pins {
                on.entry(pin.symbol).or_default().insert(&pin.number, index);
            }
        }
        let mut circuit =
            Circuit { nets: Vec::new(), elements: Vec::new(), parts: Vec::new(), groups: Vec::new(), joined: Vec::new(), chips: Vec::new() };
        for symbol in netlist.symbols.iter().filter(|symbol| !symbol.dnp) {
            let reference = property(symbol, "Reference").unwrap_or_default().to_string();
            let Some(pins) = on.get(&symbol.uuid) else { continue };
            if let Some(site) = running.iter().find(|site| site.reference == reference) {
                let drawn = library.iter().find(|known| known.lib_id == symbol.lib_id);
                let drawn = drawn.ok_or_else(|| format!("the pins of `{reference}` are not known"))?;
                circuit.chips.push(chip(site, drawn, pins, &mut nets));
                continue;
            }
            if !circuit.add(symbol, reference, pins) {
                pins.values().for_each(|net| nets[*net].known = false);
            }
        }
        if let Some(missing) = running.iter().find(|site| circuit.chips.iter().all(|chip| chip.reference != site.reference)) {
            return Err(format!("there is no `{}` on the board", missing.reference));
        }
        circuit.nets = nets;
        circuit.group();
        (0..circuit.groups.len()).for_each(|group| {
            circuit.solve(group);
        });
        Ok(circuit)
    }

    /// Adds a part, or says that it is not one of those known here.
    fn add(&mut self, symbol: &SymbolInstance, reference: String, pins: &BTreeMap<&str, usize>) -> bool {
        let id = symbol.lib_id.rsplit(':').next().unwrap_or_default();
        let pin = |number: &str| pins.get(number).copied();
        let value = property(symbol, "Value").and_then(quantity);
        let part = self.parts.len();
        let own_model = property(symbol, "Sim.Name").is_some();
        let mut elements = Vec::new();
        let mut join = |kind: Kind, ends: [Option<usize>; 2], ohms: f64| {
            if let [Some(from), Some(to)] = ends {
                elements.push(Element { part, kind, ends: [from, to], ohms, conducts: kind == Kind::Resistor });
            }
        };
        let mut track = None;
        let mut at = 0.5;
        match id {
            "R" => match value {
                Some(ohms) => join(Kind::Resistor, [pin("1"), pin("2")], ohms.max(CLOSED)),
                None => return false,
            },
            "R_Pack04" => match value {
                Some(ohms) => {
                    for (from, to) in [("1", "8"), ("2", "7"), ("3", "6"), ("4", "5")] {
                        join(Kind::Resistor, [pin(from), pin(to)], ohms.max(CLOSED));
                    }
                }
                None => return false,
            },
            "R_Potentiometer" => {
                let Some(ohms) = value else { return false };
                track = Some(ohms);
                at = property(symbol, "position").and_then(quantity).unwrap_or(0.5).clamp(0.0, 1.0);
                join(Kind::Resistor, [pin("1"), pin("2")], ohms * at.max(1e-3));
                join(Kind::Resistor, [pin("2"), pin("3")], ohms * (1.0 - at).max(1e-3));
            }
            "L" => join(Kind::Resistor, [pin("1"), pin("2")], CLOSED),
            "SW_Push" | "SW_SPST" => join(Kind::Contact, [pin("1"), pin("2")], CLOSED),
            // Pin 1 is the cathode.
            "LED" => join(Kind::Diode { drop: 1.8 }, [pin("2"), pin("1")], 10.0),
            "D" => join(Kind::Diode { drop: 0.6 }, [pin("2"), pin("1")], 1.0),
            "D_Schottky" => join(Kind::Diode { drop: 0.3 }, [pin("2"), pin("1")], 1.0),
            // Base 2, collector 1, emitter 3.
            "Q_NPN" => {
                let base = self.elements.len();
                if pin("2").is_none() || pin("3").is_none() {
                    return true;
                }
                join(Kind::Diode { drop: 0.65 }, [pin("2"), pin("3")], 1.0);
                join(Kind::Collector { base }, [pin("1"), pin("3")], 1.0);
            }
            // They pass no current for long, and nothing is known to hold.
            "C" | "GND" | "PWR_FLAG" => return true,
            // What is plugged in is not on the board.
            _ if id.starts_with("Conn_") => return false,
            _ => return false,
        }
        let numbers = self.elements.len()..self.elements.len() + elements.len();
        self.elements.extend(elements);
        self.parts.push(Part {
            reference,
            elements: numbers.collect(),
            track,
            at,
            is_light: id == "LED",
            is_contact: matches!(id, "SW_Push" | "SW_SPST"),
            open: false,
            short: false,
            closed: false,
        });
        !own_model
    }

    /// Finds the nets that can have to do with each other. A supply is what it
    /// is, whatever hangs on it.
    fn group(&mut self) {
        let mut group: Vec<usize> = (0..self.nets.len()).collect();
        fn root(group: &mut [usize], mut at: usize) -> usize {
            while group[at] != at {
                group[at] = group[group[at]];
                at = group[at];
            }
            at
        }
        for element in &self.elements {
            let [from, to] = element.ends;
            if self.nets[from].supply.is_none() && self.nets[to].supply.is_none() {
                let (from, to) = (root(&mut group, from), root(&mut group, to));
                group[from] = to;
            }
            // The base says what the collector does.
            if let Kind::Collector { base } = element.kind {
                let base = self.elements[base].ends[0];
                if self.nets[from].supply.is_none() && self.nets[base].supply.is_none() {
                    let (from, base) = (root(&mut group, from), root(&mut group, base));
                    group[from] = base;
                }
            }
        }
        let mut numbers = BTreeMap::new();
        for net in 0..self.nets.len() {
            let number = *numbers.entry(root(&mut group, net)).or_insert(self.groups.len());
            if number == self.groups.len() {
                self.groups.push(Vec::new());
            }
            self.groups[number].push(net);
            self.nets[net].group = number;
        }
        self.joined = vec![Vec::new(); self.groups.len()];
        for (index, element) in self.elements.iter().enumerate() {
            // It belongs to the end that is no supply.
            let [from, to] = element.ends;
            let end = if self.nets[from].supply.is_none() { from } else { to };
            self.joined[self.nets[end].group].push(index);
        }
    }

    fn passes(&self, element: &Element) -> Option<f64> {
        let part = &self.parts[element.part];
        if part.open {
            return None;
        }
        match element.kind {
            Kind::Resistor => Some(element.ohms),
            Kind::Contact => part.closed.then_some(element.ohms),
            _ => element.conducts.then_some(element.ohms),
        }
    }

    /// Works out a group anew. Says which nets have changed.
    pub(crate) fn solve(&mut self, group: usize) -> Vec<usize> {
        let nets = self.groups[group].clone();
        let elements = self.joined[group].clone();
        let free: Vec<usize> = nets.iter().copied().filter(|net| self.nets[*net].held().is_none()).collect();
        let row = |net: usize| free.iter().position(|free| *free == net);
        let mut volts: BTreeMap<usize, f64> = BTreeMap::new();
        // Diodes and transistors conduct or not by the voltages, and the
        // other way round: until both agree.
        for _ in 0..4 * elements.len() + 4 {
            let size = free.len();
            let mut sums = vec![vec![0.0; size + 1]; size];
            for (index, net) in free.iter().enumerate() {
                sums[index][index] += LEAK;
                for (_, source) in &self.nets[*net].sources {
                    sums[index][index] += 1.0 / source.ohms;
                    sums[index][size] += source.volts / source.ohms;
                }
            }
            for index in &elements {
                let element = &self.elements[*index];
                let drop = match element.kind {
                    Kind::Diode { drop } => drop,
                    _ => 0.0,
                };
                let short = self.parts[element.part].short.then_some((CLOSED, 0.0));
                for (ohms, drop) in self.passes(element).map(|ohms| (ohms, drop)).into_iter().chain(short) {
                    let [from, to] = element.ends;
                    for (this, other, drop) in [(from, to, drop), (to, from, -drop)] {
                        let Some(at) = row(this) else { continue };
                        sums[at][at] += 1.0 / ohms;
                        sums[at][size] += drop / ohms;
                        match row(other) {
                            Some(other) => sums[at][other] -= 1.0 / ohms,
                            None => sums[at][size] += self.nets[other].held().unwrap_or(0.0) / ohms,
                        }
                    }
                }
            }
            let found = eliminate(sums);
            volts = free.iter().copied().zip(found).collect();
            let at = |net: usize| volts.get(&net).copied().or(self.nets[net].held()).unwrap_or(0.0);
            let turned = elements.iter().copied().find(|index| {
                let element = &self.elements[*index];
                let across = at(element.ends[0]) - at(element.ends[1]);
                let should = match element.kind {
                    Kind::Diode { drop } => across > drop,
                    Kind::Collector { base } => self.elements[base].conducts && !self.parts[element.part].open && across > 0.0,
                    _ => element.conducts,
                };
                should != element.conducts
            });
            match turned {
                Some(index) => self.elements[index].conducts = !self.elements[index].conducts,
                None => break,
            }
        }
        let held = self.reached(&nets, &elements);
        let mut changed = Vec::new();
        for net in nets {
            let now = match self.nets[net].held() {
                Some(volts) => Some(volts),
                None => volts.get(&net).copied().filter(|_| held.contains(&net)),
            };
            let before = self.nets[net].volts;
            let same = match (before, now) {
                (Some(before), Some(now)) => (before - now).abs() < SAME,
                (None, None) => true,
                _ => false,
            };
            if !same {
                self.nets[net].volts = now;
                if self.nets[net].analog.is_none() {
                    changed.push(net);
                }
            }
        }
        changed
    }

    /// The nets that something holds: a supply or a source, if only through
    /// a resistor.
    fn reached(&self, nets: &[usize], elements: &[usize]) -> Vec<usize> {
        let holds = |net: &usize| self.nets[*net].held().is_some() || !self.nets[*net].sources.is_empty();
        let mut held: Vec<usize> = nets.iter().copied().filter(holds).collect();
        loop {
            let before = held.len();
            for element in elements.iter().map(|index| &self.elements[*index]) {
                if self.passes(element).is_none() && !self.parts[element.part].short {
                    continue;
                }
                let is_held = element.ends.map(|net| held.contains(&net) || self.nets[net].held().is_some());
                match is_held {
                    [true, false] => held.push(element.ends[1]),
                    [false, true] => held.push(element.ends[0]),
                    _ => {}
                }
            }
            if held.len() == before {
                return held;
            }
        }
    }

    pub fn net(&self, name: &str) -> Option<usize> {
        self.nets.iter().position(|net| net.name == name)
    }

    pub fn nets(&self) -> impl Iterator<Item = &str> {
        self.nets.iter().map(|net| net.name.as_str())
    }

    /// The volts of a high level on a net, by the chip that is on it.
    pub fn logic(&self, net: usize) -> Option<f64> {
        self.chips.iter().find(|chip| chip.pins.iter().any(|pin| pin.net == net)).map(|chip| chip.volts)
    }

    /// The voltage of a net, or none when nothing holds it.
    pub fn volts(&self, net: usize) -> Option<f64> {
        self.nets[net].analog.or(self.nets[net].volts)
    }

    /// Gives a net the voltage that ngspice has for it. Says whether that is
    /// another.
    pub(crate) fn measured(&mut self, net: usize, volts: f64) -> bool {
        // Compared with what was told last, so that a slow change is told too.
        let is_new = self.nets[net].analog.is_none_or(|before| (before - volts).abs() >= SAME);
        if is_new {
            self.nets[net].analog = Some(volts);
        }
        is_new
    }

    pub(crate) fn group_of(&self, net: usize) -> usize {
        self.nets[net].group
    }

    /// Whether nothing holds a net, though all on it is known.
    pub(crate) fn floats(&self, net: usize) -> bool {
        let net = &self.nets[net];
        net.volts.is_none() && net.analog.is_none() && net.known && net.pins > 1
    }

    /// Puts a source at a net for a pin of a chip, in place of the one that
    /// was there. Says whether that is something new.
    pub(crate) fn put(&mut self, net: usize, pin: (usize, u8), source: Option<Source>) -> bool {
        let sources = &mut self.nets[net].sources;
        let at = sources.iter().position(|known| known.0 == pin);
        if at.map(|at| sources[at].1) == source {
            return false;
        }
        match (at, source) {
            (Some(at), Some(source)) => sources[at].1 = source,
            (Some(at), None) => drop(sources.remove(at)),
            (None, Some(source)) => sources.push((pin, source)),
            (None, None) => {}
        }
        true
    }

    /// The other outputs right at a net.
    pub(crate) fn outputs(&self, net: usize) -> impl Iterator<Item = ((usize, u8), f64)> {
        self.nets[net].sources.iter().filter(|(_, source)| source.ohms <= OUTPUT).map(|(pin, source)| (*pin, source.volts))
    }

    pub(crate) fn is_supply(&self, net: usize) -> Option<(&str, f64)> {
        Some((&self.nets[net].name, self.nets[net].supply?))
    }

    fn part_mut(&mut self, reference: &str) -> Option<&mut Part> {
        self.parts.iter_mut().find(|part| part.reference == reference)
    }

    fn groups_at(&self, reference: &str) -> Vec<usize> {
        let part = self.parts.iter().find(|part| part.reference == reference);
        let ends = part.into_iter().flat_map(|part| &part.elements).flat_map(|index| self.elements[*index].ends);
        let mut groups: Vec<usize> = ends.map(|net| self.nets[net].group).collect();
        groups.sort_unstable();
        groups.dedup();
        groups
    }

    /// Closes or opens a button or switch. Each change says which groups of
    /// nets to work out anew.
    pub(crate) fn contact(&mut self, reference: &str, closed: bool) -> Vec<usize> {
        match self.part_mut(reference) {
            Some(part) if part.is_contact && part.closed != closed => part.closed = closed,
            _ => return Vec::new(),
        }
        self.groups_at(reference)
    }

    /// The ohms of a resistor, or where a potentiometer stands, 0 to 1.
    pub(crate) fn set(&mut self, reference: &str, value: f64) -> Vec<usize> {
        let Some(part) = self.part_mut(reference) else { return Vec::new() };
        let (track, elements) = (part.track, part.elements.clone());
        part.at = value.clamp(0.0, 1.0);
        match (track, elements[..].len()) {
            (Some(track), 2) => {
                let at = value.clamp(0.0, 1.0);
                self.elements[elements[0]].ohms = track * at.max(1e-3);
                self.elements[elements[1]].ohms = track * (1.0 - at).max(1e-3);
            }
            (None, 1) => self.elements[elements[0]].ohms = value.max(CLOSED),
            _ => return Vec::new(),
        }
        self.groups_at(reference)
    }

    pub(crate) fn hurt(&mut self, reference: &str, short: bool) -> Vec<usize> {
        match self.part_mut(reference) {
            Some(part) if short => part.short = true,
            Some(part) => part.open = true,
            None => return Vec::new(),
        }
        self.groups_at(reference)
    }

    /// Holds a net at a voltage, as a test does.
    pub(crate) fn drive(&mut self, net: usize, volts: f64) -> Vec<usize> {
        if self.nets[net].driven == Some(volts) {
            return Vec::new();
        }
        self.nets[net].driven = Some(volts);
        let mut groups = vec![self.nets[net].group];
        // All that hangs on a supply.
        for (group, elements) in self.joined.iter().enumerate() {
            if elements.iter().any(|index| self.elements[*index].ends.contains(&net)) {
                groups.push(group);
            }
        }
        groups.sort_unstable();
        groups.dedup();
        groups
    }

    /// The buttons and switches, and whether each is closed.
    pub fn contacts(&self) -> impl Iterator<Item = (&str, bool)> {
        self.parts.iter().filter(|part| part.is_contact).map(|part| (part.reference.as_str(), part.closed))
    }

    /// The potentiometers and where each stands, 0 to 1.
    pub fn pots(&self) -> impl Iterator<Item = (&str, f64)> {
        self.parts.iter().filter(|part| part.track.is_some()).map(|part| (part.reference.as_str(), part.at))
    }

    /// The lights and what flows through each now.
    pub(crate) fn lamps(&self) -> impl Iterator<Item = (&str, f64)> {
        self.parts.iter().filter(|part| part.is_light).map(|part| {
            let amps = part.elements.iter().map(|index| {
                let element = &self.elements[*index];
                let across = element.ends.map(|net| self.volts(net).unwrap_or(0.0));
                match (element.kind, self.passes(element)) {
                    (Kind::Diode { drop }, Some(ohms)) => ((across[0] - across[1] - drop) / ohms).max(0.0),
                    _ => 0.0,
                }
            });
            (part.reference.as_str(), amps.sum())
        })
    }
}

/// A microcontroller of a family with many, each with its own pins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Micro {
    Avr(crate::avr::Chip),
    Stm32(crate::stm32::Chip),
    Esp(crate::esp::Chip),
}

impl Micro {
    /// The chip that a part is, by the name of its symbol or its value.
    pub fn of(name: &str) -> Option<Micro> {
        crate::avr::Chip::of(name).map(Micro::Avr).or_else(|| crate::stm32::Chip::of(name).map(Micro::Stm32)).or_else(|| crate::esp::Chip::of(name).map(Micro::Esp))
    }

    pub fn name(&self) -> &'static str {
        match self {
            Micro::Avr(chip) => chip.name,
            Micro::Stm32(chip) => chip.name(),
            Micro::Esp(chip) => chip.name(),
        }
    }

    /// The number of a pin and what it is called, by its name in a symbol.
    pub fn pin(&self, name: &str) -> Option<(u8, String)> {
        match self {
            Micro::Avr(chip) => chip.pin(name),
            Micro::Stm32(chip) => chip.pin(name),
            Micro::Esp(chip) => chip.pin(name),
        }
    }

    fn light(&self) -> Option<u8> {
        match self {
            Micro::Avr(chip) => chip.light(),
            Micro::Stm32(_) | Micro::Esp(_) => None,
        }
    }
}

fn chip(site: &Site, drawn: &LibSymbol, pins: &BTreeMap<&str, usize>, nets: &mut [Net]) -> Chip {
    let reference = site.reference.clone();
    let named = drawn.pins.iter().filter_map(|pin| Some((pin.name.as_str(), *pins.get(pin.number.as_str())?)));
    let named: Vec<(&str, usize)> = named.collect();
    let plain = |name: &str| name.replace("~{", "").replace('}', "").to_uppercase();
    let is_module = drawn.lib_id.to_lowercase().contains("pico");
    let is_arduino = matches!(site.chip, Some(Micro::Avr(chip)) if chip.is_arduino);
    // The regulators of a module make the supplies themselves.
    for (_, net) in named.iter().filter(|(name, _)| (is_module || is_arduino) && *name == "3V3") {
        nets[*net].supply.get_or_insert(3.3);
    }
    for (_, net) in named.iter().filter(|(name, _)| is_arduino && ["+5V", "5V"].contains(name)) {
        nets[*net].supply.get_or_insert(5.0);
    }
    // `VDD_SB` of a GateMate.
    let is_side = |name: &str| name.strip_prefix("VDD_").is_some_and(|side| side.len() == 2 && side.starts_with(['N', 'E', 'S', 'W']));
    let is_io = |name: &str| ["IOVDD", "3V3", "VDDIO", "VDD_IO", "VIO", "VLOGIC"].contains(&name) || name.starts_with("VCCIO") || name.starts_with("VCCO") || is_side(name);
    let is_any = |name: &str| ["VDD", "VCC", "VS", "V+", "DVDD", "AVDD", "VIN", "VDD_3V3"].contains(&name);
    let supply = |is: &dyn Fn(&str) -> bool| {
        let supplies = named.iter().filter(|(name, _)| is(&plain(name))).filter_map(|(_, net)| nets[*net].supply);
        supplies.into_iter().find(|volts| *volts > 0.0)
    };
    let volts = match site.chip {
        // The 3.3 volts on an Arduino are not the chip's.
        Some(_) if is_arduino => Some(5.0),
        Some(Micro::Stm32(_)) => supply(&|name| name.starts_with("VDD") && name != "VDDA"),
        Some(Micro::Avr(_)) => supply(&|name| name == "VCC"),
        Some(Micro::Esp(_)) => supply(&|name| name.starts_with("VDD") || ["3V3", "VCC"].contains(&name)),
        None => supply(&is_io).or_else(|| supply(&is_any).filter(|_| site.is_model)),
    };
    let is_reference = |name: &str| ["ADC_VREF", "ADC_AVDD", "VREF", "VREF+", "VDDA", "AREF"].contains(&name);
    let full = supply(&is_reference);
    let reset = named.iter().find(|(name, _)| ["RUN", "RESET", "NRST", "CRESET", "CRESET_B", "PROGRAMN", "PROGRAM", "PROGRAM_B_0", "RECONFIG_N"].iter().chain(if matches!(site.chip, Some(Micro::Esp(_))) { &["EN", "CHIP_EN", "CHIP_PU"][..] } else { &[] }).any(|known| plain(name).split('/').any(|word| word == *known)));
    let mut found: Vec<ChipPin> = Vec::new();
    if let Some(ports) = &site.ports {
        let on = ports.iter().enumerate().filter_map(|(index, port)| Some((index, port, *pins.get(port.pin.as_str())?)));
        found.extend(on.map(|(index, port, net)| ChipPin { gpio: index as u8, net, name: format!("{reference}.{}", port.name) }));
    }
    for (name, net) in named.iter().filter(|_| site.ports.is_none()) {
        if let Some(chip) = site.chip {
            if let Some((gpio, name)) = chip.pin(name).filter(|(gpio, _)| found.iter().all(|pin| pin.gpio != *gpio)) {
                found.push(ChipPin { gpio, net: *net, name: format!("{reference}.{name}") });
            }
            continue;
        }
        if let Some(gpio) = gpio_of(name).filter(|gpio| found.iter().all(|pin| pin.gpio != *gpio)) {
            found.push(ChipPin { gpio, net: *net, name: format!("{reference}.GPIO{gpio}") });
        }
    }
    let light = (is_module && !drawn.lib_id.to_lowercase().contains("pico_w")).then_some(25).or(site.chip.and_then(|chip| chip.light()));
    // What a model does at its reset is not known.
    let reset = reset.map(|(_, net)| *net).filter(|_| !site.is_model);
    Chip { reference, pins: found, reset, volts: volts.unwrap_or(3.3), full: full.or(volts).unwrap_or(3.3), light }
}

/// Solves linear equations, each with its result at the end.
fn eliminate(mut sums: Vec<Vec<f64>>) -> Vec<f64> {
    let size = sums.len();
    for step in 0..size {
        let best = (step..size).max_by(|a, b| sums[*a][step].abs().total_cmp(&sums[*b][step].abs())).unwrap_or(step);
        sums.swap(step, best);
        let (above, below) = sums.split_at_mut(step + 1);
        let pivot = &above[step];
        for line in below {
            let factor = line[step] / pivot[step];
            if factor != 0.0 {
                line.iter_mut().zip(pivot).skip(step).for_each(|(value, by)| *value -= factor * by);
            }
        }
    }
    let mut found = vec![0.0; size];
    for step in (0..size).rev() {
        let known: f64 = (step + 1..size).map(|other| sums[step][other] * found[other]).sum();
        found[step] = (sums[step][size] - known) / sums[step][step];
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn circuit(code: &str) -> Circuit {
        let lowered = cw_doc::lower(&cw_lang::parse(code).0).unwrap();
        Circuit::new(&lowered.netlist, &lowered.library, &[]).unwrap()
    }

    fn close(found: Option<f64>, wanted: f64) {
        assert!(found.is_some_and(|found| (found - wanted).abs() < 0.01), "{found:?}, not {wanted}");
    }

    #[test]
    fn a_name_tells_the_gpio() {
        assert_eq!(gpio_of("GPIO26/ADC0"), Some(26));
        assert_eq!(gpio_of("GPIO28_ADC2"), Some(28));
        assert_eq!(gpio_of("GP4"), Some(4));
        assert_eq!(gpio_of("GND"), None);
        assert_eq!(gpio_of("GPIO"), None);
    }

    #[test]
    fn a_button_pulls_its_net_down() {
        let mut circuit = circuit("VCC = 3.3V\nR1 = 10k\nSW1 = button\nVCC -- R1 -- key -- SW1 -- GND\n");
        let key = circuit.net("key").unwrap();
        close(circuit.volts(key), 3.3);
        for group in circuit.contact("SW1", true) {
            circuit.solve(group);
        }
        close(circuit.volts(key), 0.0);
        assert_eq!(circuit.contacts().collect::<Vec<_>>(), [("SW1", true)]);
    }

    #[test]
    fn a_light_has_the_current_that_its_resistor_leaves() {
        let circuit = circuit("VCC = 5V\nR1 = 310\nD1 = led\nVCC -- R1 -- D1.A\nD1.K -- GND\n");
        let (_, amps) = circuit.lamps().next().unwrap();
        assert!((amps - 0.01).abs() < 1e-6, "{amps}");
    }

    #[test]
    fn a_transistor_switches_its_load() {
        let code = "VCC = 5V\nQ1 = npn\nR1 = 1k\nR2 = 1k\nR3 = 100k\non -- R1 -- Q1.B\nVCC -- R2 -- load -- Q1.C\nQ1.E -- GND\non -- R3 -- GND\n";
        let mut circuit = circuit(code);
        let (on, load) = (circuit.net("on").unwrap(), circuit.net("load").unwrap());
        close(circuit.volts(load), 5.0);
        for group in circuit.drive(on, 3.3) {
            circuit.solve(group);
        }
        close(circuit.volts(load), 0.005);
    }

    #[test]
    fn what_nothing_holds_floats() {
        let circuit = circuit("VCC = 5V\nR1 = 1k\nC1 = 1uF\nSW1 = button\nVCC -- SW1 -- loose -- R1 -- end -- C1 -- GND\n");
        let loose = circuit.net("loose").unwrap();
        assert_eq!(circuit.volts(loose), None);
        assert!(circuit.floats(loose));
    }
}
