//! The symbol and footprint libraries there are on this computer: KiCad's,
//! the user's own and the open project's.
//!
//! A library folder has `symbols/*.kicad_sym` and `footprints/*.pretty`.
//! KiCad's hold more than 200 MB of text, so nothing here parses a whole
//! file: [`index_symbols`] and [`index_footprint`] look only at what a list
//! shows, and [`symbol`] reads one entry.

use crate::sexpr::Sexp;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use cw_core::geometry::Millimetres;

use crate::library_symbol;
use crate::sch::{LibPin, LibSymbol, Shape, items};

/// The grid of the sheet, on which every pin is.
const GRID: f64 = 1.27;

/// Whose a library is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    Project,
    User,
    KiCad,
}

// ------------------------------------------------------------- folders

/// The `library` folders of the projects opened.
static PROJECTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The folder of a project that holds its own libraries.
pub const PROJECT_FOLDER: &str = "library";

/// Makes the libraries of the project in `root` known, there or not yet.
pub fn use_project(root: &Path) {
    let folder = root.join(PROJECT_FOLDER);
    let mut projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if projects.first() != Some(&folder) {
        // The latest is looked at first.
        projects.retain(|known| *known != folder);
        let there = folder.is_dir();
        projects.insert(0, folder);
        drop(projects);
        if there {
            changed();
        }
    }
}

/// Forgets the libraries of a project that is left.
pub fn leave_project(root: &Path) {
    let folder = root.join(PROJECT_FOLDER);
    let mut projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if projects.contains(&folder) {
        projects.retain(|known| *known != folder);
        drop(projects);
        changed();
    }
}

/// Tells that files of a library have changed.
pub fn changed() {
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

/// A number that grows whenever the libraries change.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// The user's own library: `$CIRCUITWRIGHT_LIBRARY`, or in the usual place
/// for data.
pub fn user_folder() -> PathBuf {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    set("CIRCUITWRIGHT_LIBRARY").unwrap_or_else(|| {
        let data = set("XDG_DATA_HOME")
            .or_else(|| set("HOME").map(|home| home.join(".local/share")))
            .unwrap_or_else(|| PathBuf::from("."));
        data.join("circuitwright/library")
    })
}

/// The folders with `inner`, `symbols` or `footprints`, the nearest first.
fn folders(inner: &str, set: [&str; 2]) -> Vec<(Origin, PathBuf)> {
    let projects = PROJECTS.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone();
    let kicad = [
        "/usr/share/kicad",
        "/usr/local/share/kicad",
        "/Applications/KiCad/KiCad.app/Contents/SharedSupport",
        "C:\\Program Files\\KiCad\\10.0\\share\\kicad",
    ];
    let mut found: Vec<(Origin, PathBuf)> =
        projects.into_iter().map(|folder| (Origin::Project, folder.join(inner))).collect();
    found.push((Origin::User, user_folder().join(inner)));
    let set = set.into_iter().filter_map(std::env::var_os).map(PathBuf::from);
    found.extend(set.map(|folder| (Origin::KiCad, folder)));
    found.extend(kicad.map(|folder| (Origin::KiCad, Path::new(folder).join(inner))));
    found.retain(|(_, folder)| folder.is_dir());
    let mut seen = Vec::new();
    found.retain(|(_, folder)| {
        let new = !seen.contains(folder);
        seen.push(folder.clone());
        new
    });
    found
}

/// The folders with `.kicad_sym` files.
pub fn symbol_folders() -> Vec<(Origin, PathBuf)> {
    folders("symbols", ["KICAD10_SYMBOL_DIR", "KICAD_SYMBOL_DIR"])
}

/// The folders with `.pretty` libraries.
pub fn footprint_folders() -> Vec<(Origin, PathBuf)> {
    folders("footprints", ["KICAD10_FOOTPRINT_DIR", "KICAD_FOOTPRINT_DIR"])
}

/// `library:name` in its two halves, when both can be names of files.
pub fn split_id(id: &str) -> Option<(&str, &str)> {
    let plain =
        |name: &str| !name.is_empty() && !name.contains(['/', '\\']) && name != "..";
    id.split_once(':').filter(|(library, _)| plain(library)).filter(|(_, name)| !name.is_empty())
}

/// An id without the `PCM_` that KiCad's package manager puts before the
/// libraries it installs, for those that came some other way.
pub fn plain_library(id: &str) -> &str {
    id.strip_prefix("PCM_").unwrap_or(id)
}

// ---------------------------------------------------------- a quick look

/// The expressions right inside of `text`, which is one itself or a file of
/// them, without looking into them.
fn inside(text: &str) -> impl Iterator<Item = &str> {
    let bytes = text.as_bytes();
    let mut at = text.find('(').map_or(bytes.len(), |open| open + 1);
    std::iter::from_fn(move || {
        let (mut depth, mut start) = (0usize, 0);
        while at < bytes.len() {
            match bytes[at] {
                b'"' => {
                    at += 1;
                    while at < bytes.len() && bytes[at] != b'"' {
                        at += if bytes[at] == b'\\' { 2 } else { 1 };
                    }
                }
                b'(' => {
                    if depth == 0 {
                        start = at;
                    }
                    depth += 1;
                }
                b')' if depth == 0 => {
                    at = bytes.len();
                    return None;
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        at += 1;
                        return text.get(start..at);
                    }
                }
                _ => {}
            }
            at += 1;
        }
        None
    })
}

