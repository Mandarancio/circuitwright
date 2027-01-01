//! The rules of the linter, as files: `docs/rules.md` tells how one is
//! written. The usual ones are in `rules/` of this crate and are built in; a
//! project has its own in the folder `rules` beside its first file. A rule
//! only ever warns, so one from elsewhere can do no harm.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use cw_lang::span::Span;
use cw_lang::units;
use serde::Deserialize;
use serde::de::{self, Deserializer, SeqAccess, Visitor};

/// The folder of a project's own rules.
pub const FOLDER: &str = "rules";
/// The file that adds kinds of parts and interfaces.
const NAMES: &str = "names";

macro_rules! built_in {
    ($($name:literal),*) => {
        [$(($name, include_str!(concat!("../rules/", $name, ".toml")))),*]
    };
}

/// The rules that come with the program, by name.
const BUILT_IN: [(&str, &str); 9] = built_in![
    "decoupling", "unconnected", "outputs", "pull-up", "i2c-pull-up", "usb-esd", "crystal-load", "fpga-bank",
    "fpga-clock"
];

pub(crate) const ROLES: [&str; 5] = ["supply", "ground", "input", "output", "open-collector"];
const NETS: [&str; 3] = ["signal", "supply", "ground"];
const GOALS: [&str; 5] = ["supply", "ground", "signal", "own supply", "own ground"];
/// A bound of a value that is none.
const ANY: &str = "any";
/// The kind of part that is known by its pins.
pub(crate) const CHIP: &str = "chip";

/// One or several patterns: `"SDA*"`, `["SDA", "SCL", "!SCLK"]`. `*` is any
/// text, `?` any letter, and `!` leaves out what follows.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Words(Vec<String>);

impl Words {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether something with these `names` is meant; anything is when there
    /// are no patterns.
    pub fn fit(&self, names: &[&str]) -> bool {
        let any = |pattern: &str| names.iter().any(|name| matches(pattern, name));
        let mut wanted = self.0.iter().filter(|word| !word.starts_with('!')).peekable();
        let none = wanted.peek().is_none();
        (none || wanted.any(|word| any(word)))
            && !self.0.iter().filter_map(|word| word.strip_prefix('!')).any(any)
    }

    fn add(&mut self, other: Words) {
        self.0.extend(other.0);
    }

    /// Whether each is one of `known`.
    fn check(&self, what: &str, known: &[&str]) -> Result<(), String> {
        let bare = |word: &String| word.trim_start_matches('!').to_string();
        match self.0.iter().map(bare).find(|word| !known.contains(&word.as_str())) {
            Some(word) => Err(format!("there is no {what} `{word}`: they are {}", known.join(", "))),
            None => Ok(()),
        }
    }
}

impl<'de> Deserialize<'de> for Words {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;
        impl<'de> Visitor<'de> for Either {
            type Value = Words;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a text, or several as [\"a\", \"b\"]")
            }
            fn visit_str<E: de::Error>(self, word: &str) -> Result<Words, E> {
                Ok(Words(vec![word.into()]))
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut words: A) -> Result<Words, A::Error> {
                let mut all = Vec::new();
                while let Some(word) = words.next_element()? {
                    all.push(word);
                }
                match all.is_empty() {
                    true => Err(de::Error::custom("this needs a text within the brackets")),
                    false => Ok(Words(all)),
                }
            }
        }
        deserializer.deserialize_any(Either)
    }
}

/// Whether `pattern`, with its `*` and `?`, is the whole of `text`. Capital
/// letters make no difference.
fn matches(pattern: &str, text: &str) -> bool {
    let letters = |text: &str| text.to_lowercase().chars().collect::<Vec<char>>();
    let (pattern, text) = (letters(pattern), letters(text));
    // Where each beginning of the pattern can end in the text.
    let mut ends: Vec<bool> = (0..=text.len()).map(|at| at == 0).collect();
    for letter in pattern {
        let mut next = vec![false; ends.len()];
        for at in 0..ends.len() {
            next[at] = match letter {
                '*' => ends[at] || (at > 0 && next[at - 1]),
                _ => at > 0 && ends[at - 1] && (letter == '?' || letter == text[at - 1]),
            };
        }
        ends = next;
    }
    ends[text.len()]
}

/// The pins that a rule is about: those that all of this fits.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pins {
    #[serde(default)]
    pub part: Words,
    #[serde(default)]
    pub symbol: Words,
    #[serde(default)]
    pub role: Words,
    #[serde(default)]
    pub name: Words,
    #[serde(default)]
    pub net: Words,
    #[serde(default)]
    pub interface: Words,
    #[serde(default)]
    pub on: Words,
}

