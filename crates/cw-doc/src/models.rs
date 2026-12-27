//! SPICE model files: what models are in one, and what a part needs of it.
//!
//! Only `.subckt` and `.model` blocks, and the `.param` and `.func` lines
//! they may use, are ever taken out of a file. Commands in it, which
//! ngspice would run, are not.

use std::collections::BTreeMap;

/// A model in a file.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Model {
    /// Its name, as the file writes it.
    pub name: String,
    pub kind: Kind,
    /// Its lines.
    text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    /// A circuit of its own, by the names of its connections.
    Circuit(Vec<String>),
    /// A device, such as `D` or `NPN`.
    Device(String),
}

/// What one file has.
#[derive(Debug, Default)]
pub(crate) struct Library {
    pub models: Vec<Model>,
    /// `.param` and `.func` lines outside of any model.
    settings: String,
    /// Files it includes, which are not read.
    pub includes: Vec<String>,
}

impl Library {
    pub fn parse(text: &str) -> Self {
        let mut library = Self::default();
        let mut lines = text.lines().peekable();
        let mut commands = false;
        // The circuit being read, how deep in others, and its text.
        let mut circuit: Option<(Model, usize)> = None;
        while let Some(line) = lines.next() {
            // A statement and the lines that continue it.
            let mut statement = plain(line);
            while let Some(next) = lines.peek() {
                match next.trim_start().chars().next() {
                    Some('+') => statement.push_str(&format!("\n{}", plain(next))),
                    // A comment may stand between, a blank line too.
                    Some('*') | None if continues(lines.clone()) => {}
                    _ => break,
                }
                lines.next();
            }
            let joined = statement.replace("\n+", " ").replace('\n', " ");
            let words: Vec<&str> =
                joined.split([' ', '\t', ',']).filter(|word| !word.is_empty()).collect();
            let first = words.first().map(|word| word.to_lowercase()).unwrap_or_default();
            match first.as_str() {
                ".control" => commands = true,
                ".endc" => commands = false,
                _ if commands || first.starts_with('*') || first.is_empty() => {}
                ".subckt" => match &mut circuit {
                    Some((model, depth)) => {
                        *depth += 1;
                        model.add(&statement);
                    }
                    None => {
                        let Some(name) = words.get(1) else { continue };
                        let kind = Kind::Circuit(connections(&words[2..]));
                        let mut model = Model { name: name.to_string(), kind, text: String::new() };
                        model.add(&statement);
                        circuit = Some((model, 0));
                    }
                },
                ".ends" => {
                    if let Some((mut model, depth)) = circuit.take() {
                        // The name after it may be missing or another.
                        model.add(".ends");
                        match depth {
                            0 => library.models.push(model),
                            _ => circuit = Some((model, depth - 1)),
                        }
                    }
                }
                ".include" | ".inc" => {
                    let file = joined.trim()[first.len()..].trim().trim_matches(['"', '\'']);
                    library.includes.push(file.to_string());
                }
                ".lib" | ".endl" | ".end" | ".probe" | ".print" | ".plot" | ".save"
                | ".backanno" => {}
                _ if circuit.is_some() => {
                    if let Some((model, _)) = &mut circuit {
                        model.add(&statement);
                    }
                }
                ".model" => {
                    let (Some(name), Some(device)) = (words.get(1), words.get(2)) else { continue };
                    let device: String =
                        device.chars().take_while(|c| c.is_alphanumeric()).collect();
                    let kind = Kind::Device(device.to_uppercase());
                    let mut model = Model { name: name.to_string(), kind, text: String::new() };
                    model.add(&statement);
                    library.models.push(model);
                }
                ".param" | ".params" | ".func" => {
                    library.settings.push_str(&statement);
                    library.settings.push('\n');
                }
                _ => {}
            }
        }
        library
    }

    pub fn find(&self, name: &str) -> Option<&Model> {
        self.models.iter().find(|model| model.name.eq_ignore_ascii_case(name))
    }
}

impl Model {
    fn add(&mut self, statement: &str) {
        self.text.push_str(statement);
        self.text.push('\n');
    }
}

/// Whether what follows comments and blank lines goes on with a statement.
fn continues<'a>(mut lines: impl Iterator<Item = &'a str>) -> bool {
    let next = lines.find(|line| !matches!(line.trim_start().chars().next(), Some('*') | None));
    next.is_some_and(|line| line.trim_start().starts_with('+'))
}

/// A line without its comment, in letters ngspice reads.
fn plain(line: &str) -> String {
    let line = line.split(';').next().unwrap_or_default();
    line.trim_end().replace(['µ', 'μ'], "u")
}

/// The connections of a `.subckt`: what comes before its parameters.
fn connections(words: &[&str]) -> Vec<String> {
    let mut connections = Vec::new();
    for (index, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        let parameter = word.contains('=')
            || words.get(index + 1).is_some_and(|next| next.starts_with('='))
            || ["params:", "optional:", "text:"].iter().any(|start| lower.starts_with(start));
        if parameter {
            break;
        }
        connections.push(word.to_string());
    }
    connections
}