/// The first word of an expression.
fn word(text: &str) -> &str {
    let text = text.trim_start_matches('(');
    &text[..text.find(|c: char| c.is_whitespace() || "()\"".contains(c)).unwrap_or(text.len())]
}

/// The strings at the beginning of an expression, before others in it.
fn strings(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text[1..].split_at(word(text).len()).1.trim_start();
    while let Some(quoted) = rest.strip_prefix('"') {
        let mut value = String::new();
        let mut letters = quoted.char_indices();
        let end = loop {
            match letters.next() {
                Some((_, '\\')) => value.extend(letters.next().map(|(_, c)| if c == 'n' { '\n' } else { c })),
                Some((at, '"')) => break at + 1,
                Some((_, c)) => value.push(c),
                None => break quoted.len(),
            }
        };
        found.push(value);
        rest = quoted[end..].trim_start();
    }
    found
}

/// The first string of an expression, or the word in its place: older files
/// have no quotes where they can do without.
fn first(text: &str) -> Option<String> {
    strings(text).into_iter().next().or_else(|| {
        let rest = text[1..].split_at(word(text).len()).1.trim_start();
        let end = rest.find(|c: char| c.is_whitespace() || "()\"".contains(c))?;
        (end > 0).then(|| rest[..end].to_owned())
    })
}

/// A text without the line breaks and indents that some sites leave in it.
fn on_one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a list shows of a symbol.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SymbolInfo {
    /// `Timer:NE555P`.
    pub id: String,
    pub reference: String,
    pub description: String,
    pub keywords: String,
    pub datasheet: String,
    /// Its usual footprint, in full; empty when it leaves that open.
    pub footprint: String,
    /// The footprints that fit, with `*` and `?`.
    pub filters: Vec<String>,
    /// How many pins it has, all units together.
    pub pins: usize,
    /// Whether it is a supply's mark, no part.
    pub power: bool,
}

