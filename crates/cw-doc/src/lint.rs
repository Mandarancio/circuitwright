//! The linter: what is allowed in a circuit, but looks like a mistake to
//! someone who knows circuits. The rules are files, see [`crate::rules`]; what
//! they can ask is here. They go by the role of each pin, which the symbols
//! of the libraries state and which the names of the pins of a part of one's
//! own tell.
//!
//! Every warning names its rule. A comment on the line of the part, or on a
//! line of its own above that, silences it: `# allow: decoupling`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cw_core::schematic::{Item, LabelKind, Schematic, SymbolInstance};
use cw_kicad::sch::{LibPin, LibSymbol, PinType};
use cw_lang::{Diagnostic, Span};
use cw_pcb::Board;
use uuid::Uuid;

use crate::lower::{Lowered, symbol_reference};
use crate::rules::{Asks, CHIP, Needs, Per, Rule, Rules};

/// What a pin is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Supply,
    Ground,
    Input,
    /// It drives its net high and low, or feeds it.
    Output,
    /// It only pulls its net down.
    OpenCollector,
    Other,
}

impl Role {
    /// As the rules call it.
    fn word(self) -> &'static str {
        match self {
            Self::Supply => "supply",
            Self::Ground => "ground",
            Self::Input => "input",
            Self::Output => "output",
            Self::OpenCollector => "open-collector",
            Self::Other => "",
        }
    }
}

/// The name of a pin as people say it: `RESET` for `~{RESET}`.
pub(crate) fn name(pin: &LibPin) -> String {
    let name = pin.name.replace("~{", "").replace('}', "");
    if name.is_empty() || name == "~" { pin.number.clone() } else { name }
}

fn role(pin: &LibPin) -> Role {
    let name = name(pin).to_uppercase();
    let is = |names: &[&str]| names.contains(&name.as_str());
    let ground = name.contains("GND") || name.starts_with("VSS");
    match pin.pin_type {
        // The pad under a chip is on its ground.
        PinType::PowerIn if ground || is(&["EP", "PAD"]) => Role::Ground,
        PinType::PowerIn => Role::Supply,
        // What trims the offset of an amplifier is left open as a rule.
        PinType::Input if name.contains("NULL") || name.starts_with("BAL") => Role::Other,
        PinType::Input => Role::Input,
        PinType::Output | PinType::PowerOut => Role::Output,
        PinType::OpenCollector => Role::OpenCollector,
        // Parts that a design defines say nothing but the names.
        PinType::Passive | PinType::Unspecified | PinType::Free => {
            let supply = name.contains("VCC") || name.contains("VDD");
            match () {
                () if ground => Role::Ground,
                () if supply || is(&["VIN", "VBAT", "VS", "V+", "VEE", "V-"]) => Role::Supply,
                () => Role::Other,
            }
        }
        _ => Role::Other,
    }
}

pub(crate) struct Part<'a> {
    pub reference: String,
    pub lib_id: &'a str,
    /// The value that the code gives it, such as `10k`.
    pub value: &'a str,
    /// The kinds of the rules that it is of.
    pub kinds: BTreeSet<&'a str>,
    /// Where the code places it.
    span: Span,
    /// Its pins, each with its role and its net.
    pub pins: Vec<(&'a LibPin, Role, Option<usize>)>,
}

impl<'a> Part<'a> {
    fn on(&self, role: Role) -> impl Iterator<Item = (&'a LibPin, Option<usize>)> {
        self.pins.iter().filter(move |pin| pin.1 == role).map(|pin| (pin.0, pin.2))
    }

    fn is(&self, kinds: &crate::rules::Words) -> bool {
        // What is of no kind at all has none of the names either.
        kinds.is_empty() || kinds.fit(&self.kinds.iter().copied().collect::<Vec<_>>())
    }

    fn has_symbol(&self, symbols: &crate::rules::Words) -> bool {
        let short = self.lib_id.rsplit(':').next().unwrap_or_default();
        symbols.fit(&[self.lib_id, short])
    }