/// The models a design uses, with all that these use in turn.
#[derive(Debug, Default)]
pub(crate) struct Used {
    models: BTreeMap<String, String>,
    settings: Vec<String>,
}

impl Used {
    /// Takes `name` from the library numbered `from`. Returns the names of
    /// models there already are others of.
    pub fn take(&mut self, name: &str, from: usize, libraries: &[Library]) -> Vec<String> {
        let mut clashes = Vec::new();
        let mut left = vec![(name.to_lowercase(), from)];
        let mut seen = Vec::new();
        while let Some((name, from)) = left.pop() {
            if seen.contains(&name) {
                continue;
            }
            // Its own file first, then any other.
            let others = (0..libraries.len()).filter(|other| *other != from);
            let found = std::iter::once(from)
                .chain(others)
                .find_map(|index| Some((index, libraries[index].find(&name)?)));
            let Some((index, model)) = found else { continue };
            seen.push(name.clone());
            let settings = &libraries[index].settings;
            if !settings.is_empty() && !self.settings.contains(settings) {
                self.settings.push(settings.clone());
            }
            match self.models.get(&name) {
                Some(there) if *there != model.text => clashes.push(model.name.clone()),
                Some(_) => {}
                None => {
                    self.models.insert(name, model.text.clone());
                }
            }
            let words = model.text.split(|c: char| c.is_whitespace() || "(){},=".contains(c));
            left.extend(words.filter(|word| !word.is_empty()).map(|w| (w.to_lowercase(), index)));
        }
        clashes
    }

    /// The text for ngspice.
    pub fn text(&self) -> String {
        self.settings.iter().chain(self.models.values()).map(String::as_str).collect()
    }
}

/// The names a device's connections go by, in the order SPICE wants them.
pub(crate) fn device_connections(device: &str) -> Option<&'static [&'static str]> {
    Some(match device {
        "D" => &["A", "K"],
        "NPN" | "PNP" => &["C", "B", "E"],
        "NMOS" | "PMOS" | "VDMOS" | "NJF" | "PJF" => &["D", "G", "S"],
        _ => return None,
    })
}

/// The pins that a model's connections are, by their names or else their
/// numbers; `None` when that does not tell. `pins` are numbers and names.
pub(crate) fn matched(connections: &[String], pins: &[(String, String)]) -> Option<Vec<String>> {
    let all = |same: &dyn Fn(&str, &(String, String)) -> bool| {
        let mut found: Vec<String> = Vec::new();
        for connection in connections {
            let pin = pins.iter().find(|pin| same(connection, pin))?;
            if found.contains(&pin.0) {
                return None;
            }
            found.push(pin.0.clone());
        }
        Some(found)
    };
    all(&|name, pin| key(name) == key(&pin.1))
        .or_else(|| all(&|name, pin| name.eq_ignore_ascii_case(&pin.0)))
}

/// A name without what people write differently: `IN+`, `inp` and `IN_P`.
fn key(name: &str) -> String {
    let name: String = name
        .to_uppercase()
        .chars()
        .filter(|c| *c != '_')
        .map(|c| match c {
            '+' => 'P',
            '-' => 'N',
            other => other,
        })
        .collect();
    match name.as_str() {
        "ANODE" => "A",
        "CATHODE" => "K",
        "COLLECTOR" => "C",
        "BASE" => "B",
        "EMITTER" => "E",
        "DRAIN" => "D",
        "GATE" => "G",
        "SOURCE" => "S",
        _ => return name,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_as_vendors_write_it() {
        let library = Library::parse(
            "* head\n.subckt outer a b\n+ c PARAMS: x=1\n.subckt inner p q\nR1 p q 1\n.ends inner\n\
             X1 a b inner\n.model own D(IS=1p)\n.ends\n.model M1 VDMOS(Rg=3\n* between\n\n+ Vto=2)\n\
             .MODEL N NPN (BF=100)\n",
        );
        let names: Vec<&str> = library.models.iter().map(|model| model.name.as_str()).collect();
        assert_eq!(names, ["outer", "M1", "N"], "not what is inside another");
        let of = |names: [&str; 3]| Kind::Circuit(names.map(String::from).to_vec());
        assert_eq!(library.models[0].kind, of(["a", "b", "c"]));
        assert_eq!(library.models[1].kind, Kind::Device("VDMOS".into()));
        assert!(library.models[1].text.contains("Vto=2"), "{}", library.models[1].text);
        assert_eq!(library.models[0].text.matches(".ends").count(), 2);
    }

    #[test]
    fn two_models_of_one_name_are_told() {
        let libraries = [".model D1 D(IS=1p)\n", ".model D1 D(IS=2p)\n"].map(Library::parse);
        let mut used = Used::default();
        assert!(used.take("D1", 0, &libraries).is_empty());
        assert!(used.take("d1", 0, &libraries).is_empty());
        assert_eq!(used.take("D1", 1, &libraries), ["D1"]);
        assert_eq!(used.text(), ".model D1 D(IS=1p)\n");
    }
}