/// All symbols of a library file, by a quick look at its text.
pub fn index_symbols(library: &str, text: &str) -> Vec<SymbolInfo> {
    let mut found: Vec<SymbolInfo> = Vec::new();
    let mut extends: Vec<Option<String>> = Vec::new();
    for entry in inside(text).filter(|entry| word(entry) == "symbol") {
        let Some(name) = strings(entry).into_iter().next() else { continue };
        let mut info = SymbolInfo { id: format!("{library}:{name}"), ..Default::default() };
        let mut parent = None;
        for part in inside(entry) {
            match word(part) {
                "extends" => parent = strings(part).into_iter().next(),
                "power" => info.power = true,
                "pin" => info.pins += 1,
                "property" => {
                    let mut told = strings(part).into_iter();
                    let (Some(key), Some(value)) = (told.next(), told.next()) else { continue };
                    let value = if value == "~" { String::new() } else { value };
                    match key.as_str() {
                        "Reference" => info.reference = value,
                        "Footprint" => info.footprint = value,
                        "Datasheet" => info.datasheet = value,
                        "Description" | "ki_description" => info.description = on_one_line(&value),
                        "ki_keywords" => info.keywords = value,
                        "ki_fp_filters" => {
                            info.filters = value.split_whitespace().map(str::to_owned).collect();
                        }
                        _ => {}
                    }
                }
                // Another body style has the same pins again.
                "symbol" if !strings(part).first().is_some_and(|name| name.ends_with("_2")) => {
                    info.pins += inside(part).filter(|pin| word(pin) == "pin").count();
                }
                _ => {}
            }
        }
        found.push(info);
        extends.push(parent);
    }
    let known: HashMap<String, (usize, bool)> =
        found.iter().map(|info| (info.id.clone(), (info.pins, info.power))).collect();
    for (info, parent) in found.iter_mut().zip(extends) {
        let parent = parent.and_then(|name| known.get(&format!("{library}:{name}")));
        if let Some((pins, power)) = parent {
            (info.pins, info.power) = (*pins, *power);
        }
    }
    found
}

/// What a list shows of a footprint.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FootprintInfo {
    /// `Package_DIP:DIP-8_W7.62mm`.
    pub id: String,
    pub description: String,
    pub tags: String,
    /// The different numbers of its pads.
    pub pads: usize,
    pub model: bool,
}

/// A footprint file, by a quick look at its text.
pub fn index_footprint(id: &str, text: &str) -> FootprintInfo {
    let mut info = FootprintInfo { id: id.into(), ..Default::default() };
    let mut pads: Vec<String> = Vec::new();
    for part in inside(text) {
        match word(part) {
            "descr" => info.description = on_one_line(&first(part).unwrap_or_default()),
            "tags" => info.tags = on_one_line(&first(part).unwrap_or_default()),
            // A hole without copper is no pad, whatever it is called.
            "pad" if part.contains(" np_thru_hole ") => {}
            "pad" => pads.extend(first(part).filter(|n| !n.is_empty())),
            "model" => info.model = true,
            _ => {}
        }
    }
    pads.sort_unstable();
    pads.dedup();
    info.pads = pads.len();
    info
}

/// Whether a footprint's `name` is one that `filter`, such as
/// `DIP*W7.62mm*`, lets through.
pub fn passes(filter: &str, name: &str) -> bool {
    let (filter, name) = (filter.as_bytes(), name.as_bytes());
    let (mut f, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        match filter.get(f) {
            Some(b'*') => {
                star = Some((f, n));
                f += 1;
            }
            Some(c) if *c == b'?' || c.eq_ignore_ascii_case(&name[n]) => (f, n) = (f + 1, n + 1),
            _ => match star {
                Some((at, from)) => {
                    (f, n) = (at + 1, from + 1);
                    star = Some((at, from + 1));
                }
                None => return false,
            },
        }
    }
    filter[f..].iter().all(|c| *c == b'*')
}

// ------------------------------------------------------------ one symbol

/// A symbol read in full.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// As it is drawn, all units in one: see [`whole`].
    pub symbol: LibSymbol,
    pub info: SymbolInfo,
    /// Whether KiCad draws it the same: of one unit, and no pin for several.
    pub plain: bool,
    /// The pins of an FPGA that share a bank, each with the name of the pin
    /// that feeds it: what is drawn in one unit with only that.
    pub banks: HashMap<String, String>,
}

/// Whether a pin feeds a bank of an FPGA, by its name: `VCCIO_2`, `VCCO_14`.
pub fn feeds_bank(name: &str) -> bool {
    name.contains("VCCIO") || name.contains("VCCO_")
}

fn banks(symbol: &LibSymbol) -> HashMap<String, String> {
    let mut banks = HashMap::new();
    let units: std::collections::BTreeSet<u32> = symbol.pins.iter().map(|pin| pin.unit).collect();
    for unit in units {
        let pins = || symbol.pins.iter().filter(|pin| pin.unit == unit);
        let feeds: std::collections::BTreeSet<&str> = pins().map(|pin| pin.name.as_str()).filter(|name| feeds_bank(name)).collect();
        if let (1, Some(feed)) = (feeds.len(), feeds.first()) {
            banks.extend(pins().map(|pin| (pin.number.clone(), feed.to_string())));
        }
    }
    banks
}

