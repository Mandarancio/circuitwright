//! The parts and nets of KiCad's netlist as lines of code.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cw_core::schematic::is_ground;
use cw_kicad::sexpr;

use super::library::{Library, Symbols};
use super::{Line, lists, of, some, string};

/// How long a line may get.
const WIDTH: usize = 96;

/// Fields that say which part to buy; the others are for people who look at
/// the sheet.
const FIELDS: [&str; 12] = [
    "MPN", "MANUFACTURER", "MF", "MP", "LCSC", "JLCPCB", "MOUSER", "DIGIKEY", "TOLERANCE", "VOLTAGE", "RATING", "PARTNUMBER",
];

/// A part of the design.
#[derive(Debug, Clone)]
pub(crate) struct Part {
    /// What KiCad calls it, and what the code does.
    pub reference: String,
    pub name: String,
    pub symbol: String,
    pub value: String,
    pub footprint: String,
    fields: Vec<(String, String)>,
    /// The file its sheet becomes.
    file: usize,
    fitted: bool,
    /// The code for what it is, without name and footprint.
    kind: Kind,
    /// Its pins, by number and name.
    pub pins: Vec<(String, String)>,
    /// Pins that are one on the sheet.
    stacks: Vec<Vec<String>>,
    /// Whether an input was left open on purpose.
    open: bool,
    /// It has no pins, so it is not in the circuit.
    pub left_out: bool,
}

/// How the code says what a part is.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Kind {
    /// `resistor`, `connector 4` or `"Timer:NE555P"`.
    pub word: String,
    /// Of the language's own, its symbol: `R`.
    pub own: Option<&'static str>,
    pub value: String,
    /// What the value says besides.
    pub note: String,
    /// The usual footprint of a library's symbol.
    pub footprint: String,
}

#[derive(Debug, Clone)]
struct Net {
    /// As the netlist has it.
    full: String,
    /// What the code calls it, if it does.
    name: Option<String>,
    /// The number of the part and the pin's.
    pins: Vec<(usize, String)>,
}

/// Names that are not taken yet.
#[derive(Debug, Default)]
pub(crate) struct Names {
    taken: HashSet<String>,
    files: HashSet<String>,
}

/// Words that mean something where a name can be.
const WORDS: [&str; 31] = [
    "import", "project", "board", "circuit", "part", "net", "interface", "sheet", "test", "param", "simulate", "firmware", "fpga", "behaviour", "all",
    "power", "to", "on", "at", "width", "within", "gnd", "ground", "supply", "rail", "input", "output", "bidir", "off",
    "rotated", "GND",
];

impl Names {
    fn fresh(&mut self, wanted: &str) -> String {
        let kind = |name: &str| cw_doc::kinds().any(|kind| kind.eq_ignore_ascii_case(name));
        let free = |name: &String| !self.taken.contains(name) && !WORDS.contains(&name.as_str()) && !kind(name);
        let name = std::iter::once(wanted.to_string())
            .chain((2..).map(|number| format!("{wanted}_{number}")))
            .find(free)
            .expect("there is always another number");
        self.taken.insert(name.clone());
        name
    }

    fn fresh_file(&mut self, wanted: &str) -> String {
        let name = std::iter::once(format!("{wanted}.ecl"))
            .chain((2..).map(|number| format!("{wanted}_{number}.ecl")))
            .find(|name| !self.files.contains(name))
            .expect("there is always another number");
        self.files.insert(name.clone());
        name
    }
}

pub(crate) struct Circuit {
    pub parts: Vec<Part>,
    nets: Vec<Net>,
    names: Names,
    /// The first is `main.ecl`, the others are the sheets within.
    pub files: Vec<String>,
    /// The nets that supply something: the number of the net, and the volts.
    supplies: Vec<(usize, f64)>,
}

/// `text` as a name of the language: `~{CS}` is `nCS`, `USB_D+` is `USB_DP`.
pub(crate) fn word(text: &str) -> String {
    let text = text.replace("{slash}", "/").replace("~{", "n").replace("_{", "_");
    let last = text.chars().count().saturating_sub(1);
    let letter = |(index, c): (usize, char)| match c {
        c if c.is_alphanumeric() || c == '_' => Some(c),
        '{' | '}' => None,
        '+' => Some('P'),
        '-' if index == last => Some('N'),
        _ => Some('_'),
    };
    let word: String = text.chars().enumerate().filter_map(letter).collect();
    match word.chars().next() {
        Some(c) if c.is_alphabetic() || c == '_' => word,
        _ => format!("_{word}"),
    }
}

