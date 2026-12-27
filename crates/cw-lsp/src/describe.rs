//! What to tell about a name, and the outline of a file.

use cw_lang::Span;
use cw_lang::ast::PinDirection;

use crate::complete::word;
use crate::index::{Kind, Made, SHEET, Target};
use crate::library;
use crate::project::Project;

/// What to show for the name in `span`, as Markdown.
#[derive(Debug, Clone, PartialEq)]
pub struct Hover {
    pub span: Span,
    pub text: String,
    /// The part or net of the sheet it is about, for what a simulation says.
    pub about: Option<String>,
}

/// Something a file defines, for its outline.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub detail: String,
    /// `None` for a block, such as a test.
    pub kind: Option<Kind>,
    pub name_span: Span,
    pub span: Span,
    pub children: Vec<Entry>,
}

/// The most pins of a net to list.
const PINS: usize = 12;

fn code(text: &str) -> String {
    format!("```ecl\n{}\n```", text.trim_end())
}

impl Kind {
    /// What it is called.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Part => "part",
            Kind::Supply => "supply",
            Kind::Ground => "ground",
            Kind::Net => "net",
            Kind::Port(PinDirection::Input) => "input",
            Kind::Port(PinDirection::Output) => "output",
            Kind::Port(PinDirection::Bidir) => "port",
            Kind::Instance => "circuit in use",
            Kind::Alias => "another name",
            Kind::Circuit => "circuit",
            Kind::PartKind => "kind of part",
            Kind::Pin => "pin",
            Kind::Param => "param",
            Kind::Module => "module",
        }
    }
}

impl Project {
    pub fn hover(&self, file: u32, offset: usize) -> Option<Hover> {
        if let Some(used) = self.index.at(file, offset) {
            let (text, about) = self.describe(&used.target)?;
            return Some(Hover { span: used.span, text, about });
        }
        // A word of the language.
        let text = self.text(file);
        let letter = |c: char| c.is_alphanumeric() || c == '_';
        let before = text.get(..offset)?;
        let line = &before[before.rfind('\n').map_or(0, |end| end + 1)..];
        if let Some(open) = line.rfind('"').filter(|_| line.matches('"').count() % 2 == 1) {
            // In quotes: the name of something in a library.
            let kind = library::quoted(&line[..open])?;
            let start = offset - (line.len() - open) + 1;
            let end = offset + text[offset..].find(['"', '\n'])?;
            let about = library::describe(kind, &text[start..end])?;
            let span = Span::new(start, end).in_file(file);
            return Some(Hover { span, text: about, about: None });
        }
        if line.contains(['#', '"']) {
            return None;
        }
        let start = before.rfind(|c| !letter(c)).map_or(0, |at| {
            at + before[at..].chars().next().map_or(1, char::len_utf8)
        });
        let end = offset + text[offset..].find(|c| !letter(c)).unwrap_or(text.len() - offset);
        let meaning = word(&text[start..end])?;
        let span = Span::new(start, end).in_file(file);
        Some(Hover { span, text: format!("**{}** — {meaning}", &text[start..end]), about: None })
    }