    fn touches(&self, net: usize) -> bool {
        self.pins.iter().any(|pin| pin.2 == Some(net))
    }
}

pub(crate) struct Circuit<'a> {
    pub parts: Vec<Part<'a>>,
    nets: &'a [cw_netlist::Net],
    /// The nets that feed something.
    pub supplies: HashSet<usize>,
    /// Those of them that the code gives a voltage.
    rails: HashSet<usize>,
    /// The voltages that the code gives, by the net.
    volts: HashMap<usize, f64>,
    pub grounds: HashSet<usize>,
    board: Option<&'a Board>,
    rules: &'a Rules,
    /// The interfaces that the code states for a net.
    stated: HashMap<usize, Vec<&'a str>>,
    /// The clocks of FPGAs' designs: the part, the net and the port.
    clocks: Vec<(&'a str, usize, &'a str)>,
}

/// A pin that a rule is about.
#[derive(Clone, Copy)]
struct Subject<'a, 'c> {
    part: &'c Part<'a>,
    pin: &'a LibPin,
    net: Option<usize>,
}

/// What looks like a mistake in a circuit whose files have the `texts`, in
/// the order of the files, by the `rules`.
pub fn lint(lowered: &Lowered, texts: &[&str], rules: &Rules) -> Vec<Diagnostic> {
    let circuit = Circuit::new(lowered, rules);
    let mut found = Vec::new();
    for rule in rules.all.iter().filter(|rule| !rule.off) {
        circuit.check(rule, &mut found);
    }
    let (allowed, mut unknown) = allowed(texts, rules);
    unknown.extend(circuit.interfaces(lowered));
    // It is built apart from this, and may not be yet.
    unknown.extend(lowered.firmware.iter().filter(|program| !program.file.is_file()).map(|program| {
        let message = format!("{} is not there: what needs the firmware does not run until it is", program.file.display());
        Diagnostic::warning(program.span, message)
    }));
    unknown.extend(crate::fpga::problems(lowered));
    // Of no file of the code, so at its beginning.
    unknown.extend(rules.wrong.iter().map(|(name, why)| {
        let message = format!("{}/{name}.toml, {why}", crate::rules::FOLDER);
        Diagnostic::warning(Span::new(0, 0), message)
    }));
    // A circuit that is used twice has its mistakes once.
    let mut told = HashSet::new();
    found.retain(|problem| {
        let line = texts.get(problem.span.file as usize).map(|text| line_of(text, problem.span.start));
        let rule = problem.rule.clone().unwrap_or_default();
        !line.is_some_and(|line| allowed.contains(&(problem.span.file, line, rule.clone())))
            // What follows the part's name.
            && told.insert((problem.span, rule, problem.message.splitn(3, '`').nth(2).map(String::from)))
    });
    found.sort_by_key(|problem| (problem.span.file, problem.span.start));
    found.extend(unknown);
    found
}

/// Whether a rule of this name is one of KiCad's checks, which `check --kicad`
/// runs. Theirs have `_` between the words, ours `-`.
fn kicads(rule: &str) -> bool {
    // That of the timing is found apart from these, when the user asks for it.
    rule.contains('_') || rule == "fpga-timing" || ["clearance", "creepage", "footprint", "padstack", "unannotated"].contains(&rule)
}

/// Whether a comment at the place `span` in the code silences `rule`, one of
/// ours or of KiCad's.
pub fn silenced(texts: &[&str], span: Span, rule: &str) -> bool {
    let Some(text) = texts.get(span.file as usize) else { return false };
    let line = line_of(text, span.start);
    // Only that file, and any name.
    let mut told = false;
    comments(text, |number, said, _| told |= number == line && said == rule);
    told
}

