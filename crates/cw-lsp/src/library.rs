//! What the libraries on this computer have for the code: the parts and
//! footprints to write in quotes, and what one of them is.

use cw_parts::{Catalogue, Entry, Filter, Sort as Shelf};

use crate::complete::{Completion, Sort};
use crate::index::{Kind, SHEET};
use crate::project::Project;

/// The most that are offered at once; what is typed narrows it down.
const MOST: usize = 100;

/// The library symbols of the language's own kinds, for what fits them.
const KINDS: [(&str, &str); 8] = [
    ("resistor", "Device:R"),
    ("res", "Device:R"),
    ("capacitor", "Device:C"),
    ("cap", "Device:C"),
    ("inductor", "Device:L"),
    ("ind", "Device:L"),
    ("led", "Device:LED"),
    ("diode", "Device:D"),
];

/// What a string in the code names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Quoted {
    Symbol,
    Footprint,
}

/// What a string is, by what is before its quote in the line.
pub(crate) fn quoted(before: &str) -> Option<Quoted> {
    let before = before.trim_end();
    let word = |text: &str| {
        text.rsplit(|c: char| !(c.is_alphanumeric() || c == '_')).next().unwrap_or("").to_string()
    };
    if let Some(name) = before.strip_suffix('=') {
        let name = name.trim_end();
        if word(name) == "pkg" {
            return Some(Quoted::Footprint);
        }
        // Not a property, `U1 = chip mpn="…"`, nor a param.
        let first = name.split_whitespace().next().unwrap_or_default();
        return (!name.contains('=') && first != "param").then_some(Quoted::Symbol);
    }
    // The braces may be in the same line.
    match word(before).as_str() {
        "symbol" => Some(Quoted::Symbol),
        "footprint" => Some(Quoted::Footprint),
        _ => None,
    }
}

fn detail(entry: &Entry) -> String {
    let what = if entry.sort == Shelf::Part { "pins" } else { "pads" };
    match entry.description.is_empty() {
        true => format!("{} {what}", entry.pins),
        false => format!("{}, {} {what}", entry.description, entry.pins),
    }
}

fn offered(entry: &Entry) -> Completion {
    Completion { label: entry.id.clone(), sort: Sort::Library, detail: detail(entry) }
}

/// What a string can be that has `typed` in it so far.
pub(crate) fn completions(kind: Quoted, typed: &str, line: &str) -> Vec<Completion> {
    let catalogue = Catalogue::current();
    let sort = if kind == Quoted::Symbol { Shelf::Part } else { Shelf::Footprint };
    // `Timer:NE5`: within that library, whose name is typed already.
    let (library, text) = match typed.split_once(':') {
        Some((library, name)) => (Some(library.to_string()), name.to_string()),
        None => (None, typed.to_string()),
    };
    let filter = Filter { sort, text, library, ..Filter::default() };
    let mut found: Vec<&Entry> = Vec::new();
    if kind == Quoted::Footprint
        && let Some(part) = part_of(&catalogue, line)
    {
        let fitting = catalogue.footprints_for(part);
        if typed.is_empty() && !fitting.is_empty() {
            return fitting.into_iter().take(MOST).map(offered).collect();
        }
        let all = catalogue.search(&filter);
        found.extend(all.iter().filter(|entry| fitting.contains(entry)));
        found.extend(all.iter().filter(|entry| !fitting.contains(entry)).take(MOST));
    } else {
        found.extend(catalogue.search(&filter));
    }
    found.into_iter().take(MOST).map(offered).collect()
}

/// The library part a line makes: `U1 = "Timer:NE555P" …`.
fn part_of<'a>(catalogue: &'a Catalogue, line: &str) -> Option<&'a Entry> {
    let value = line.split_once('=')?.1.trim_start();
    let id = match value.strip_prefix('"') {
        Some(rest) => rest.split('"').next()?,
        None => {
            let word = value.split_whitespace().next()?.to_lowercase();
            KINDS.iter().find(|kind| kind.0 == word)?.1
        }
    };
    catalogue.get(Shelf::Part, id)
}

/// The parts for a word that is not in quotes, with them.
pub(crate) fn named(word: &str) -> Vec<Completion> {
    if word.chars().count() < 3 {
        return Vec::new();
    }
    let filter = Filter { text: word.to_string(), ..Filter::default() };
    let catalogue = Catalogue::current();
    let found = catalogue.search(&filter).into_iter().take(30);
    found.map(|entry| Completion { label: format!("\"{}\"", entry.id), ..offered(entry) }).collect()
}

/// What a symbol or a footprint is, as Markdown.
pub(crate) fn describe(kind: Quoted, id: &str) -> Option<String> {
    let catalogue = Catalogue::current();
    let sort = if kind == Quoted::Symbol { Shelf::Part } else { Shelf::Footprint };
    let entry = catalogue.get(sort, id)?;
    let mut text = format!("**{id}**");
    if !entry.description.is_empty() {
        text += &format!("\n\n{}", entry.description);
    }
    if sort == Shelf::Footprint {
        let model = if entry.model { ", with a 3D model" } else { "" };
        return Some(format!("{text}\n\n{} pads{model}", entry.pins));
    }
    let pins = cw_doc::kind_pins(id, None).unwrap_or_default();
    let shown = &pins[..pins.len().min(40)];
    let more = if pins.len() > shown.len() { format!(" and {} more", pins.len() - 40) } else { String::new() };
    text += &format!("\n\nPins: {}{more}", crate::describe::list(shown));
    if !entry.footprint.is_empty() {
        text += &format!("\n\nFootprint: `{}`", entry.footprint);
    }
    if entry.datasheet.starts_with("http") {
        text += &format!("\n\n[Data sheet]({})", entry.datasheet);
    }
    Some(text)
}

impl Project {
    /// The first name with these letters that nothing has: `U3`.
    pub fn free_name(&self, letters: &str) -> String {
        let letters = if letters.is_empty() { "U" } else { letters };
        let taken = |name: &String| self.index.symbols.iter().any(|symbol| symbol.name == *name);
        let mut names = (1..).map(|number| format!("{letters}{number}"));
        names.find(|name| !taken(name)).expect("numbers do not end")
    }

    /// Where in a file the line of a new part goes: after those of the
    /// others, or else at its end.
    pub fn room_for_part(&self, file: u32) -> usize {
        let text = self.text(file);
        let things = self.index.scopes[SHEET].things.values();
        let parts = things.map(|thing| &self.index.symbols[*thing]).filter(|symbol| {
            matches!(symbol.kind, Kind::Part | Kind::Instance | Kind::Supply | Kind::Ground)
        });
        let ends = parts.filter_map(|part| part.code).filter(|code| code.file == file);
        let Some(end) = ends.map(|code| code.end).max() else { return text.len() };
        // A statement may have taken the end of its line with it.
        let end = text[..end].trim_end().len();
        text[end..].find('\n').map_or(text.len(), |line| end + line + 1)
    }
}