/// What has to be on the net of a pin.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Needs {
    #[serde(default)]
    pub part: Words,
    #[serde(default)]
    pub symbol: Words,
    /// Where another pin of it goes.
    #[serde(default)]
    pub to: Words,
    /// The least and the most of its value; `any` for no bound.
    value: Option<[String; 2]>,
    /// How far from the pin it may be on the board, in millimetres. Each
    /// part then needs one of its own.
    pub within: Option<f64>,
    /// The kinds of parts it may be behind.
    #[serde(default)]
    pub through: Words,
}

impl Needs {
    /// Whether a part's value is as it should be. One that is no number
    /// cannot be judged.
    pub fn fits_value(&self, value: &str) -> bool {
        let number = |text: &str| Some(units::parse_value(text, Span::new(0, 0))?.scaled());
        let Some([least, most]) = &self.value else { return true };
        let Some(value) = number(value.split_whitespace().next().unwrap_or_default()) else { return true };
        // A little more, for 4.7k is no round number to a computer.
        number(least).is_none_or(|least| value >= least * 0.999)
            && number(most).is_none_or(|most| value <= most * 1.001)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Per {
    #[default]
    Part,
    Net,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    about: String,
    #[serde(default)]
    why: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    off: bool,
    #[serde(default)]
    per: Per,
    #[serde(default)]
    pin: Vec<Pins>,
    #[serde(default)]
    connected: bool,
    #[serde(default)]
    one_per_net: bool,
    #[serde(default)]
    bank_voltage: bool,
    #[serde(default)]
    clock_pin: bool,
    needs: Option<Needs>,
}

/// What a rule asks of its pins.
#[derive(Debug, Clone)]
pub(crate) enum Asks {
    /// To be connected to something.
    Connected,
    /// To be of one part only on their net.
    OnePerNet,
    /// Of an FPGA's pins: that what is on their net has the voltage of their bank.
    BankVoltage,
    /// Of an FPGA's pins: that a clock comes in on one made for it.
    ClockPin,
    Needs(Needs),
}

#[derive(Debug, Clone)]
pub struct Rule {
    pub name: String,
    /// What it warns of.
    pub about: String,
    /// The reason for it, or where it is from.
    pub why: String,
    /// The file as it is written.
    pub text: String,
    pub built_in: bool,
    /// Whether the project does without it.
    pub off: bool,
    pub(crate) message: String,
    pub(crate) per: Per,
    pub(crate) pins: Vec<Pins>,
    pub(crate) asks: Asks,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Kind {
    #[serde(default)]
    symbol: Words,
    #[serde(default)]
    reference: Words,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Interface {
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub pin: Words,
    #[serde(default)]
    pub net: Words,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NamesFile {
    #[serde(default)]
    kind: BTreeMap<String, Kind>,
    #[serde(default)]
    interface: BTreeMap<String, Interface>,
}

/// The rules in force, and the words they use.
#[derive(Debug, Clone, Default)]
pub struct Rules {
    pub all: Vec<Rule>,
    names: NamesFile,
    /// The files that cannot be read, by the name of the rule, and why.
    pub wrong: BTreeMap<String, String>,
}

/// Whether `name` can be that of a rule: `i2c-pull-up`. It is that of a file
/// too, so nothing else is let through.
pub fn is_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    (1..=40).contains(&name.len())
        && name.chars().all(plain)
        && !name.starts_with('-')
        && !name.ends_with('-')
        && name != NAMES
}

/// An error in a file, with its line.
fn wrong(error: &toml::de::Error, text: &str) -> String {
    let message = error.message().trim().replace('\n', " ");
    match error.span().and_then(|span| text.get(..span.start)) {
        Some(before) => format!("line {}: {message}", before.matches('\n').count() + 1),
        None => message,
    }
}

impl Rules {
    /// Those that come with the program.
    pub fn built_in() -> &'static Rules {
        static RULES: OnceLock<Rules> = OnceLock::new();
        RULES.get_or_init(|| {
            let mut rules = Rules::default();
            rules.add_names(include_str!("../rules/names.toml"));
            for (name, text) in BUILT_IN {
                rules.add(name, text);
                rules.all.iter_mut().for_each(|rule| rule.built_in = true);
            }
            rules
        })
    }

    /// Those of the project in `folder`: the built-in ones and its own. One
    /// of its own replaces the built-in one of the same name.
    pub fn of(folder: &Path) -> Rules {
        let mut rules = Self::built_in().clone();
        let mut files = files(&folder.join(FOLDER));
        // The words first, which the others use.
        files.sort_by_key(|(name, _)| name != NAMES);
        for (name, text) in files {
            match text {
                Err(error) => _ = rules.wrong.insert(name, error),
                Ok(text) if name == NAMES => rules.add_names(&text),
                Ok(text) => rules.add(&name, &text),
            }
        }
        rules
    }

    fn add_names(&mut self, text: &str) {
        match toml::from_str::<NamesFile>(text) {
            Ok(names) if names.kind.contains_key(CHIP) => {
                let message = format!("`{CHIP}` is any part with a supply pin: use another word");
                self.wrong.insert(NAMES.into(), message);
            }
            Ok(names) => {
                for (name, kind) in names.kind {
                    let known = self.names.kind.entry(name).or_default();
                    known.symbol.add(kind.symbol);
                    known.reference.add(kind.reference);
                }
                for (name, interface) in names.interface {
                    let known = self.names.interface.entry(name).or_default();
                    known.pin.add(interface.pin);
                    known.net.add(interface.net);
                    if !interface.about.is_empty() {
                        known.about = interface.about;
                    }
                }
            }
            Err(error) => _ = self.wrong.insert(NAMES.into(), wrong(&error, text)),
        }
    }

    /// Adds the rule of a file, in place of one with its name.
    fn add(&mut self, name: &str, text: &str) {
        match self.read(name, text) {
            Ok(rule) => self.put(rule),
            Err(error) => _ = self.wrong.insert(name.into(), error),
        }
    }

    pub fn put(&mut self, rule: Rule) {
        match self.all.iter_mut().find(|known| known.name == rule.name) {
            Some(known) => *known = rule,
            None => self.all.push(rule),
        }
    }

    /// Reads a rule, without adding it. The error is for who wrote it.
    pub fn read(&self, name: &str, text: &str) -> Result<Rule, String> {
        if !is_name(name) {
            return Err(format!("`{name}` cannot be the name of a rule: take small letters, digits and `-`"));
        }
        let file: RuleFile = toml::from_str(text).map_err(|error| wrong(&error, text))?;
        if file.about.trim().is_empty() {
            return Err("`about` is to say what the rule warns of".into());
        }
        let mut asks = Vec::new();
        asks.extend(file.connected.then_some(Asks::Connected));
        asks.extend(file.one_per_net.then_some(Asks::OnePerNet));
        asks.extend(file.bank_voltage.then_some(Asks::BankVoltage));
        asks.extend(file.clock_pin.then_some(Asks::ClockPin));
        asks.extend(file.needs.map(Asks::Needs));
        let asks = match (asks.pop(), asks.is_empty()) {
            (Some(asks), true) => asks,
            (None, _) if file.off => Asks::Connected,
            _ => return Err("a rule has one of `[needs]`, `connected = true`, `one_per_net = true`, `bank_voltage = true` and `clock_pin = true`".into()),
        };
        if !file.off {
            if file.pin.is_empty() {
                return Err("`[[pin]]` is to say which pins the rule is about".into());
            }
            if file.message.trim().is_empty() {
                return Err("`message` is to say what is wrong and what to do".into());
            }
        }
        if let Some(open) = file.message.replace("{pins}", "").find(['{', '}']) {
            return Err(format!(
                "`message` can have only {{pins}} in braces, not what is at letter {}",
                open + 1
            ));
        }
        let kinds: Vec<&str> =
            self.names.kind.keys().map(String::as_str).chain([CHIP]).collect();
        let interfaces: Vec<&str> = self.interfaces().collect();
        for pins in &file.pin {
            let all = [
                &pins.part, &pins.symbol, &pins.role, &pins.name, &pins.net, &pins.interface, &pins.on,
            ];
            if all.iter().all(|words| words.is_empty()) {
                return Err("a `[[pin]]` with nothing in it would be every pin".into());
            }
            pins.part.check("kind of part", &kinds)?;
            pins.role.check("role", &ROLES)?;
            pins.interface.check("interface", &interfaces)?;
            pins.on.check("kind of net", &NETS)?;
        }
        if let Asks::Needs(needs) = &asks {
            if needs.part.is_empty() && needs.symbol.is_empty() {
                return Err("`[needs]` is to say which `part` or `symbol`".into());
            }
            needs.part.check("kind of part", &kinds)?;
            needs.through.check("kind of part", &kinds)?;
            needs.to.check("place to go to", &GOALS)?;
            if needs.within.is_some_and(|within| within.is_nan() || within <= 0.0) {
                return Err("`within` is a distance in millimetres, more than 0".into());
            }
            for value in needs.value.iter().flatten().filter(|value| *value != ANY) {
                if units::parse_value(value, Span::new(0, 0)).is_none() {
                    return Err(format!("`{value}` is no value: write it as in the code, `4.7k`"));
                }
            }
        }
        Ok(Rule {
            name: name.into(),
            about: file.about,
            why: file.why,
            text: text.into(),
            built_in: false,
            off: file.off,
            message: file.message,
            per: file.per,
            pins: file.pin,
            asks,
        })
    }

    /// Whether there is a rule `name`, be it off or not to be read.
    pub fn knows(&self, name: &str) -> bool {
        self.wrong.contains_key(name) || self.all.iter().any(|rule| rule.name == name)
    }

    /// The interfaces there are.
    pub fn interfaces(&self) -> impl Iterator<Item = &str> {
        self.names.interface.keys().map(String::as_str)
    }

    /// The interfaces that a pin or a net are of, by their names.
    pub(crate) fn interfaces_of(&self, pin: &str, net: &str) -> BTreeSet<&str> {
        // Of a net in a circuit in use, `F1.sda`, the last word does too.
        let last = net.rsplit('.').next().unwrap_or(net);
        let of = |interface: &Interface| {
            (!interface.pin.is_empty() && interface.pin.fit(&[pin]))
                || (!interface.net.is_empty() && interface.net.fit(&[net, last]))
        };
        let all = self.names.interface.iter();
        all.filter(|(_, interface)| of(interface)).map(|(name, _)| name.as_str()).collect()
    }

    /// The kinds that a part is of, by its symbol and the letters of its
    /// reference; whether it is a chip is for its pins to tell.
    pub(crate) fn kinds_of(&self, symbol: &str, letters: &str) -> BTreeSet<&str> {
        let is = |kind: &Kind| {
            (!kind.symbol.is_empty() && kind.symbol.fit(&[symbol]))
                || (!kind.reference.is_empty() && kind.reference.fit(&[letters]))
        };
        self.names.kind.iter().filter(|(_, kind)| is(kind)).map(|(name, _)| name.as_str()).collect()
    }
}

/// The rules in a folder, by name, each with its text or why that cannot be
/// read.
pub fn files(folder: &Path) -> Vec<(String, Result<String, String>)> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut files: Vec<_> = entries
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let toml = path.extension().is_some_and(|extension| extension == "toml");
            let name = path.file_stem()?.to_str()?.to_string();
            (toml && path.is_file())
                .then(|| (name, std::fs::read_to_string(&path).map_err(|error| error.to_string())))
        })
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_rules_can_be_read() {
        let rules = Rules::built_in();
        assert_eq!(rules.wrong, BTreeMap::new());
        assert_eq!(rules.all.len(), BUILT_IN.len());
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("rules");
        // Each file is built in: one more, for the words.
        assert_eq!(files(&folder).len(), BUILT_IN.len() + 1);
    }

