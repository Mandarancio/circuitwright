//! A new part, before it is code: from a standard package and a list of
//! pins, or from a symbol with a footprint.

use crate::catalogue::{Catalogue, Entry, Sort};

/// A family of standard packages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Family {
    pub name: &'static str,
    /// The library and how the names begin.
    library: &'static str,
    prefix: &'static str,
    /// The numbers of pins it usually has.
    pub pins: &'static [usize],
}

/// The packages new parts usually come in.
pub const FAMILIES: [Family; 17] = [
    Family { name: "DIP", library: "Package_DIP", prefix: "DIP-", pins: &[4, 6, 8, 14, 16, 18, 20, 24, 28, 40] },
    Family { name: "SOIC", library: "Package_SO", prefix: "SOIC-", pins: &[8, 14, 16, 18, 20, 24, 28] },
    Family { name: "SSOP", library: "Package_SO", prefix: "SSOP-", pins: &[8, 14, 16, 20, 24, 28] },
    Family { name: "TSSOP", library: "Package_SO", prefix: "TSSOP-", pins: &[8, 14, 16, 20, 24, 28, 38] },
    Family { name: "MSOP", library: "Package_SO", prefix: "MSOP-", pins: &[8, 10, 12, 16] },
    Family { name: "SOT-23", library: "Package_TO_SOT_SMD", prefix: "SOT-23", pins: &[3, 5, 6, 8] },
    Family { name: "SOT-223", library: "Package_TO_SOT_SMD", prefix: "SOT-223", pins: &[3, 4] },
    Family { name: "SC-70", library: "Package_TO_SOT_SMD", prefix: "SOT-3", pins: &[3, 5, 6] },
    Family { name: "TO-92", library: "Package_TO_SOT_THT", prefix: "TO-92", pins: &[2, 3] },
    Family { name: "TO-220", library: "Package_TO_SOT_THT", prefix: "TO-220", pins: &[2, 3, 5] },
    Family { name: "TO-252", library: "Package_TO_SOT_SMD", prefix: "TO-252", pins: &[2, 3, 5] },
    Family { name: "QFN", library: "Package_DFN_QFN", prefix: "QFN-", pins: &[12, 16, 20, 24, 28, 32, 40, 48, 56, 64] },
    Family { name: "DFN", library: "Package_DFN_QFN", prefix: "DFN-", pins: &[6, 8, 10, 12, 14] },
    Family { name: "LQFP", library: "Package_QFP", prefix: "LQFP-", pins: &[32, 44, 48, 64, 80, 100, 144] },
    Family { name: "TQFP", library: "Package_QFP", prefix: "TQFP-", pins: &[32, 44, 48, 64, 80, 100, 144] },
    Family { name: "Pin header", library: "Connector_PinHeader_2.54mm", prefix: "PinHeader_1x", pins: &[2, 3, 4, 5, 6, 8, 10] },
    Family { name: "Screw terminal", library: "TerminalBlock_Phoenix", prefix: "TerminalBlock_Phoenix_MKDS-1,5-", pins: &[2, 3, 4, 5, 6, 8] },
];

/// Marks of a footprint for special cases, which the usual one has not.
const SPECIAL: [&str; 6] = ["ThermalVias", "HandSolder", "Clearance", "LongPads", "Socket", "Horizontal"];

impl Family {
    /// The place in [`FAMILIES`] of the one a footprint is of.
    pub fn of(footprint: &str) -> Option<usize> {
        let (library, name) = footprint.split_once(':')?;
        FAMILIES.iter().position(|family| family.library == library && name.starts_with(family.prefix))
    }

    /// Its footprints with `pins` pins, the plainest first.
    pub fn footprints<'a>(&self, catalogue: &'a Catalogue, pins: usize) -> Vec<&'a Entry> {
        let ours = |entry: &&Entry| {
            let numbered = !self.prefix.ends_with('-') || self.prefix.contains(',') || {
                let rest = &entry.name()[self.prefix.len()..];
                rest.split(|c: char| !c.is_ascii_digit()).next() == Some(pins.to_string().as_str())
            };
            entry.pins == pins || (numbered && entry.pins == pins + 1)
        };
        let mut found: Vec<&Entry> = catalogue
            .entries
            .iter()
            .filter(|entry| entry.sort == Sort::Footprint && entry.library() == self.library)
            .filter(|entry| entry.name().starts_with(self.prefix))
            .filter(ours)
            .collect();
        let special = |entry: &Entry| SPECIAL.iter().filter(|word| entry.name().contains(**word)).count();
        found.sort_by_key(|entry| {
            let more = entry.pins != pins && !self.prefix.ends_with('-');
            (special(entry), more, !entry.model, entry.name().len(), entry.id.clone())
        });
        found
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pin {
    pub number: String,
    pub name: String,
}