/// The rules that comments in a file name, each with the line that it is for,
/// from 0, and where it is written.
fn comments<'t>(text: &'t str, mut tell: impl FnMut(usize, &'t str, usize)) {
    const WORD: &str = "allow:";
    let mut start = 0;
    for (number, line) in text.split_inclusive('\n').enumerate() {
        let begin = start;
        start += line.len();
        let Some(at) = line.find(WORD) else { continue };
        let before = line[..at].trim_end();
        let Some(code) = before.strip_suffix('#').or_else(|| before.strip_suffix("//")) else {
            continue;
        };
        // One of its own is for the line below.
        let number = if code.trim().is_empty() { number + 1 } else { number };
        // The reason may follow the last rule.
        for said in line[at + WORD.len()..].split(',') {
            let Some(rule) = said.split_whitespace().next() else { continue };
            tell(number, rule, begin + (rule.as_ptr() as usize - line.as_ptr() as usize));
            if said.split_whitespace().count() > 1 {
                break;
            }
        }
    }
}

fn line_of(text: &str, offset: usize) -> usize {
    text.as_bytes().iter().take(offset).filter(|byte| **byte == b'\n').count()
}

/// The rules that comments silence, by file and line, from 0, and what to
/// tell of those that do not exist.
fn allowed(texts: &[&str], rules: &Rules) -> (HashSet<(u32, usize, String)>, Vec<Diagnostic>) {
    let (mut allowed, mut unknown) = (HashSet::new(), Vec::new());
    for (file, text) in (0..).zip(texts) {
        comments(text, |number, rule, from| {
            if rules.knows(rule) {
                allowed.insert((file, number, rule.to_string()));
            } else if !kicads(rule) {
                let span = Span::new(from, from + rule.len()).in_file(file);
                let known = rules.all.iter().map(|rule| format!("`{}`", rule.name));
                let rules = known.collect::<Vec<_>>().join(", ");
                let message = format!("there is no rule `{rule}`: they are {rules}");
                unknown.push(Diagnostic::warning(span, message));
            }
        });
    }
    (allowed, unknown)
}

/// Names in a row: `A`, `B` and 3 more.
fn listed(names: impl IntoIterator<Item = String>) -> String {
    const MOST: usize = 4;
    let mut seen = HashSet::new();
    let names = names.into_iter().filter(|name| seen.insert(name.clone()));
    let mut names: Vec<String> = names.map(|name| format!("`{name}`")).collect();
    let last = match names.len() {
        0 | 1 => return names.pop().unwrap_or_default(),
        count if count > MOST => format!("{} more", names.split_off(MOST - 1).len()),
        _ => names.pop().unwrap_or_default(),
    };
    format!("{} and {last}", names.join(", "))
}

impl<'a> Circuit<'a> {
    pub fn new(lowered: &'a Lowered, rules: &'a Rules) -> Self {
        let mut circuit = Self::of(&lowered.schematic, &lowered.library, &lowered.netlist, rules);
        circuit.board = lowered.board.as_ref();
        for (interface, _, net) in &lowered.meanings.interfaces {
            if let Some(net) = circuit.nets.iter().position(|known| Some(&known.name) == net.as_ref()) {
                circuit.stated.entry(net).or_default().push(&interface.name);
            }
        }
        for fpga in &lowered.fpgas {
            for port in fpga.ports.iter().filter(|port| port.clock.is_some()) {
                let net = circuit.nets.iter().position(|known| known.name == port.net);
                circuit.clocks.extend(net.map(|net| (fpga.reference.as_str(), net, port.name.as_str())));
            }
        }
        circuit
    }

