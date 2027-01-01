//! Rules for the linter out of a design that is known to be good, such as a
//! maker's reference design: what each pin of its chips has around it. A
//! [`Finding`] is one such thing, wherever it is from, and can be written as
//! the file of a rule.

use std::collections::{BTreeMap, HashSet};

use cw_core::schematic::Schematic;
use cw_kicad::sch::LibSymbol;
use cw_lang::span::Span;
use cw_lang::units;
use cw_netlist::Netlist;

use crate::lint::{Circuit, Role, name};
use crate::lower::Lowered;
use crate::rules::{CHIP, Rules};

/// The kinds of parts that belong to a pin, the ones that say most first.
pub const KINDS: [&str; 6] =
    ["protection", "crystal", "resistor", "capacitor", "inductor", "diode"];

/// What some pins of a chip need.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// The chip's symbol, without its library.
    pub symbol: String,
    /// The names of the pins.
    pub pins: Vec<String>,
    /// One of [`KINDS`].
    pub part: String,
    /// `ground`, `supply` or `signal`; empty when that does not matter.
    pub to: String,
    /// The least and the most of its value, as the code writes one.
    pub least: Option<String>,
    pub most: Option<String>,
    /// Where it is from.
    pub why: String,
}

/// A text as TOML has it, on one line.
fn quoted(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    toml::Value::String(line).to_string()
}

/// `text` as a part of a rule's name.
pub fn slug(text: &str) -> String {
    let mut slug = String::new();
    for c in text.chars() {
        match c {
            c if c.is_ascii_alphanumeric() => slug.push(c.to_ascii_lowercase()),
            // Two inputs may differ by this only.
            '+' => slug.push('p'),
            _ if !slug.is_empty() && !slug.ends_with('-') => slug.push('-'),
            _ => {}
        }
    }
    slug.trim_end_matches('-').to_string()
}

fn short(text: &str, most: usize) -> &str {
    text.get(..most).unwrap_or(text).trim_end_matches('-')
}

impl Finding {
    /// A name for its rule, by the chip, the first pin and the part.
    pub fn rule_name(&self) -> String {
        let pin = slug(self.pins.first().map_or("", String::as_str));
        let (chip, part) = (slug(&self.symbol), &self.part);
        let words = [short(&chip, 15), short(&pin, 11), part.as_str()];
        words.into_iter().filter(|word| !word.is_empty()).collect::<Vec<_>>().join("-")
    }

    /// The value in words: `, 1uF or more`.
    fn value(&self) -> String {
        match (&self.least, &self.most) {
            (Some(least), Some(most)) if least == most => format!(" of {least}"),
            (Some(least), Some(most)) => format!(" of {least} to {most}"),
            (Some(least), None) => format!(" of {least} or more"),
            (None, Some(most)) => format!(" of {most} or less"),
            (None, None) => String::new(),
        }
    }

    /// The file of a rule that asks for it.
    pub fn text(&self) -> String {
        let no_braces = |text: &str| text.replace(['{', '}'], "");
        let (part, value) = (&self.part, no_braces(&self.value()));
        let symbol = no_braces(&self.symbol);
        let to = match self.to.as_str() {
            "" => String::new(),
            "signal" => " to another signal".into(),
            to => format!(" to {to}"),
        };
        let pins = self.pins.iter().map(|pin| quoted(pin)).collect::<Vec<_>>().join(", ");
        let mut text = format!(
            "about = {}\nwhy = {}\nmessage = {}\n\n[[pin]]\nsymbol = {}\nname = [{pins}]\n\n[needs]\npart = {}\n",
            quoted(&format!("{symbol} without its {part} at {}", no_braces(&self.pins.join(", ")))),
            quoted(&self.why),
            quoted(&format!("no {part}{value} from {{pins}}{to}: {symbol} asks for one")),
            quoted(&self.symbol),
            quoted(part),
        );
        if !self.to.is_empty() {
            // The chip's own ground, for there may be several.
            let to = if self.to == "ground" { "own ground" } else { &self.to };
            text += &format!("to = {}\n", quoted(to));
        }
        if self.least.is_some() || self.most.is_some() {
            let bound = |value: &Option<String>| quoted(value.as_deref().unwrap_or("any"));
            text += &format!("value = [{}, {}]\n", bound(&self.least), bound(&self.most));
        }
        text
    }

    /// Bounds around the value that a design has, which is one of many that
    /// do: half to double, and nothing when it is no number.
    pub fn around(value: &str, part: &str) -> (Option<String>, Option<String>) {
        let unit = match part {
            "capacitor" => "F",
            "inductor" => "H",
            _ => "",
        };
        let text = |number| format!("{}{unit}", engineering(number));
        let word = value.split_whitespace().next().unwrap_or_default();
        let number = units::parse_value(word, Span::new(0, 0)).map(|value| value.scaled());
        match number.filter(|number| *number > 0.0 && number.is_finite()) {
            Some(number) => (Some(text(number / 2.0)), Some(text(number * 2.0))),
            None => (None, None),
        }
    }
}