/// A part being made.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub name: String,
    /// What it is, for the remark above it.
    pub about: String,
    pub datasheet: String,
    /// A library symbol, in place of pins.
    pub symbol: Option<String>,
    pub pins: Vec<Pin>,
    pub footprint: String,
}

/// Whether the code can use `text` as a name.
pub fn is_name(text: &str) -> bool {
    let first = text.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_');
    first && text.chars().all(|c| c.is_alphanumeric() || c == '_')
}

/// `text` as a name for the code: `NE555DR(XBLW)` is `ne555dr_xblw`.
pub fn as_name(text: &str) -> String {
    let mut name = String::new();
    for c in text.trim().chars() {
        match c.is_alphanumeric() {
            true => name.extend(c.to_lowercase()),
            false if !name.is_empty() && !name.ends_with('_') => name.push('_'),
            false => {}
        }
    }
    let name = name.trim_end_matches('_');
    match name.starts_with(|c: char| c.is_ascii_digit()) {
        true => format!("p{name}"),
        false => name.to_string(),
    }
}

/// Reads a list of pins as it is copied from a data sheet: a pin in each
/// line, `1 VCC`, `1: VCC` or `VCC 1`, or only the names in their order.
pub fn pins_from(text: &str) -> Vec<Pin> {
    let number = |word: &str| {
        let digits = word.trim_start_matches(|c: char| c.is_ascii_uppercase());
        !digits.is_empty()
            && word.len() - digits.len() <= 2
            && digits.chars().all(|c| c.is_ascii_digit())
    };
    let mut pins: Vec<Pin> = Vec::new();
    let lines = text.split(['\n', ';']).flat_map(|line| {
        // `VCC, GND, OUT` in one line.
        let listed = line.contains(',') && !line.contains('\t');
        line.split(move |c| listed && c == ',').map(str::trim).collect::<Vec<_>>()
    });
    for line in lines.filter(|line| !line.is_empty()) {
        let mut words = line.split(|c: char| c.is_whitespace() || c == ':' || c == '=').filter(|w| !w.is_empty());
        let (Some(first), second) = (words.next(), words.next()) else { continue };
        let plain = |word: &str| word.chars().all(|c| c.is_ascii_digit());
        let (number, name) = match second {
            Some(second) if number(first) && (plain(first) || !plain(second)) => (first.to_string(), second),
            Some(second) if number(second) => (second.to_string(), first),
            None if plain(first) => (first.to_string(), ""),
            _ => ((pins.len() + 1).to_string(), first),
        };
        if pins.iter().all(|pin| pin.number != number) {
            pins.push(Pin { number, name: name.trim_matches('"').to_string() });
        }
    }
    pins
}

/// Where a pin of this name is usually drawn, when that is told by it.
fn side(name: &str) -> Option<&'static str> {
    let name = name.to_uppercase();
    let name = name.trim_end_matches(|c: char| c.is_ascii_digit());
    match name {
        "VCC" | "VDD" | "VDDA" | "VDDIO" | "AVDD" | "DVDD" | "VBAT" | "V+" | "VS+" | "VIN" | "3V" | "VCCA" => Some("top"),
        "GND" | "VSS" | "VSSA" | "AGND" | "DGND" | "PGND" | "V-" | "VEE" | "VS-" | "EP" | "PAD" => Some("bottom"),
        _ => None,
    }
}

impl Draft {
    /// A draft with `count` pins that have no names yet.
    pub fn with_pins(&mut self, count: usize) {
        let number = |n: usize| Pin { number: n.to_string(), name: String::new() };
        self.pins.truncate(count);
        self.pins.extend((self.pins.len() + 1..=count).map(number));
    }

    /// What is still missing, in words.
    pub fn problem(&self) -> Option<String> {
        if self.name.is_empty() {
            return Some("Give the part a name".into());
        }
        if !is_name(&self.name) {
            return Some(format!("The name may have letters, digits and _, as in {}", as_name(&self.name)));
        }
        if self.symbol.is_some() {
            return None;
        }
        if self.pins.is_empty() {
            return Some("Add its pins".into());
        }
        for (index, pin) in self.pins.iter().enumerate() {
            let plain = !pin.number.is_empty() && pin.number.chars().all(|c| c.is_ascii_alphanumeric());
            if !plain {
                return Some(format!("Pin {} needs a number, such as 1 or A1", index + 1));
            }
            if self.pins[..index].iter().any(|other| other.number == pin.number) {
                return Some(format!("There are two pins {}", pin.number));
            }
        }
        None
    }