    fn describe(&self, target: &Target) -> Option<(String, Option<String>)> {
        let symbol = match target {
            Target::Symbol(symbol) => *symbol,
            Target::Kind(kind) => {
                let pins = cw_doc::kind_pins(kind, None)?;
                return Some((format!("**{kind}** — a kind of part\n\nPins: {}", list(&pins)), None));
            }
            Target::Pin(part, number) => {
                let owner = &self.index.symbols[*part];
                let pins = self.index.pins(*part)?;
                let name = pins.iter().find(|pin| pin.0 == *number).map(|pin| pin.1.as_str());
                let name = name.filter(|name| !name.is_empty() && name != number && *name != "~");
                let name = name.map(|name| format!(" `{name}`")).unwrap_or_default();
                let on = self.net_of(*part, number);
                let on = on.map(|net| format!(", on the net `{net}`")).unwrap_or_default();
                let text = format!("Pin {number}{name} of `{}`{on}", owner.name);
                return Some((text, None));
            }
        };
        let known = &self.index.symbols[symbol];
        let statement = known.code.map(|span| self.slice(span)).unwrap_or_default();
        let own = self.index.scopes[SHEET].things.get(&known.name) == Some(&symbol);
        let mut about = own.then(|| known.name.clone());
        let mut text = match known.kind {
            Kind::Part => {
                let mut text = code(statement);
                if let Made::Builtin(kind, _) = &known.made {
                    text += &format!("\n\n{}", capital(kind));
                }
                let pins = self.index.pins(symbol).unwrap_or_default();
                let nets: Vec<String> = pins
                    .iter()
                    .filter_map(|(number, name)| {
                        let net = self.net_of(symbol, number)?;
                        let name = Some(name).filter(|name| !name.is_empty() && *name != "~");
                        Some(format!("{} → `{net}`", name.unwrap_or(number)))
                    })
                    .collect();
                if !nets.is_empty() {
                    text += &format!("\n\n{}", nets.join(", "));
                }
                text
            }
            Kind::Net | Kind::Supply | Kind::Ground | Kind::Port(_) => {
                let supply = matches!(known.kind, Kind::Supply | Kind::Ground);
                let mut text = match known.code.filter(|_| supply) {
                    Some(_) => code(statement),
                    None => format!("**{}** — {}", known.name, known.kind.name()),
                };
                if let Some(circuit) = known.within.filter(|_| !supply) {
                    text += &format!(" of the circuit `{}`", self.index.symbols[circuit].name);
                }
                let pins = self.nets().pins.get(&known.name).filter(|_| own || supply);
                if let Some(pins) = pins {
                    about = Some(known.name.clone());
                    let shown = pins.iter().take(PINS).cloned().collect::<Vec<_>>().join(", ");
                    let more = pins.len().saturating_sub(PINS);
                    let more = if more > 0 { format!(" and {more} more") } else { String::new() };
                    text += &format!("\n\nConnects {shown}{more}");
                }
                text
            }
            Kind::Circuit => self.circuit(symbol),
            Kind::Instance => {
                let mut text = code(statement);
                if let Made::Of(circuit) = known.made {
                    text += &format!("\n\n{}", self.circuit(circuit));
                }
                text
            }
            Kind::PartKind => {
                let pins = match &known.made {
                    Made::Pins(pins) => pins.iter().map(|p| (p.0.clone(), p.1.clone())).collect(),
                    Made::Library(id) => cw_doc::kind_pins(id, None).unwrap_or_default(),
                    _ => Vec::new(),
                };
                format!("**{}** — a kind of part\n\nPins: {}", known.name, list(&pins))
            }
            Kind::Pin => {
                let kind = known.within.map(|kind| self.index.symbols[kind].name.as_str());
                format!("Pin `{statement}` of `{}`", kind.unwrap_or_default())
            }
            Kind::Alias | Kind::Param | Kind::Module => code(statement),
        };
        if let Some(remark) = known.code.filter(|_| known.kind != Kind::Net).and_then(|c| self.remark(c)) {
            text += &format!("\n\n{remark}");
        }
        Some((text, about))
    }

    /// The net a pin of a part of the sheet is on, if it has a name.
    fn net_of(&self, part: usize, number: &str) -> Option<&str> {
        let name = &self.index.symbols[part].name;
        if self.index.scopes[SHEET].things.get(name) != Some(&part) {
            return None;
        }
        let key = (name.clone(), number.to_string());
        self.nets().by_pin.get(&key).map(String::as_str)
    }

    /// The names a circuit takes from outside.
    pub(crate) fn circuit(&self, circuit: usize) -> String {
        let known = &self.index.symbols[circuit];
        let mut text = format!("circuit {}", known.name);
        for entry in self.ports(circuit) {
            text += &format!("\n    {}", entry.1);
        }
        code(&text)
    }