    #[test]
    fn patterns() {
        for (pattern, text) in
            [("SDA*", "sda_1"), ("*_SDA", "I2C1_SDA"), ("D?+", "D1+"), ("*:*ESD*", "elec-part:my_esd"), ("*", "")]
        {
            assert!(matches(pattern, text), "{pattern} {text}");
        }
        for (pattern, text) in [("SDA", "SDA1"), ("D?+", "D+"), ("*_SDA", "SDA"), ("", "a")] {
            assert!(!matches(pattern, text), "{pattern} {text}");
        }
        let words = Words(vec!["SCL?".into(), "!SCLK".into()]);
        assert!(words.fit(&["SCL1"]) && !words.fit(&["SCLK"]) && !words.fit(&["SDA"]));
        assert!(Words(vec!["!a".into()]).fit(&["b"]) && Words::default().fit(&[]));
    }

    #[test]
    fn mistakes_are_told_with_their_place() {
        let read = |text: &str| Rules::built_in().read("x", text).unwrap_err();
        let good = "about = \"a\"\nmessage = \"m {pins}\"\nconnected = true\n[[pin]]\nrole = \"input\"\n";
        assert!(Rules::built_in().read("x", good).is_ok());
        assert!(Rules::built_in().read("../x", good).is_err());
        for (from, to, says) in [
            ("role =", "rôle =", "line 5"),
            ("role =", "roles =", "line 5: unknown field `roles`"),
            ("\"input\"", "3", "a text, or several"),
            ("\"input\"", "\"in\"", "no role `in`: they are supply"),
            ("role = \"input\"", "interface = \"i3c\"", "no interface `i3c`: they are i2c, usb"),
            ("role = \"input\"", "", "every pin"),
            ("{pins}", "{pin}", "only {pins}"),
            ("connected = true", "", "one of"),
            ("connected = true", "connected = true\none_per_net = true", "one of"),
            ("about = \"a\"", "", "missing field `about`"),
        ] {
            let told = read(&good.replace(from, to));
            assert!(told.contains(says), "{to}: {told}");
        }
    }
}