/// The symbol `id`, `Timer:NE555P`, from the nearest library that has it; or
/// why there is none.
pub fn symbol(id: &str) -> Result<Found, String> {
    type Known = (u64, HashMap<String, Result<Found, String>>);
    static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
    let now = generation();
    {
        let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let known = known.get_or_insert_with(|| (now, HashMap::new()));
        if known.0 != now {
            *known = (now, HashMap::new());
        }
        if let Some(found) = known.1.get(id) {
            return found.clone();
        }
    }
    let found = find(id);
    let mut known = KNOWN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(known) = known.as_mut().filter(|known| known.0 == now) {
        known.1.insert(id.to_owned(), found.clone());
    }
    found
}

fn find(id: &str) -> Result<Found, String> {
    let Some((library, name)) = split_id(id) else {
        return Err(format!("`{id}` is not a symbol of the form `library:name`"));
    };
    let folders = symbol_folders();
    if folders.is_empty() {
        return Err(format!("`{id}` is a symbol of KiCad's libraries, which are not installed: install KiCad 10 first (https://www.kicad.org/download)"));
    }
    let mut there = false;
    for (_, folder) in &folders {
        let Ok(text) = std::fs::read_to_string(folder.join(format!("{library}.kicad_sym"))) else {
            continue;
        };
        there = true;
        if let Some(found) = symbol_in(library, name, &text) {
            return Ok(found);
        }
    }
    Err(match there {
        true => format!("there is no symbol `{name}` in the library `{library}`"),
        false => format!("there is no symbol library `{library}`"),
    })
}

/// The symbol `name` from the text of its library.
pub fn symbol_in(library: &str, name: &str, text: &str) -> Option<Found> {
    let entries: HashMap<String, &str> = inside(text)
        .filter(|entry| word(entry) == "symbol")
        .filter_map(|entry| Some((strings(entry).into_iter().next()?, entry)))
        .collect();
    let entry = *entries.get(name)?;
    let parent = inside(entry).find(|part| word(part) == "extends");
    let parent = parent.and_then(|part| strings(part).into_iter().next());
    // One that extends another is drawn like it, and has its own words.
    let drawn = parent.as_ref().and_then(|parent| entries.get(parent)).copied().unwrap_or(entry);
    let parsed = crate::sexpr::parse(drawn).ok()?;
    let theirs = library_symbol::parse(items(parsed.first()?))?;
    let pins = |symbol: &LibSymbol| {
        let pins = symbol.pins.iter().map(|pin| (pin.number.clone(), pin.at.position));
        pins.collect::<Vec<_>>()
    };
    let units = |symbol: &LibSymbol| symbol.pins.iter().map(|pin| pin.unit).max().unwrap_or(0);
    let (before, one, banks) = (pins(&theirs), units(&theirs) <= 1, banks(&theirs));
    let mut symbol = whole(theirs);
    let plain = one && before == pins(&symbol);
    symbol.lib_id = format!("{library}:{name}");
    let file = format!("(lib {drawn} {})", if parent.is_some() { entry } else { "" });
    let info = index_symbols(library, &file).pop()?;
    Some(Found { symbol, info, plain, banks })
}

/// The expression of the symbol `id` as a sheet of KiCad's has it, by its
/// whole id: one that extends another is that one with its own words.
pub fn embedded(id: &str) -> Option<Sexp> {
    let (library, name) = split_id(id)?;
    let file = format!("{library}.kicad_sym");
    let text = symbol_folders().into_iter().find_map(|(_, folder)| {
        let text = std::fs::read_to_string(folder.join(&file)).ok()?;
        symbol_in(library, name, &text).map(|_| text)
    })?;
    embedded_in(id, name, &text)
}