/// A number with the prefix that makes it short: `4.7k`, `50n`.
fn engineering(number: f64) -> String {
    const PREFIXES: [(f64, &str); 8] =
        [(1e9, "G"), (1e6, "M"), (1e3, "k"), (1.0, ""), (1e-3, "m"), (1e-6, "u"), (1e-9, "n"), (1e-12, "p")];
    let fits = PREFIXES.iter().find(|prefix| number >= prefix.0 * 0.9995);
    let (factor, prefix) = fits.unwrap_or(&PREFIXES[7]);
    let scaled = number / factor;
    let digits = if scaled >= 100.0 { 0 } else if scaled >= 10.0 { 1 } else { 2 };
    let text = format!("{scaled:.digits$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{text}{prefix}")
}

/// A chip of a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Chip {
    pub reference: String,
    /// Its symbol, without the library.
    pub symbol: String,
    /// The names of its pins, each once.
    pub pins: Vec<String>,
}

fn without_library(id: &str) -> &str {
    id.rsplit(':').next().unwrap_or(id)
}

/// The names of a symbol's pins as the rules know them, each once.
pub fn pins(symbol: &LibSymbol) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in symbol.pins.iter().map(name) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// The chips of a project.
pub fn chips(lowered: &Lowered) -> Vec<Chip> {
    let circuit = Circuit::new(lowered, Rules::built_in());
    let chips = circuit.parts.iter().filter(|part| part.kinds.contains(CHIP));
    chips
        .map(|part| {
            let mut pins: Vec<String> = part.pins.iter().map(|pin| name(pin.0)).collect();
            let mut seen = HashSet::new();
            pins.retain(|pin| seen.insert(pin.clone()));
            Chip { reference: part.reference.clone(), symbol: without_library(part.lib_id).into(), pins }
        })
        .collect()
}

/// Whether a pin is one for any use: `GPIO4`, `PB7`, `IO12`.
fn any_use(name: &str) -> bool {
    let name = name.split('/').next().unwrap_or(name).to_uppercase();
    let word = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let port = word.len() == 2 && word.starts_with('P') && word.as_bytes()[1] <= b'K' && word != "PG";
    word.len() < name.len() && (["GPIO", "IO", "GP"].contains(&word) || port)
}