    /// The circuit of any schematic. Its parts are at the beginning of the
    /// code when none places them.
    pub fn of(
        schematic: &'a Schematic,
        library: &'a [LibSymbol],
        netlist: &'a cw_netlist::Netlist,
        rules: &'a Rules,
    ) -> Self {
        let nets = &netlist.nets;
        let mut net_of: HashMap<(Uuid, &str), usize> = HashMap::new();
        for (index, net) in nets.iter().enumerate() {
            net_of.extend(net.pins.iter().map(|pin| ((pin.symbol, pin.number.as_str()), index)));
        }
        let library: HashMap<&str, &LibSymbol> =
            library.iter().map(|symbol| (symbol.lib_id.as_str(), symbol)).collect();
        let part = |symbol: &'a SymbolInstance| {
            let mut seen = HashSet::new();
            let pins = library.get(symbol.lib_id.as_str())?.pins.iter();
            let pins = pins.filter(|pin| seen.insert(pin.number.as_str()));
            let net = |pin: &LibPin| net_of.get(&(symbol.uuid, pin.number.as_str())).copied();
            let pins: Vec<_> = pins.map(|pin| (pin, role(pin), net(pin))).collect();
            let reference = symbol_reference(symbol)?;
            let letters = reference.rsplit('_').next().unwrap_or_default();
            let letters = letters.trim_end_matches(|c: char| c.is_ascii_digit());
            let mut kinds = rules.kinds_of(&symbol.lib_id, letters);
            // A connector only passes the supply on.
            let fed = pins.len() > 2 && pins.iter().any(|pin| pin.1 == Role::Supply);
            if fed && !kinds.contains("connector") {
                kinds.insert(CHIP);
            }
            let value = symbol.properties.iter().find(|property| property.name == "Value");
            Some(Part {
                reference,
                lib_id: &symbol.lib_id,
                value: value.map_or("", |property| &property.value),
                kinds,
                span: symbol.source.map_or(Span::new(0, 0), |source| {
                    Span::new(source.start, source.end).in_file(source.file)
                }),
                pins,
            })
        };
        let items = schematic.items.iter();
        let symbols = items.clone().filter_map(|item| match item {
            Item::Symbol(symbol) if !symbol.dnp => Some(symbol),
            _ => None,
        });
        let parts: Vec<Part> =
            symbols.filter_map(part).filter(|part| !part.reference.starts_with('#')).collect();
        let signs: HashSet<Uuid> = items
            .filter_map(|item| match item {
                Item::Label(label) if label.kind == LabelKind::Power => Some(label.uuid),
                _ => None,
            })
            .collect();
        let rail = |net: &cw_netlist::Net| net.items.iter().any(|item| signs.contains(item));
        let rails: HashSet<usize> = (0..nets.len()).filter(|index| rail(&nets[*index])).collect();
        let mut grounds: HashSet<usize> =
            (0..nets.len()).filter(|index| nets[*index].name.to_uppercase().contains("GND")).collect();
        let pins = parts.iter().flat_map(|part| part.on(Role::Ground));
        grounds.extend(pins.filter_map(|pin| pin.1));
        let mut supplies = rails.clone();
        for part in &parts {
            let feeds = part.pins.iter().filter(|pin| pin.0.pin_type == PinType::PowerOut);
            supplies.extend(feeds.filter_map(|pin| pin.2));
            if part.kinds.contains(CHIP) {
                supplies.extend(part.on(Role::Supply).filter_map(|pin| pin.1));
            }
        }
        supplies.retain(|net| !grounds.contains(net));
        let (board, stated, clocks) = (None, HashMap::new(), Vec::new());
        let stated_volts = voltages(schematic);
        let volts = nets.iter().enumerate().filter_map(|(index, net)| Some((index, *stated_volts.get(&net.name)?))).collect();
        Self { parts, nets, supplies, rails, volts, grounds, board, rules, stated, clocks }
    }

    /// What is wrong with the interfaces that the code states.
    fn interfaces(&self, lowered: &Lowered) -> Vec<Diagnostic> {
        let mut found = Vec::new();
        for (interface, net, drawn) in &lowered.meanings.interfaces {
            if !self.rules.interfaces().any(|known| known == interface.name) {
                let known: Vec<String> =
                    self.rules.interfaces().map(|known| format!("`{known}`")).collect();
                let message =
                    format!("there is no interface `{}`: they are {}", interface.name, known.join(", "));
                found.push(Diagnostic::warning(interface.span, message));
            }
            if drawn.is_none() {
                let message = format!("nothing is connected to `{}`", net.name);
                found.push(Diagnostic::warning(net.span, message));
            }
        }
        // As often as the circuit is in use.
        let mut told = HashSet::new();
        found.retain(|problem| told.insert((problem.span, problem.message.clone())));
        found
    }

    fn warn(&self, found: &mut Vec<Diagnostic>, rule: &Rule, part: &Part, message: &str) {
        let message = format!("`{}`: {message}", part.reference);
        found.push(Diagnostic::warning(part.span, message).of_rule(&rule.name));
    }

    /// Whether nothing else is on the net of a pin. One with a name is told
    /// of with the names.
    fn alone(&self, net: Option<usize>) -> bool {
        net.is_none_or(|net| {
            let named = !self.nets[net].name.is_empty() && Uuid::parse_str(&self.nets[net].name).is_err();
            self.nets[net].pins.len() < 2 && !named && !self.rails.contains(&net)
        })
    }

    /// The pins that a rule is about.
    fn subjects(&self, rule: &Rule) -> Vec<Subject<'a, '_>> {
        let mut subjects = Vec::new();
        for part in &self.parts {
            for (pin, role, net) in &part.pins {
                let is = |pins: &crate::rules::Pins| {
                    let net_name = net.map_or("", |net| self.nets[net].name.as_str());
                    let on = match net {
                        Some(net) if self.grounds.contains(net) => "ground",
                        Some(net) if self.supplies.contains(net) => "supply",
                        _ => "signal",
                    };
                    let name = name(pin);
                    let of = || {
                        let mut all: Vec<&str> =
                            self.rules.interfaces_of(&name, net_name).into_iter().collect();
                        all.extend(net.iter().filter_map(|net| self.stated.get(net)).flatten());
                        all
                    };
                    part.is(&pins.part)
                        && part.has_symbol(&pins.symbol)
                        && pins.role.fit(&[role.word()])
                        && pins.name.fit(&[&name, &pin.number])
                        && pins.net.fit(&[net_name, net_name.rsplit('.').next().unwrap_or_default()])
                        && pins.on.fit(&[on])
                        && (pins.interface.is_empty() || pins.interface.fit(&of()))
                };
                if rule.pins.iter().any(is) {
                    subjects.push(Subject { part, pin, net: *net });
                }
            }
        }
        subjects
    }

    fn check(&self, rule: &Rule, found: &mut Vec<Diagnostic>) {
        let subjects = self.subjects(rule);
        match &rule.asks {
            Asks::Connected => {
                let open = subjects.into_iter().filter(|subject| self.alone(subject.net));
                self.tell(found, rule, open.collect());
            }
            Asks::OnePerNet => {
                for (_, on) in by_net(&subjects) {
                    // Gates of one chip may be in parallel.
                    let parts: BTreeSet<&str> = on.iter().map(|s| s.part.reference.as_str()).collect();
                    if let Some(last) = on.last().filter(|_| parts.len() > 1) {
                        let pins = on.iter().map(|s| format!("{}.{}", s.part.reference, name(s.pin)));
                        let message = rule.message.replace("{pins}", &listed(pins));
                        self.warn(found, rule, last.part, &message);
                    }
                }
            }
            Asks::BankVoltage => {
                for subject in &subjects {
                    if let Some(why) = self.bank_voltage(subject) {
                        let message = rule.message.replace("{pins}", &format!("`{}`", name(subject.pin)));
                        self.warn(found, rule, subject.part, &format!("{message}: {why}"));
                    }
                }
            }
            Asks::ClockPin => {
                for subject in &subjects {
                    if let Some(why) = self.clock_pin(subject) {
                        let message = rule.message.replace("{pins}", &format!("`{}`", name(subject.pin)));
                        self.warn(found, rule, subject.part, &format!("{message}: {why}"));
                    }
                }
            }
            Asks::Needs(needs) => self.needs(found, rule, needs, &subjects),
        }
    }

    /// The voltage of the bank that a pin of an FPGA is in, and what feeds it.
    fn bank(&self, part: &Part, pin: &LibPin) -> Option<(String, f64)> {
        let all: Vec<&LibPin> = part.pins.iter().map(|pin| pin.0).collect();
        let feed = crate::fpga::bank_feed(part.lib_id, part.value, pin, &all)?;
        let mut feeds = part.pins.iter().filter(|pin| pin.0.name == feed);
        let volts = feeds.find_map(|pin| self.volts.get(&pin.2?))?;
        Some((feed, *volts))
    }

    /// What clock comes in on a pin of an FPGA that is none for clocks, and
    /// which are. Where no pin has a name that tells, nothing is said.
    fn clock_pin(&self, subject: &Subject) -> Option<String> {
        let (net, part) = (subject.net?, subject.part);
        let (_, _, port) = self.clocks.iter().find(|clock| clock.0 == part.reference && clock.1 == net)?;
        let made_for: Vec<&str> = part.pins.iter().filter(|pin| crate::fpga::takes_clock(pin.0)).map(|pin| pin.0.name.as_str()).collect();
        if made_for.is_empty() || crate::fpga::takes_clock(subject.pin) {
            return None;
        }
        let some: Vec<String> = made_for.iter().take(3).map(|name| format!("`{name}`")).collect();
        Some(format!("the clock `{port}` comes in there. {} are", some.join(", ")))
    }

    /// Why what is on the net of an FPGA's pin does not go with its bank, as
    /// far as the code tells the voltages.
    fn bank_voltage(&self, subject: &Subject) -> Option<String> {
        let (net, pin) = (subject.net?, subject.pin);
        // Those only pull down, and stand more.
        if !crate::fpga::is_free(pin) || pin.name.starts_with("RGB") {
            return None;
        }
        let (feed, bank) = self.bank(subject.part, pin)?;
        let same = |volts: f64| (volts - bank).abs() <= bank * 0.1;
        let but = |what: String, volts: f64| Some(format!("its bank has {bank} V by `{feed}`, but {what} {volts} V"));
        if let Some(volts) = self.volts.get(&net).filter(|volts| !same(**volts)) {
            return but(format!("`{}` is", self.nets[net].name), *volts);
        }
        let on = || self.parts.iter().filter(|part| !std::ptr::eq(*part, subject.part) && part.touches(net));
        let behind = |part: &Part| match part.pins[..] {
            [(_, _, Some(a)), (_, _, Some(b))] if part.kinds.contains("resistor") => Some(if a == net { b } else { a }),
            _ => None,
        };
        let pulls: Vec<_> = on().filter_map(|part| Some((part, *self.volts.get(&behind(part)?)?))).collect();
        // With one to ground too it is a divider.
        let divided = on().filter_map(behind).any(|net| self.grounds.contains(&net));
        if let Some((part, volts)) = pulls.iter().find(|pull| !divided && !same(pull.1)) {
            return but(format!("`{}` pulls the net to", part.reference), *volts);
        }
        for part in on().filter(|part| part.kinds.contains(CHIP)) {
            let (other, role, _) = part.pins.iter().find(|pin| pin.2 == Some(net))?;
            let rails: Option<Vec<f64>> = match self.bank(part, other) {
                Some((_, volts)) => Some(vec![volts]),
                None => part.on(Role::Supply).map(|(_, net)| self.volts.get(&net?).copied()).collect(),
            };
            let rails = rails.unwrap_or_default();
            // Any of several may be that of this pin.
            let Some(volts) = rails.iter().copied().reduce(f64::max).filter(|_| !rails.iter().any(|volts| same(*volts))) else {
                continue;
            };
            // An input takes a signal that is lower, by its threshold, and what
            // is pulled up to the bank is left to the resistor.
            let listens = matches!(role, Role::Input | Role::OpenCollector);
            let pulled = other.pin_type != PinType::Output && !pulls.is_empty();
            if volts < bank || !(listens || pulled) {
                return but(format!("`{}` on the net runs at", part.reference), volts);
            }
        }
        None
    }

    /// The rule's message for each part, with all of its pins.
    fn tell(&self, found: &mut Vec<Diagnostic>, rule: &Rule, wrong: Vec<Subject<'a, '_>>) {
        let mut parts: Vec<(&Part, Vec<&LibPin>)> = Vec::new();
        for subject in wrong {
            match parts.iter_mut().find(|part| std::ptr::eq(part.0, subject.part)) {
                Some(part) => part.1.push(subject.pin),
                None => parts.push((subject.part, vec![subject.pin])),
            }
        }
        for (part, pins) in parts {
            let message = rule.message.replace("{pins}", &listed(pins.into_iter().map(name)));
            self.warn(found, rule, part, &message);
        }
    }

    /// The nets that count as `net`: those behind parts of the kinds that
    /// the rule looks through, but never a supply.
    fn reach(&self, net: usize, needs: &Needs) -> Vec<usize> {
        let mut reached = vec![net];
        let mut next = 0;
        while !needs.through.is_empty() && next < reached.len() {
            let net = reached[next];
            next += 1;
            for part in self.parts.iter().filter(|part| part.touches(net) && part.is(&needs.through)) {
                // Of one with more pins it is not known which belong together.
                let [(_, _, Some(a)), (_, _, Some(b))] = part.pins[..] else { continue };
                let other = if a == net { b } else { a };
                let fed = self.supplies.contains(&other) || self.grounds.contains(&other);
                if !fed && !reached.contains(&other) {
                    reached.push(other);
                }
            }
        }
        reached
    }

    /// Whether `part` is what a pin of `whose` on `net` needs.
    fn serves(&self, part: &Part, needs: &Needs, whose: &Part, net: usize) -> bool {
        // To the part's own supply or ground, if it has one.
        let own = |role, any: &HashSet<usize>| {
            let own: HashSet<usize> = whose.on(role).filter_map(|pin| pin.1).collect();
            if own.is_empty() { any.clone() } else { own }
        };
        let goes = |other: usize| {
            let mut goals = Vec::new();
            for (goal, nets) in [
                ("supply", &self.supplies),
                ("ground", &self.grounds),
                ("own supply", &own(Role::Supply, &self.supplies)),
                ("own ground", &own(Role::Ground, &self.grounds)),
            ] {
                if nets.contains(&other) {
                    goals.push(goal);
                }
            }
            if goals.is_empty() {
                goals.push("signal");
            }
            needs.to.fit(&goals)
        };
        let mut others = part.pins.iter().filter_map(|pin| pin.2).filter(|other| *other != net);
        !std::ptr::eq(part, whose)
            && part.touches(net)
            && part.is(&needs.part)
            && part.has_symbol(&needs.symbol)
            && needs.fits_value(part.value)
            && ((needs.to.is_empty() && part.pins.len() > 1) || others.any(goes))
    }

    fn needs(
        &self,
        found: &mut Vec<Diagnostic>,
        rule: &Rule,
        needs: &Needs,
        subjects: &[Subject<'a, '_>],
    ) {
        let mut missing = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        for (net, on) in by_net(subjects) {
            // What is on nothing else is for `unconnected` and the names.
            if self.nets[net].pins.len() < 2 && !self.rails.contains(&net) {
                continue;
            }
            let reached = self.reach(net, needs);
            if rule.per == Per::Net && reached.iter().any(|net| !seen.insert(*net)) {
                continue;
            }
            // The pins of each part.
            let mut parts: Vec<(&Part, Vec<Subject>)> = Vec::new();
            for subject in on {
                match parts.iter_mut().find(|part| std::ptr::eq(part.0, subject.part)) {
                    Some(part) => part.1.push(subject),
                    None => parts.push((subject.part, vec![subject])),
                }
            }
            if rule.per == Per::Net {
                parts.truncate(1);
            }
            let mut all = HashSet::new();
            let mut unplaced = Vec::new();
            for (part, pins) in parts {
                let serves = |other: &&Part| {
                    reached.iter().any(|net| self.serves(other, needs, part, *net))
                };
                let serving: Vec<&Part> = self.parts.iter().filter(serves).collect();
                if serving.is_empty() {
                    missing.extend(pins);
                    continue;
                }
                let Some(within) = needs.within else { continue };
                all.extend(serving.iter().map(|part| part.reference.as_str()));
                let pins: Vec<&LibPin> = pins.iter().map(|subject| subject.pin).collect();
                match self.nearest(part, &pins, &serving) {
                    Some((away, pin, nearest)) if away > within => {
                        let message = format!(
                            "`{nearest}` is the nearest to `{}`, but {away:.0} mm away: put one within \
                             {within} mm",
                            name(pin)
                        );
                        self.warn(found, rule, part, &message);
                    }
                    Some(_) => {}
                    None => unplaced.push(part),
                }
            }
            // Before the parts have places, there is only their number.
            if let Some(part) = unplaced.last().filter(|_| unplaced.len() > all.len()) {
                let names = |parts: Vec<&str>| {
                    let mut parts: Vec<String> = parts.into_iter().map(String::from).collect();
                    parts.sort();
                    listed(parts)
                };
                let message = format!(
                    "{} share {}: each needs one next to it",
                    names(unplaced.iter().map(|part| part.reference.as_str()).collect()),
                    names(all.into_iter().collect()),
                );
                self.warn(found, rule, part, &message);
            }
        }
        self.tell(found, rule, missing);
    }

    /// Of the `pins` of a part the one that has its nearest server the
    /// furthest away, with that. `None` when they have no places yet.
    fn nearest<'p>(
        &self,
        part: &Part,
        pins: &[&'p LibPin],
        others: &[&'p Part],
    ) -> Option<(f64, &'p LibPin, &'p str)> {
        let board = self.board?;
        // Where the pads are of the part's pins on `net`.
        let pads = |reference: &str, is: &dyn Fn(&str) -> bool| -> Vec<[f64; 2]> {
            let footprint = board.footprints.iter().find(|f| f.reference == reference);
            let pads = footprint.iter().flat_map(|f| f.pads.iter().map(move |pad| (f, pad)));
            pads.filter(|(_, pad)| is(&pad.number)).map(|(f, pad)| f.pad_centre(pad)).collect()
        };
        let places: Vec<(&str, Vec<[f64; 2]>)> = others
            .iter()
            .map(|part| (part.reference.as_str(), pads(&part.reference, &|_| true)))
            .collect();
        let mut worst: Option<(f64, &LibPin, &str)> = None;
        for pin in pins {
            for from in pads(&part.reference, &|number| number == pin.number) {
                let away = |to: &[f64; 2]| (from[0] - to[0]).hypot(from[1] - to[1]);
                let near = places.iter().flat_map(|(part, pads)| pads.iter().map(|to| (away(to), *part)));
                let Some(near) = near.min_by(|a, b| a.0.total_cmp(&b.0)) else { continue };
                if worst.is_none_or(|worst| near.0 > worst.0) {
                    worst = Some((near.0, pin, near.1));
                }
            }
        }
        worst
    }
}

/// The pins of each net, in the order of the nets.
fn by_net<'a, 'c>(subjects: &[Subject<'a, 'c>]) -> BTreeMap<usize, Vec<Subject<'a, 'c>>> {
    let mut nets: BTreeMap<usize, Vec<Subject>> = BTreeMap::new();
    for subject in subjects {
        if let Some(net) = subject.net {
            nets.entry(net).or_default().push(*subject);
        }
    }
    nets
}

/// The voltages that the code states, by the names of the nets.
pub(crate) fn voltages(schematic: &Schematic) -> HashMap<String, f64> {
    let flags = schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) if symbol.lib_id.ends_with(":PWR_FLAG") => Some(symbol),
        _ => None,
    });
    let volts = flags.filter_map(|flag| {
        let property = |name: &str| flag.properties.iter().find(|property| property.name == name);
        Some((property("Value")?.value.clone(), property("Voltage")?.value.parse().ok()?))
    });
    volts.collect()
}