fn embedded_in(id: &str, name: &str, text: &str) -> Option<Sexp> {
    let entry = |name: &str| {
        let entry = inside(text).find(|entry| {
            word(entry) == "symbol" && strings(entry).first().is_some_and(|first| first == name)
        })?;
        Some(items(crate::sexpr::parse(entry).ok()?.first()?).to_vec())
    };
    let second = |list: &[Sexp]| match list.get(1) {
        Some(Sexp::String(text) | Sexp::Symbol(text)) => text.clone(),
        _ => String::new(),
    };
    let is = |part: &Sexp, head: &str| matches!(items(part).first(), Some(Sexp::Symbol(word)) if word == head);
    let own = entry(name)?;
    let parent = own.iter().find(|part| is(part, "extends")).map(|part| second(items(part)));
    let mut whole = match &parent {
        None => own,
        Some(parent) => {
            let mut whole = entry(parent)?;
            // Each property where the parent has it, and then the new ones.
            for part in own.iter().filter(|part| is(part, "property")) {
                let same = |other: &&mut Sexp| is(other, "property") && second(items(other)) == second(items(part));
                if let Some(there) = whole.iter_mut().find(same) {
                    *there = part.clone();
                } else {
                    let last = whole.iter().rposition(|part| is(part, "property")).map_or(2, |at| at + 1);
                    whole.insert(last, part.clone());
                }
            }
            for part in &mut whole {
                if let (true, Sexp::List(unit)) = (is(part, "symbol"), part)
                    && let Some(rest) = second(unit).strip_prefix(parent.as_str())
                {
                    unit[1] = Sexp::String(format!("{name}{rest}"));
                }
            }
            whole
        }
    };
    whole[1] = Sexp::String(id.into());
    Some(Sexp::List(whole))
}

/// A library with the symbols of another added, in place of its own of the
/// same names.
pub fn merged(library: &str, other: &str) -> String {
    let symbols = |text| inside(text).filter(|entry| word(entry) == "symbol");
    let name = |entry: &str| strings(entry).into_iter().next();
    let new: Vec<Option<String>> = symbols(other).map(name).collect();
    let mut text = String::from("(kicad_symbol_lib");
    for entry in inside(library).filter(|entry| word(entry) != "symbol") {
        text += &format!("\n\t{entry}");
    }
    let kept = symbols(library).filter(|entry| !new.contains(&name(entry)));
    for entry in kept.chain(symbols(other)) {
        text += &format!("\n\t{entry}");
    }
    text + "\n)\n"
}

/// Whether every pin is on the grid of the sheet, for wires to reach it.
pub fn on_grid(symbol: &LibSymbol) -> bool {
    symbol.pins.iter().all(|pin| {
        let at = pin.at.position;
        [at.x.0, at.y.0].iter().all(|v| (v / GRID - (v / GRID).round()).abs() < 1e-3)
    })
}

fn points(shape: &mut Shape) -> Vec<&mut cw_core::geometry::Point> {
    match shape {
        Shape::Rectangle { start, end } => vec![start, end],
        Shape::Polyline(points) => points.iter_mut().collect(),
        Shape::Circle { centre, .. } => vec![centre],
        Shape::Arc { start, mid, end } => vec![start, mid, end],
        Shape::Bezier { start, control_a, control_b, end } => vec![start, control_a, control_b, end],
    }
}

/// From where to where each shape and each pin of a symbol goes across.
pub fn spans(symbol: &LibSymbol) -> Vec<(f64, f64)> {
    let shapes = symbol.graphics.iter().filter_map(|graphic| {
        let one = LibSymbol { graphics: vec![graphic.clone()], pins: Vec::new(), ..symbol.clone() };
        extent(&one).map(|(min, max)| (min[0], max[0]))
    });
    let pins = symbol.pins.iter().map(|pin| {
        let tip = pin.at.position.x.0;
        let root = tip + pin.length.0 * pin.at.rotation.0.to_radians().cos();
        (tip.min(root), tip.max(root))
    });
    shapes.chain(pins).collect()
}