/// The volts a supply has by its name, `+3V3`, `-12V` or `+1.8VA`.
fn volts(name: &str) -> Option<f64> {
    let (sign, rest) = match name.strip_prefix('-') {
        Some(rest) => (-1.0, rest),
        None => (1.0, name.strip_prefix('+').unwrap_or(name)),
    };
    let end = rest.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(rest.len());
    let whole = &rest[..end];
    // `V5` has no number before its V.
    if whole.is_empty() {
        return None;
    }
    let after = rest[end..].strip_prefix(['V', 'v'])?;
    let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
    let text = match digits {
        0 => whole.to_string(),
        _ if whole.contains('.') => return None,
        _ => format!("{whole}.{}", &after[..digits]),
    };
    text.parse::<f64>().ok().map(|volts| sign * volts)
}

/// What a supply is called: `+3V3` is `V3V3`, `-12V` is `VN12`.
fn supply_word(name: &str) -> String {
    let Some(volts) = volts(name) else { return word(name) };
    let rest = name.trim_start_matches(['+', '-']);
    let start = rest.find(['V', 'v']).map_or("", |v| &rest[v + 1..]);
    let after = start.trim_start_matches(|c: char| c.is_ascii_digit());
    let amount = crate::edit::number(volts.abs()).replace('.', "V");
    word(&format!("V{}{amount}{after}", if volts < 0.0 { "N" } else { "" }))
}

/// The last step of a net's path, `SDA` of `/bus/SDA`; `None` for one that
/// nobody named.
fn named(full: &str) -> Option<&str> {
    let last = full.rsplit('/').next().unwrap_or(full);
    let made = ["Net-(", "unconnected-("].iter().any(|start| last.starts_with(start) || full.starts_with(start));
    (!made && !last.is_empty()).then_some(last)
}