    /// The part as code: `part ne555 { … }`.
    pub fn code(&self) -> String {
        let mut code = String::new();
        for remark in [&self.about, &self.datasheet] {
            let line = remark.split_whitespace().collect::<Vec<_>>().join(" ");
            if !line.is_empty() {
                code += &format!("# {line}\n");
            }
        }
        code += &format!("part {} {{\n", self.name);
        if let Some(symbol) = &self.symbol {
            code += &format!("    symbol \"{symbol}\"\n");
        } else {
            let written = |pin: &Pin| match pin.name.trim() {
                "" => pin.number.clone(),
                name if is_name(name) => format!("{} {name}", pin.number),
                name => format!("{} \"{}\"", pin.number, name.replace('"', "'")),
            };
            let on = |wanted: Option<&str>| {
                let pins = self.pins.iter().filter(move |pin| side(pin.name.trim()) == wanted);
                pins.map(written).collect::<Vec<_>>()
            };
            for (word, wanted) in [("pins", None), ("top", Some("top")), ("bottom", Some("bottom"))] {
                let pins = on(wanted);
                // A few to a line.
                let lines: Vec<String> = pins.chunks(8).map(|some| some.join(", ")).collect();
                if !lines.is_empty() {
                    let next = format!(",\n    {}", " ".repeat(word.len() + 1));
                    code += &format!("    {word} {}\n", lines.join(&next));
                }
            }
        }
        if !self.footprint.is_empty() {
            code += &format!("    footprint \"{}\"\n", self.footprint);
        }
        code + "}\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(text: &str) -> String {
        let pins = pins_from(text).into_iter().map(|pin| format!("{}={}", pin.number, pin.name));
        pins.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_list_of_pins_may_be_pasted_as_it_comes() {
        assert_eq!(pins("1 GND\n2 TRIG\n3: OUT"), "1=GND 2=TRIG 3=OUT");
        assert_eq!(pins("GND, TRIG, OUT"), "1=GND 2=TRIG 3=OUT");
        assert_eq!(pins("GND\t1\tGround\nVCC\t8\tSupply"), "1=GND 8=VCC");
        assert_eq!(pins("A1 VIN\nB2 GND\n"), "A1=VIN B2=GND");
        assert_eq!(pins("PA9 21\nPA10 22"), "21=PA9 22=PA10");
        assert_eq!(pins("1\n2\n"), "1= 2=");
    }

    #[test]
    fn a_name_for_the_code_is_made_of_any() {
        assert_eq!(as_name("NE555DR(XBLW)"), "ne555dr_xblw");
        assert_eq!(as_name("74HC595"), "p74hc595");
        assert!(is_name(&as_name("ESP32-WROOM-32E")));
    }

    #[test]
    fn a_draft_becomes_code_that_means_it() {
        let mut draft = Draft {
            name: "timer".into(),
            about: "A timer".into(),
            pins: pins_from("1 GND\n2 TRIG\n3 OUT\n4 RESET\n5 IN+\n8 VCC"),
            footprint: "Package_DIP:DIP-8_W7.62mm".into(),
            ..Draft::default()
        };
        assert_eq!(draft.problem(), None);
        let code = draft.code();
        assert!(code.starts_with("# A timer\npart timer {\n    pins 2 TRIG, 3 OUT, 4 RESET, 5 \"IN+\"\n"), "{code}");
        let used = format!("{code}VCC = 5V\nU1 = timer\nVCC -- U1.VCC\nU1.GND -- GND\nU1.OUT -- R1 -- GND\nR1 = 1k\n");
        let (document, problems, _) = cw_lang::parse(&used);
        assert!(problems.is_empty(), "{problems:?}\n{used}");
        cw_doc::lower(&document).unwrap();
        draft.pins[1].number = "1".into();
        assert_eq!(draft.problem().as_deref(), Some("There are two pins 1"));
        draft.name = "a b".into();
        assert!(draft.problem().unwrap().contains("a_b"));
    }

    #[test]
    fn every_family_has_footprints_for_its_pins() {
        let catalogue = Catalogue::current();
        if catalogue.get(Sort::Footprint, "Package_DIP:DIP-8_W7.62mm").is_none() {
            return;
        }
        for family in FAMILIES {
            for pins in family.pins {
                let found = family.footprints(&catalogue, *pins);
                assert!(!found.is_empty(), "{} {pins}", family.name);
            }
        }
        assert_eq!(Family::of("Package_SO:SOIC-8_3.9x4.9mm_P1.27mm").map(|at| FAMILIES[at].name), Some("SOIC"));
        assert_eq!(Family::of("Else:X"), None);
        let usual = |name: &str, pins| {
            let family = FAMILIES.iter().find(|family| family.name == name).unwrap();
            family.footprints(&catalogue, pins)[0].name().to_string()
        };
        assert_eq!(usual("DIP", 8), "DIP-8_W7.62mm");
        assert_eq!(usual("SOIC", 8), "SOIC-8_3.9x4.9mm_P1.27mm");
        assert_eq!(usual("SOT-23", 3), "SOT-23");
    }
}