/// The corners of the box around a symbol's body and pins.
pub fn extent(symbol: &LibSymbol) -> Option<([f64; 2], [f64; 2])> {
    let (mut min, mut max) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut take = |x: f64, y: f64| {
        (min[0], min[1]) = (min[0].min(x), min[1].min(y));
        (max[0], max[1]) = (max[0].max(x), max[1].max(y));
    };
    for graphic in &symbol.graphics {
        let mut shape = graphic.shape.clone();
        let around = if let Shape::Circle { radius, .. } = &shape { radius.0 } else { 0.0 };
        for point in points(&mut shape) {
            take(point.x.0 - around, point.y.0 - around);
            take(point.x.0 + around, point.y.0 + around);
        }
    }
    for pin in &symbol.pins {
        take(pin.at.position.x.0, pin.at.position.y.0);
    }
    (min[0] <= max[0]).then_some((min, max))
}

/// A symbol as one part of the sheet: its units side by side, in the usual
/// one of its styles, around the middle.
pub fn whole(symbol: LibSymbol) -> LibSymbol {
    let mut symbol = symbol;
    symbol.graphics.retain(|graphic| graphic.body_style < 2);
    symbol.pins.retain(|pin| pin.body_style < 2);
    symbol.pins = symbol
        .pins
        .iter()
        .flat_map(|pin| {
            numbers(&pin.number).into_iter().map(|number| LibPin { number, ..pin.clone() })
        })
        .collect();
    let mut units: Vec<u32> = symbol.pins.iter().map(|pin| pin.unit).filter(|u| *u > 0).collect();
    units.extend(symbol.graphics.iter().map(|graphic| graphic.unit).filter(|u| *u > 0));
    units.sort_unstable();
    units.dedup();
    if units.len() > 1 {
        let mut all = LibSymbol { graphics: Vec::new(), pins: Vec::new(), ..symbol.clone() };
        let mut right = 0.0;
        for (index, unit) in units.iter().enumerate() {
            let mut one = LibSymbol {
                // What the units share is drawn with each, but is there once.
                graphics: symbol.graphics.iter().filter(|g| [0, *unit].contains(&g.unit)).cloned().collect(),
                pins: symbol
                    .pins
                    .iter()
                    .filter(|pin| pin.unit == *unit || (pin.unit == 0 && index == 0))
                    .cloned()
                    .collect(),
                ..symbol.clone()
            };
            let Some((min, max)) = extent(&one) else { continue };
            let by = ((right - min[0]) / (2.0 * GRID)).ceil() * 2.0 * GRID;
            shift(&mut one, by, 0.0);
            right = max[0] + by + 4.0 * GRID;
            all.graphics.append(&mut one.graphics);
            all.pins.append(&mut one.pins);
        }
        if let Some((min, max)) = extent(&all) {
            let middle = |axis: usize| -((min[axis] + max[axis]) / 2.0 / GRID).round() * GRID;
            shift(&mut all, middle(0), middle(1));
        }
        symbol = all;
    }
    for graphic in &mut symbol.graphics {
        (graphic.unit, graphic.body_style) = (0, 0);
    }
    for pin in &mut symbol.pins {
        (pin.unit, pin.body_style) = (0, 0);
    }
    symbol
}

/// The numbers of a pin that stands for several: `[1,3-5]`, `[A1-A3]`.
fn numbers(number: &str) -> Vec<String> {
    let Some(list) = number.strip_prefix('[').and_then(|list| list.strip_suffix(']')) else {
        return vec![number.to_owned()];
    };
    let halves = |text: &str| {
        let digits = text.trim_start_matches(|c: char| !c.is_ascii_digit());
        let letters = text[..text.len() - digits.len()].to_owned();
        Some((letters, digits.parse::<u32>().ok()?))
    };
    let mut all = Vec::new();
    for part in list.split(',').map(str::trim) {
        let range = part.split_once('-').and_then(|(a, b)| Some((halves(a)?, halves(b)?)));
        match range {
            Some(((letters, from), (same, to))) if letters == same && from <= to && to - from < 1000 => {
                all.extend((from..=to).map(|number| format!("{letters}{number}")));
            }
            _ => all.push(part.to_owned()),
        }
    }
    all
}