    /// The ports and then the params of a circuit, each with its line.
    pub(crate) fn ports(&self, circuit: usize) -> Vec<(usize, String)> {
        let Some(scope) = self.index.scope_of(circuit) else { return Vec::new() };
        let scope = &self.index.scopes[scope];
        let mut ports: Vec<usize> = scope.things.values().chain(scope.defs.values()).copied().collect();
        ports.retain(|port| matches!(self.index.symbols[*port].kind, Kind::Port(_) | Kind::Param));
        ports.sort_by_key(|port| {
            let port = &self.index.symbols[*port];
            (port.kind == Kind::Param, port.def.map_or(0, |def| def.start))
        });
        let line = |port: usize| {
            let known = &self.index.symbols[port];
            match known.kind {
                Kind::Param => known.code.map(|code| self.slice(code).to_string()).unwrap_or_default(),
                kind => format!("{} {}", if kind.name() == "port" { "bidir" } else { kind.name() }, known.name),
            }
        };
        ports.into_iter().map(|port| (port, line(port))).collect()
    }

    /// The comment right above a statement.
    fn remark(&self, code: Span) -> Option<String> {
        let before = &self.text(code.file)[..code.start];
        // Something before it in its line, as in `R1, R2 = …`, is no matter.
        let before = &before[..before.rfind('\n')?];
        let mut lines: Vec<&str> = before
            .lines()
            .rev()
            .map_while(|line| line.trim().strip_prefix('#'))
            .map(str::trim)
            .collect();
        lines.reverse();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }

    /// What a file defines, in its order.
    pub fn outline(&self, file: u32) -> Vec<Entry> {
        let mut entries = Vec::new();
        for symbol in &self.index.symbols {
            let (Some(def), Some(code)) = (symbol.def, symbol.code) else { continue };
            // A net that is only used is no definition.
            if def.file != file || symbol.kind == Kind::Net && code == def {
                continue;
            }
            let text = self.slice(code);
            let detail = match symbol.kind {
                Kind::Circuit | Kind::PartKind | Kind::Net => symbol.kind.name().to_string(),
                Kind::Port(_) | Kind::Module | Kind::Pin => symbol.kind.name().to_string(),
                _ => text.split_once('=').map_or("", |parts| parts.1.trim()).replace('\n', " "),
            };
            // A statement may begin with another name, `R1, R2 = 1k`.
            let span = Span { start: code.start.min(def.start), ..code };
            let span = span.to(def.end);
            entries.push(Entry {
                name: symbol.name.clone(),
                detail,
                kind: Some(symbol.kind),
                name_span: def,
                span,
                children: Vec::new(),
            });
        }
        for block in self.index.blocks.iter().filter(|block| block.span.file == file) {
            let name = match block.name.is_empty() {
                true => block.word.to_string(),
                false => format!("{} \"{}\"", block.word, block.name),
            };
            let name_span = block.span;
            let end = block.span.start + block.word.len();
            entries.push(Entry {
                name,
                detail: String::new(),
                kind: None,
                name_span: Span { end, ..name_span },
                span: block.span,
                children: Vec::new(),
            });
        }
        nest(entries)
    }
}

/// Puts what is inside something under it.
fn nest(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_by_key(|entry| (entry.span.start, std::cmp::Reverse(entry.span.end)));
    let mut roots: Vec<Entry> = Vec::new();
    for entry in entries {
        let holds = |other: &Entry| {
            other.span.end >= entry.span.end
                && matches!(other.kind, Some(Kind::Circuit | Kind::PartKind))
        };
        let mut level = &mut roots;
        while level.last().is_some_and(holds) {
            level = &mut level.last_mut().expect("just seen").children;
        }
        level.push(entry);
    }
    roots
}

pub(crate) fn list(pins: &[(String, String)]) -> String {
    let shown = |(number, name): &(String, String)| match name.as_str() {
        "" | "~" => format!("`{number}`"),
        name if name == number => format!("`{number}`"),
        name => format!("{number} `{name}`"),
    };
    pins.iter().map(shown).collect::<Vec<_>>().join(", ")
}

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}