/// What the chips of a design have at their pins, or only the one that is
/// called `only`, by its reference or its symbol. `source` names the design.
pub fn learn(
    schematic: &Schematic,
    library: &[LibSymbol],
    netlist: &Netlist,
    only: Option<&str>,
    source: &str,
) -> Vec<Finding> {
    let circuit = Circuit::of(schematic, library, netlist, Rules::built_in());
    // By chip, kind of part, goal and value.
    let mut found: BTreeMap<(String, usize, &str, String), Vec<String>> = BTreeMap::new();
    for chip in circuit.parts.iter().filter(|part| part.kinds.contains(CHIP)) {
        let symbol = without_library(chip.lib_id);
        let is = |only: &str| {
            [chip.reference.as_str(), symbol, chip.lib_id].iter().any(|name| name.eq_ignore_ascii_case(only))
        };
        if only.is_some_and(|only| !is(only)) {
            continue;
        }
        for (pin, role, net) in &chip.pins {
            let Some(net) = net.filter(|net| !circuit.grounds.contains(net)) else { continue };
            let fed = circuit.supplies.contains(&net);
            // One that is only held high needs nothing of its own.
            if fed && !matches!(role, Role::Supply | Role::Output) {
                continue;
            }
            for part in &circuit.parts {
                let [(_, _, Some(a)), (_, _, Some(b))] = part.pins[..] else { continue };
                if a == b || (a != net && b != net) {
                    continue;
                }
                let other = if a == net { b } else { a };
                let Some(kind) = KINDS.iter().position(|kind| part.kinds.contains(kind)) else {
                    continue;
                };
                // A light is there for the user, not for the chip.
                if part.lib_id.to_uppercase().contains("LED") {
                    continue;
                }
                let to = match other {
                    _ if circuit.grounds.contains(&other) => "ground",
                    _ if circuit.supplies.contains(&other) => "supply",
                    _ => "signal",
                };
                // What else is on a supply is there for other parts.
                if fed && (KINDS[kind], to) != ("capacitor", "ground") {
                    continue;
                }
                // What a pin for any use leads to is the design's own affair;
                // only its level at the start may matter to the chip.
                if any_use(&name(pin)) && (KINDS[kind] != "resistor" || to == "signal") {
                    continue;
                }
                let valued = ["resistor", "capacitor", "inductor"].contains(&KINDS[kind]);
                let value = if valued { part.value } else { "" };
                let pins = found.entry((symbol.into(), kind, to, value.into())).or_default();
                let name = name(pin);
                if !pins.contains(&name) {
                    pins.push(name);
                }
            }
        }
    }
    let finding = |((symbol, kind, to, value), pins): ((String, usize, &str, String), Vec<String>)| {
        let (least, most) = Finding::around(&value, KINDS[kind]);
        let part = KINDS[kind].to_string();
        let shown = if value.is_empty() { part.clone() } else { format!("{part} of {value}") };
        let why = format!("{source} has a {shown} there.");
        Finding { symbol, pins, part, to: to.into(), least, most, why }
    };
    found.into_iter().map(finding).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn learnt(code: &str, only: Option<&str>) -> Vec<Finding> {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = crate::lower_unrouted(&document).unwrap();
        learn(&lowered.schematic, &lowered.library, &lowered.netlist, only, "The example")
    }

    const DESIGN: &str = "part ldo { left 1 VIN, 2 EN\n right 5 OUT, 4 BYP\n bottom 3 GND }\nVCC = 5V\n\
        U1 = ldo\nVCC -- U1.VIN\nU1.GND -- GND\nR1 = 100k\nU1.EN -- R1 -- VCC\nC1 = 1uF\nVCC -- C1 -- GND\n\
        C2 = 10nF\nU1.BYP -- C2 -- GND\nC3 = 2.2uF\nU1.OUT -- C3 -- GND\n";

    #[test]
    fn a_design_tells_what_its_pins_need() {
        let found = learnt(DESIGN, None);
        let told: Vec<(&str, &str, &str, Option<&str>)> = found
            .iter()
            .map(|f| (f.pins[0].as_str(), f.part.as_str(), f.to.as_str(), f.least.as_deref()))
            .collect();
        assert!(told.contains(&("VIN", "capacitor", "ground", Some("500nF"))), "{told:?}");
        assert!(told.contains(&("EN", "resistor", "supply", Some("50k"))), "{told:?}");
        assert!(told.contains(&("BYP", "capacitor", "ground", Some("5nF"))), "{told:?}");
        assert!(told.contains(&("OUT", "capacitor", "ground", Some("1.1uF"))), "{told:?}");
        assert_eq!(told.len(), 4, "not the pull-up as one of VIN: {told:?}");
        assert!(learnt(DESIGN, Some("U2")).is_empty() && learnt(DESIGN, Some("LDO")).len() == 4);
    }

    #[test]
    fn every_finding_is_a_rule_that_its_own_design_keeps() {
        let (document, ..) = cw_lang::parse(DESIGN);
        let lowered = crate::lower_unrouted(&document).unwrap();
        let bare = DESIGN.replace("C2 = 10nF\nU1.BYP -- C2 -- GND\n", "U1.BYP -- x\nJ1 = connector\nJ1.1 -- x\nJ1.2 -- GND\n");
        let (document, ..) = cw_lang::parse(&bare);
        let without = crate::lower_unrouted(&document).unwrap();
        let mut rules = Rules::built_in().clone();
        rules.all.clear();
        for finding in learnt(DESIGN, None) {
            let rule = Rules::built_in().read(&finding.rule_name(), &finding.text());
            rules.put(rule.unwrap_or_else(|error| panic!("{error}\n{}", finding.text())));
        }
        assert_eq!(rules.all.len(), 4, "each has its own name");
        assert_eq!(crate::lint(&lowered, &[DESIGN], &rules), []);
        let broken = crate::lint(&without, &[&bare], &rules);
        assert!(broken.len() == 1 && broken[0].message.contains("5nF to 20nF from `BYP`"), "{broken:?}");
    }

    #[test]
    fn a_rule_can_be_made_of_any_words() {
        let finding = Finding {
            symbol: "X{1}\"".into(),
            pins: vec!["IN+".into(), "A\\B".into()],
            part: "resistor".into(),
            to: "signal".into(),
            least: Some("1k".into()),
            most: None,
            why: "\"quoted\"\nand = 'more' {x}".into(),
        };
        let rule = Rules::built_in().read(&finding.rule_name(), &finding.text());
        assert_eq!(rule.unwrap_or_else(|e| panic!("{e}\n{}", finding.text())).name, "x-1-inp-resistor");
    }

    #[test]
    fn pins_for_any_use() {
        assert!(["GPIO25", "IO0", "PB7", "GPIO4/SDA"].iter().all(|name| any_use(name)));
        assert!(["VIO", "PG", "IOVDD", "SCL", "P1", "XIN", "PGOOD"].iter().all(|name| !any_use(name)));
    }

    #[test]
    fn numbers_are_short() {
        for (number, text) in [(4700.0, "4.7k"), (5e-8, "50n"), (0.5, "500m"), (1e-6, "1u"), (999.99, "1k"), (220.0, "220")] {
            assert_eq!(engineering(number), text);
        }
        assert_eq!(Finding::around("DNP", "resistor"), (None, None));
        assert_eq!(Finding::around("100nF 16V", "capacitor").0.as_deref(), Some("50nF"));
    }
}