/// Text that can stand in quotes.
fn quoted(text: &str) -> String {
    let text = text.replace('"', "'").replace('\\', "/");
    format!("\"{}\"", text.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// `R2` before `R10`.
pub(crate) fn order(name: &str) -> (String, u64, String) {
    let letters = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (letters.to_string(), name[letters.len()..].parse().unwrap_or(0), name.to_string())
}

impl Circuit {
    pub fn read(netlist: &str, symbols: &Symbols, notes: &mut Vec<String>) -> Result<Self, String> {
        let unexpected = || "KiCad's netlist is not as expected".to_string();
        let parsed = sexpr::parse(netlist).map_err(|_| unexpected())?;
        let Some(sexpr::Sexp::List(export)) = parsed.first() else { return Err(unexpected()) };
        let mut names = Names::default();
        let mut files = vec![names.fresh_file("main")];
        names.files.insert(super::BOARD_FILE.into());
        let mut sheets: HashMap<String, usize> = HashMap::from([("/".into(), 0)]);
        let (mut parts, mut index) = (Vec::new(), HashMap::new());
        let mut renamed = Vec::new();
        for comp in lists(export, "components").flat_map(|all| lists(all, "comp")) {
            let Some(reference) = of(comp, "ref") else { continue };
            let source = lists(comp, "libsource").next().unwrap_or_default();
            let sheet = lists(comp, "sheetpath").next().and_then(|path| of(path, "names")).unwrap_or("/");
            let file = *sheets.entry(sheet.to_string()).or_insert_with(|| {
                let steps = sheet.split('/').filter(|step| !step.is_empty());
                files.push(names.fresh_file(&steps.map(|step| word(step).to_lowercase()).collect::<Vec<_>>().join("_")));
                files.len() - 1
            });
            let mut fields = Vec::new();
            for field in lists(comp, "fields").flat_map(|all| lists(all, "field")) {
                let (name, value) = (of(field, "name").unwrap_or_default(), string(field, 2).unwrap_or_default());
                let plain: String = name.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_uppercase();
                let wanted = FIELDS.iter().any(|known| plain == *known || known.len() > 2 && plain.starts_with(known));
                if wanted && !["", "~", "None"].contains(&value) {
                    fields.push((word(name), value.to_string()));
                }
            }
            let is = |name: &str| lists(comp, "property").any(|property| of(property, "name") == Some(name));
            let name = names.fresh(&word(reference));
            if name != reference {
                renamed.push(format!("{reference} is {name}"));
            }
            index.insert(reference.to_string(), parts.len());
            parts.push(Part {
                reference: reference.into(),
                name,
                symbol: format!("{}:{}", of(source, "lib").unwrap_or_default(), of(source, "part").unwrap_or_default()),
                value: of(comp, "value").filter(|value| *value != "~").unwrap_or_default().into(),
                footprint: of(comp, "footprint").unwrap_or_default().into(),
                fields,
                file,
                fitted: !is("dnp"),
                kind: Kind::default(),
                pins: Vec::new(),
                stacks: Vec::new(),
                open: false,
                left_out: false,
            });
        }
        if parts.is_empty() {
            return Err("KiCad finds no parts in the schematic".into());
        }
        if !renamed.is_empty() {
            notes.push(format!("Names the language does not take: {}", some(&strs(&renamed))));
        }
        let mut nets = Vec::new();
        for net in lists(export, "nets").flat_map(|all| lists(all, "net")) {
            let full = of(net, "name").unwrap_or_default().to_string();
            let mut pins = Vec::new();
            for node in lists(net, "node") {
                let (Some(part), Some(pin)) = (of(node, "ref").and_then(|name| index.get(name)), of(node, "pin")) else {
                    continue;
                };
                let kind = of(node, "pintype").unwrap_or_default();
                parts[*part].open |= kind.contains("+no_connect") && ["input", "power_in"].iter().any(|k| kind.starts_with(k));
                pins.push((*part, pin.to_string()));
            }
            nets.push(Net { full, name: None, pins });
        }
        // A net on one pin that nobody named is no connection.
        nets.retain(|net| net.pins.len() > 1 || named(&net.full).is_some() && !net.pins.is_empty());
        let mut circuit = Self { parts, nets, names, files, supplies: Vec::new() };
        circuit.name_nets(symbols);
        Ok(circuit)
    }

    /// The name here of a net that a label names in KiCad, on whatever sheet.
    pub fn net_called(&self, label: &str) -> Option<&str> {
        let mut nets = self.nets.iter().filter(|net| net.full == label || net.full.ends_with(&format!("/{label}")));
        let net = nets.next()?;
        nets.next().is_none().then_some(net.name.as_deref()).flatten()
    }

    /// The nets of a class are told by their names, so each gets one.
    pub fn name_classes(&mut self, classes: &[super::rules::Class], board: &cw_pcb::Board) {
        let nets = self.on_board(board);
        for net in classes.iter().flat_map(|class| &class.nets).filter_map(|net| nets.get(net)) {
            self.name_net(*net);
        }
    }

    /// Gives names to the nets that have one in KiCad, or have to have one.
    fn name_nets(&mut self, symbols: &Symbols) {
        let mut all: Vec<usize> = (0..self.nets.len()).collect();
        // The ground is there already, and only for one.
        all.sort_by_key(|index| (self.nets[*index].full.clone(), *index));
        // SPICE calls it 0.
        let ground = ["GND", "0"].iter().find_map(|name| {
            all.iter().copied().find(|index| named(&self.nets[*index].full) == Some(name))
        });
        for index in all {
            let full = self.nets[index].full.clone();
            if Some(index) == ground {
                self.nets[index].name = Some("GND".into());
                continue;
            }
            let files: BTreeSet<usize> = self.nets[index].pins.iter().map(|pin| self.parts[pin.0].file).collect();
            if let Some(name) = named(&full) {
                // One whose voltage nothing tells is a net like others.
                let marked = symbols.supplies.contains(name);
                let volts = match symbols.volts.get(name) {
                    Some(volts) => Some(*volts),
                    None if marked && is_ground(name) => Some(0.0),
                    None => volts(name).filter(|_| marked || name.starts_with(['+', '-'])),
                };
                if let Some(volts) = volts {
                    self.nets[index].name = Some(self.names.fresh(&supply_word(name)));
                    self.supplies.push((index, volts));
                } else {
                    self.nets[index].name = Some(self.names.fresh(&word(name)));
                }
            } else if files.len() > 1 {
                self.name_net(index);
            }
        }
    }

    /// Names a net that nobody did, after its first pin: `U1_FB`.
    fn name_net(&mut self, index: usize) {
        if self.nets[index].name.is_some() {
            return;
        }
        let full = &self.nets[index].full;
        let made = full.split_once('(').map_or(full.as_str(), |(_, rest)| rest.trim_end_matches(')'));
        let wanted = word(&made.replace("-Pad", "_"));
        self.nets[index].name = Some(self.names.fresh(&wanted));
    }

    fn net_named(&self, full: &str) -> Option<usize> {
        self.nets.iter().position(|net| net.full == full)
    }

    pub fn net_name(&self, net: usize) -> Option<&str> {
        self.nets.get(net)?.name.as_deref()
    }

    /// The nets of a board by its numbers: by the pads they are on, for the
    /// names may have changed since.
    pub fn on_board(&self, board: &cw_pcb::Board) -> HashMap<usize, usize> {
        let mut pins: HashMap<(&str, &str), usize> = HashMap::new();
        for (index, net) in self.nets.iter().enumerate() {
            pins.extend(net.pins.iter().map(|(part, pin)| ((self.parts[*part].reference.as_str(), pin.as_str()), index)));
        }
        let mut votes: HashMap<usize, BTreeMap<usize, usize>> = HashMap::new();
        for (part, pad) in board.pads().filter(|(_, pad)| pad.net != 0) {
            if let Some(net) = pins.get(&(part.reference.as_str(), pad.number.as_str())) {
                *votes.entry(pad.net).or_default().entry(*net).or_default() += 1;
            }
        }
        let by_pads = votes.into_iter().filter_map(|(net, votes)| Some((net, votes.into_iter().max_by_key(|v| v.1)?.0)));
        let mut found: HashMap<usize, usize> = by_pads.collect();
        for net in board.nets.iter().filter(|net| net.index != 0) {
            if let (false, Some(same)) = (found.contains_key(&net.index), self.net_named(&net.name)) {
                found.insert(net.index, same);
            }
        }
        found
    }

    /// Copper is laid by the name of its net, so each that has some gets one.
    pub fn name_copper(&mut self, board: &cw_pcb::Board) {
        let nets = self.on_board(board);
        let tracks = board.segments.iter().map(|track| track.net);
        let copper: BTreeSet<usize> =
            tracks.chain(board.vias.iter().map(|via| via.net)).chain(board.zones.iter().map(|zone| zone.net)).collect();
        for net in copper.into_iter().filter_map(|net| nets.get(&net)) {
            self.name_net(*net);
        }
    }

    /// Finds what each part is in the words of the language.
    pub fn name_kinds(&mut self, symbols: &Symbols, library: &mut Library) -> Result<(), String> {
        for part in &mut self.parts {
            let found = library.kind(part, symbols)?;
            let Some((kind, pins, stacks)) = found else {
                part.left_out = true;
                continue;
            };
            (part.kind, part.pins, part.stacks) = (kind, pins, stacks);
        }
        // Pins that are one on the sheet are told by one of them, which alone
        // is no connection yet.
        for index in 0..self.nets.len() {
            let pins = &self.nets[index].pins;
            let one = |stack: &Vec<String>| pins.iter().all(|pin| pin.0 == pins[0].0 && stack.contains(&pin.1));
            if pins.len() > 1 && self.parts[pins[0].0].stacks.iter().any(one) {
                self.name_net(index);
            }
        }
        Ok(())
    }

    /// What each net joins, by the names of the parts, where that is more
    /// than one pin.
    pub fn connected(&self) -> Vec<(String, BTreeSet<(String, String)>)> {
        let pins = |net: &Net| net.pins.iter().map(|(part, pin)| (self.parts[*part].name.clone(), pin.clone())).collect();
        let all = self.nets.iter().map(|net| (net.full.clone(), pins(net)));
        all.filter(|(_, pins): &(_, BTreeSet<_>)| pins.len() > 1).collect()
    }

    pub fn code(&self, notes: &mut Vec<String>) -> Vec<Line> {
        let mut lines = Vec::new();
        let mut supplies: Vec<String> = Vec::new();
        for (net, volts) in &self.supplies {
            let net = &self.nets[*net];
            let (name, own) = (net.name.as_deref().unwrap_or_default(), named(&net.full).unwrap_or_default());
            let volts = format!("{}V", crate::edit::number(*volts));
            supplies.push(match own == name {
                true => format!("{name} = {volts}"),
                false => format!("{name} = rail({}, {volts})", quoted(own)),
            });
        }
        if !supplies.is_empty() {
            supplies.push(String::new());
        }
        lines.extend(supplies.into_iter().map(|text| Line { file: 0, text }));
        for file in 0..self.files.len() {
            self.parts_of(file, &mut lines);
            lines.push(Line { file, text: String::new() });
            self.nets_of(file, &mut lines, notes);
        }
        lines
    }

    fn parts_of(&self, file: usize, lines: &mut Vec<Line>) {
        let mut parts: Vec<&Part> = self.parts.iter().filter(|part| part.file == file && !part.left_out).collect();
        parts.sort_by_cached_key(|part| order(&part.name));
        // Alike parts in one line, at the place of the first.
        let mut alike: Vec<(String, Vec<&str>)> = Vec::new();
        for part in parts {
            let is = part.is() + if part.fitted { "" } else { " fitted=no" };
            match alike.iter_mut().find(|line| line.0 == is) {
                Some(line) => line.1.push(&part.name),
                None => alike.push((is, vec![&part.name])),
            }
        }
        for (is, names) in alike {
            let names: Vec<String> = names.into_iter().map(String::from).collect();
            lines.push(Line { file, text: format!("{} = {is}", wrapped("", &names, ", ", "")) });
        }
    }

    /// The pins of a net in a file, as they are written.
    fn members(&self, net: &Net, file: usize, unnamed: &mut Vec<String>) -> Vec<String> {
        let mut members = Vec::new();
        let mut parts: Vec<usize> = net.pins.iter().map(|pin| pin.0).filter(|part| self.parts[*part].file == file).collect();
        parts.sort_by_cached_key(|part| (!self.parts[*part].name.starts_with(['U', 'J']), order(&self.parts[*part].name)));
        parts.dedup();
        for index in parts {
            let part = &self.parts[index];
            let mut left: Vec<&str> = net.pins.iter().filter(|pin| pin.0 == index).map(|pin| pin.1.as_str()).collect();
            left.sort_by_cached_key(|pin| order(pin));
            // Those that are one on the sheet are told by the first.
            for stack in &part.stacks {
                let mut there = left.iter().filter(|pin| stack.iter().any(|other| other == *pin));
                if let Some(first) = there.next().copied() {
                    left.retain(|pin| *pin == first || !stack.iter().any(|other| other == pin));
                }
            }
            while let Some(pin) = left.first().copied() {
                let plain = |text: &str| !text.is_empty() && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
                let own = part.pins.iter().find(|known| known.0 == pin).map(|known| known.1.as_str()).unwrap_or_default();
                // By its name where that means pins of this net only.
                let called: Vec<&str> =
                    cw_doc::pin_called(&part.pins, own).into_iter().map(|index| part.pins[index].0.as_str()).collect();
                let on_net = |pin: &&str| net.pins.iter().any(|(other, number)| *other == index && number == *pin);
                let by_name = part.kind.own.is_none()
                    && plain(own)
                    && own.starts_with(|c: char| c.is_ascii_alphabetic())
                    && !own.starts_with("Pin_")
                    && called.contains(&pin)
                    && called.iter().all(on_net);
                if by_name {
                    members.push(format!("{}.{own}", part.name));
                    left.retain(|pin| !called.contains(pin));
                } else {
                    left.remove(0);
                    match plain(pin) {
                        true => members.push(format!("{}.{pin}", part.name)),
                        false => unnamed.push(format!("{}.{pin}", part.reference)),
                    }
                }
            }
        }
        members
    }

    fn nets_of(&self, file: usize, lines: &mut Vec<Line>, notes: &mut Vec<String>) {
        let mut unnamed = Vec::new();
        let supply = |net: usize| self.supplies.iter().any(|supply| supply.0 == net);
        let mut order: Vec<usize> = (0..self.nets.len()).collect();
        let rank = |net: usize| match self.nets[net].name.as_deref() {
            Some("GND") => 1,
            _ if supply(net) => 0,
            Some(_) => 2,
            None => 3,
        };
        order.sort_by_key(|net| (rank(*net), self.nets[*net].name.clone()));
        let mut last = None;
        for index in order {
            let net = &self.nets[index];
            let mut members = self.members(net, file, &mut unnamed);
            if members.is_empty() || net.name.is_none() && members.len() < 2 {
                continue;
            }
            // Supplies, names and the rest are apart.
            let kind = rank(index).max(1);
            if last.is_some_and(|last| last != kind) {
                lines.push(Line { file, text: String::new() });
            }
            last = Some(kind);
            let group = |start: &str, members: &[String], end: &str| match members {
                [only] => format!("{start}{only}{end}"),
                _ => wrapped(&format!("{start}("), members, ", ", &format!("){end}")),
            };
            let text = match net.name.as_deref() {
                Some("GND") => group("", &members, " -- GND"),
                Some(name) => group(&format!("{name} -- "), &members, ""),
                None => {
                    let first = members.remove(0);
                    group(&format!("{first} -- "), &members, "")
                }
            };
            lines.push(Line { file, text });
        }
        if !unnamed.is_empty() {
            notes.push(format!("Pins whose number the language cannot write, left open: {}", some(&strs(&unnamed))));
        }
    }
}

impl Part {
    /// What is written after `=`.
    fn is(&self) -> String {
        let kind = &self.kind;
        let numbered = |letter: &str| {
            self.name.strip_prefix(letter).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        };
        let mut text = match kind.own {
            // The name tells the kind.
            Some(own @ ("R" | "C" | "L")) if numbered(own) && !kind.value.is_empty() => String::new(),
            _ => kind.word.clone(),
        };
        if !kind.value.is_empty() {
            text += &format!("{}{}", if text.is_empty() { "" } else { " " }, kind.value);
        }
        if !kind.note.is_empty() {
            text += &format!(" note={}", quoted(&kind.note));
        }
        let footprint = match kind.own {
            Some(own) => cw_doc::short_package(own, self.pins.len(), &self.footprint),
            None => Some(self.footprint.clone()).filter(|footprint| *footprint != kind.footprint),
        };
        if let Some(footprint) = footprint.filter(|footprint| !footprint.is_empty()) {
            let short = footprint.chars().all(|c| c.is_ascii_digit());
            text += &format!(" pkg={}", if short { footprint } else { quoted(&footprint) });
        }
        for (name, value) in &self.fields {
            text += &format!(" {name}={}", quoted(value));
        }
        if self.open {
            text += "   # allow: unconnected";
        }
        text
    }
}

fn strs(names: &[String]) -> Vec<&str> {
    names.iter().map(String::as_str).collect()
}

/// `start` and `items` and `end`, in several lines where one is too short.
/// The language goes on after a comma.
pub(crate) fn wrapped(start: &str, items: &[String], between: &str, end: &str) -> String {
    let (mut text, mut width) = (start.to_string(), start.len());
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            text += between.trim_end();
            if width + between.len() + item.len() > WIDTH {
                text += "\n    ";
                width = 4;
            } else {
                text += " ";
                width += between.len();
            }
        }
        text += item;
        width += item.len();
    }
    text + end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_kicad_become_names_of_the_language() {
        let words = ["SDA", "~{CS}", "USB_D+", "USB_D-", "A{slash}B", "3V3_EN", "V_{CC2}", "IN-1"].map(word);
        assert_eq!(words, ["SDA", "nCS", "USB_DP", "USB_DN", "A_B", "_3V3_EN", "V_CC2", "IN_1"]);
        let mut names = Names::default();
        assert_eq!(["OUT", "OUT", "led", "power"].map(|name| names.fresh(name)), ["OUT", "OUT_2", "led_2", "power_2"]);
    }

    #[test]
    fn a_supply_tells_its_voltage() {
        let known = [("+3V3", 3.3), ("+5V", 5.0), ("-12V", -12.0), ("+1.8VA", 1.8), ("3V3_ISO", 3.3), ("+3.3V", 3.3)];
        for (name, expected) in known {
            assert_eq!(volts(name), Some(expected), "{name}");
        }
        assert_eq!(["VCC", "+BATT", "V5", "EN"].map(volts), [None; 4]);
        let words = ["+3V3", "+5V", "-12V", "+1.8VA", "+3V3_ISO", "VCC", "+BATT"].map(supply_word);
        assert_eq!(words, ["V3V3", "V5", "VN12", "V1V8A", "V3V3_ISO", "VCC", "PBATT"]);
        assert_eq!([named("/bus/SDA"), named("Net-(U1-A{slash}B)"), named("GND")], [Some("SDA"), None, Some("GND")]);
    }

    #[test]
    fn long_lists_go_on_in_the_next_line() {
        let items: Vec<String> = (0..40).map(|number| format!("R{number}.1")).collect();
        let text = wrapped("GND -- (", &items, ", ", ")");
        assert!(text.lines().count() > 2 && text.lines().all(|line| line.len() <= WIDTH + 2), "{text}");
        assert!(cw_lang::parse(&text).1.is_empty());
    }
}