fn shift(symbol: &mut LibSymbol, x: f64, y: f64) {
    // To the micrometre, for sums to compare equal.
    let add = |v: &mut Millimetres, by: f64| v.0 = ((v.0 + by) * 1000.0).round() / 1000.0;
    for graphic in &mut symbol.graphics {
        for point in points(&mut graphic.shape) {
            add(&mut point.x, x);
            add(&mut point.y, y);
        }
    }
    for pin in &mut symbol.pins {
        add(&mut pin.at.position.x, x);
        add(&mut pin.at.position.y, y);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIB: &str = r#"(kicad_symbol_lib (version 20251024)
        (symbol "AMP" (pin_names (offset 1))
            (property "Reference" "U" (at 0 0 0)) (property "Footprint" "Package_DIP:DIP-8" (at 0 0 0))
            (property "Datasheet" "~") (property "Description" "An amplifier (\"dual\")")
            (property "ki_keywords" "opamp dual") (property "ki_fp_filters" "DIP*W7.62mm* SOIC*")
            (symbol "AMP_1_1" (rectangle (start -2.54 2.54) (end 2.54 -2.54) (fill (type background)))
                (pin input line (at -5.08 0 0) (length 2.54) (name "+") (number "3"))
                (pin output line (at 5.08 0 180) (length 2.54) (name "~") (number "1")))
            (symbol "AMP_2_1" (rectangle (start -2.54 2.54) (end 2.54 -2.54))
                (pin input line (at -5.08 0 0) (length 2.54) (name "+") (number "5"))
                (pin output line (at 5.08 0 180) (length 2.54) (name "~") (number "7")))
            (symbol "AMP_1_2" (pin output line (at 5.08 0 180) (length 2.54) (name "~") (number "1"))))
        (symbol "AMP2" (extends "AMP") (property "Reference" "U") (property "Description" "Another"))
        (symbol "VDD" (power) (symbol "VDD_1_1" (pin power_in line (at 0 0 90) (length 0) (name "") (number "1")))))"#;

    #[test]
    fn a_sheet_has_a_symbol_with_all_that_it_extends() {
        let text = crate::sexpr::write(&[embedded_in("My:AMP2", "AMP2", LIB).unwrap()]);
        for part in ["(symbol \"My:AMP2\"", "\"AMP2_1_1\"", "\"AMP2_2_1\"", "\"Another\"", "\"opamp dual\""] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert!(!text.contains("extends") && !text.contains("An amplifier"), "{text}");
    }

    #[test]
    fn the_files_of_part_sites_are_looked_at_too() {
        let text = "(footprint A (layer F.Cu) (descr \"\") (tags Integrated)
            (pad 1 smd rect (at 0 0)) (pad J_2 smd rect (at 1 0)) (pad J_2 smd rect (at 2 0))
            (pad None np_thru_hole circle (at 3 0)) (pad \"\" np_thru_hole circle (at 4 0)))";
        let found = index_footprint("X:A", text);
        assert_eq!((found.pads, found.tags.as_str(), found.model), (2, "Integrated", false));
        let text = "(kicad_symbol_lib (symbol \"A\" (property \"Description\" \"\\n    A   part\\n  \")))";
        assert_eq!(index_symbols("X", text)[0].description, "A part");
    }

    #[test]
    fn a_quick_look_tells_what_a_list_shows() {
        let found = index_symbols("My", LIB);
        assert_eq!(found.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["My:AMP", "My:AMP2", "My:VDD"]);
        let amp = &found[0];
        assert_eq!(amp.description, "An amplifier (\"dual\")");
        assert_eq!((amp.pins, amp.datasheet.as_str(), amp.power), (4, "", false));
        assert_eq!(amp.filters, ["DIP*W7.62mm*", "SOIC*"]);
        assert_eq!((found[1].pins, found[1].description.as_str()), (4, "Another"));
        assert!(found[2].power);
    }

    #[test]
    fn the_units_of_a_symbol_become_one_part_without_touching() {
        let Found { symbol, info, plain, .. } = symbol_in("My", "AMP2", LIB).unwrap();
        assert_eq!((symbol.lib_id.as_str(), info.description.as_str()), ("My:AMP2", "Another"));
        assert_eq!(symbol.pins.len(), 4, "the other style is left out");
        assert!(!plain && symbol_in("My", "VDD", LIB).unwrap().plain, "KiCad has two units");
        assert!(on_grid(&symbol));
        let mut places: Vec<_> = symbol.pins.iter().map(|pin| (pin.at.position.x.0 * 1000.0) as i64).collect();
        places.sort_unstable();
        places.dedup();
        assert_eq!(places.len(), 4, "{places:?}");
        let (min, max) = extent(&symbol).unwrap();
        assert!((min[0] + max[0]).abs() <= GRID, "around the middle: {min:?} {max:?}");
        assert!(symbol_in("My", "NONE", LIB).is_none());
    }

    #[test]
    fn a_pin_can_stand_for_several() {
        assert_eq!(numbers("[1,3-5]"), ["1", "3", "4", "5"]);
        assert_eq!(numbers("[A1-A3]"), ["A1", "A2", "A3"]);
        assert_eq!(numbers("12"), ["12"]);
        assert_eq!(numbers("[A1-B3]"), ["A1-B3"]);
    }

    #[test]
    fn filters_are_those_of_kicad() {
        assert!(passes("DIP*W7.62mm*", "DIP-8_W7.62mm"));
        assert!(passes("dip?8*", "DIP-8_W7.62mm"));
        assert!(!passes("SOIC*", "DIP-8_W7.62mm"));
        assert!(!passes("DIP*W10mm", "DIP-8_W7.62mm"));
        assert!(passes("*", "x") && passes("R_*", "R_0402") && !passes("R_?", "R_0402"));
    }

    #[test]
    fn a_footprint_is_told_by_its_pads_and_tags() {
        let text = r#"(footprint "X" (descr "Two pads") (tags "SMD chip")
            (pad "1" smd rect (at 0 0)) (pad "2" smd rect (at 1 0)) (pad "2" smd rect (at 2 0))
            (pad "" smd rect (at 2 0)) (model "x.step"))"#;
        let info = index_footprint("L:X", text);
        assert_eq!((info.pads, info.model, info.tags.as_str()), (2, true, "SMD chip"));
        assert_eq!(info.description, "Two pads");
    }

    #[test]
    fn a_name_is_no_way_out_of_the_libraries() {
        assert!(symbol("../../etc:passwd").is_err());
        assert!(symbol("NE555").is_err());
    }

    /// Every symbol KiCad brings can be read, and most can be drawn as they are.
    #[test]
    fn all_of_kicads_symbols_can_be_read() {
        let folders = symbol_folders();
        let Some((_, folder)) = folders.iter().find(|(origin, _)| *origin == Origin::KiCad) else { return };
        let files: Vec<PathBuf> = std::fs::read_dir(folder).unwrap().map(|file| file.unwrap().path()).collect();
        let start = std::time::Instant::now();
        let count = |files: &[PathBuf]| {
            let mut totals = [0usize; 3];
            for file in files.iter().filter(|file| file.extension().is_some_and(|e| e == "kicad_sym")) {
                let library = file.file_stem().unwrap().to_string_lossy();
                let text = std::fs::read_to_string(file).unwrap();
                let infos = index_symbols(&library, &text);
                totals[0] += infos.len();
                // A few of each: all of them would take minutes.
                for info in infos.iter().step_by(40) {
                    let name = info.id.split_once(':').unwrap().1;
                    let found = symbol_in(&library, name, &text).unwrap_or_else(|| panic!("{}", info.id));
                    assert!(found.symbol.pins.len() >= info.pins, "{}", info.id);
                    assert_eq!(found.info, *info);
                    totals[1] += 1;
                    totals[2] += usize::from(!on_grid(&found.symbol));
                }
            }
            totals
        };
        let totals = std::thread::scope(|scope| {
            let jobs: Vec<_> = files.chunks(files.len().div_ceil(8)).map(|part| scope.spawn(move || count(part))).collect();
            jobs.into_iter().map(|job| job.join().unwrap()).fold([0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]])
        });
        eprintln!("{totals:?} in {:?}", start.elapsed());
        assert!(totals[0] > 10_000, "{totals:?}");
        assert!(totals[2] * 20 < totals[1], "few are off the grid: {totals:?}");
    }
}
