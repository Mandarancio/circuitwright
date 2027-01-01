//! What the parts of a KiCad design are here: kinds of the language, symbols
//! of the libraries, or symbols and footprints that the project gets itself.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use cw_kicad::installed::{self, Found};
use cw_kicad::sexpr::{self, Number, Sexp};
use cw_lang::units::{BaseUnit, parse_value};
use cw_pcb::{Footprint, Layer, Pad};

use super::board::Layout;
use super::circuit::{Circuit, Kind, Part};
use super::{lists, number, of, some, string};

/// How far a pad may be from where the library has it, in millimetres.
const NEAR: f64 = 0.02;

/// The symbols as the sheets have them, which may be others than those of
/// the libraries here.
#[derive(Default)]
pub(crate) struct Symbols {
    /// Each by the name it has there.
    entries: HashMap<String, Vec<Sexp>>,
    /// Which one a part is drawn as.
    drawn: HashMap<String, String>,
    /// The nets that a power symbol names.
    pub supplies: BTreeSet<String>,
    /// The voltages of supplies, in projects that were code before.
    pub volts: HashMap<String, f64>,
}

impl Symbols {
    pub fn of(sheets: &[Vec<Sexp>]) -> Self {
        let mut symbols = Self::default();
        for sheet in sheets {
            for entry in lists(sheet, "lib_symbols").flat_map(|all| lists(all, "symbol")) {
                if let Some(name) = string(entry, 1) {
                    symbols.entries.entry(name.to_string()).or_insert_with(|| entry.to_vec());
                }
            }
        }
        for symbol in sheets.iter().flat_map(|sheet| lists(sheet, "symbol")) {
            let Some(id) = of(symbol, "lib_id") else { continue };
            let entry = of(symbol, "lib_name").unwrap_or(id);
            let property = |name: &str| {
                let property = lists(symbol, "property").find(|property| string(property, 1) == Some(name));
                property.and_then(|property| string(property, 2)).unwrap_or_default()
            };
            let power = symbols.entries.get(entry).is_some_and(|entry| lists(entry, "power").next().is_some());
            if power {
                // The symbol of ours that has a supply's voltage.
                let volts = cw_lang::units::parse_value(property("Voltage"), cw_lang::Span::new(0, 0));
                if let Some(volts) = volts {
                    symbols.volts.insert(property(crate::export::SUPPLIES).to_string(), volts.scaled());
                }
                if !id.ends_with(":PWR_FLAG") {
                    symbols.supplies.insert(property("Value").to_string());
                }
                continue;
            }
            // One name for each use of the sheet.
            let paths = lists(symbol, "instances").flat_map(|all| lists(all, "project")).flat_map(|all| lists(all, "path"));
            let names: Vec<&str> = paths.filter_map(|path| of(path, "reference")).chain([property("Reference")]).collect();
            for name in names {
                symbols.drawn.entry(name.to_string()).or_insert_with(|| entry.to_string());
            }
        }
        symbols
    }

    /// The symbol of a part, as a library would have it.
    fn entry(&self, part: &Part) -> Option<(String, &Vec<Sexp>)> {
        let name = self.drawn.get(&part.reference).unwrap_or(&part.symbol);
        Some((name.clone(), self.entries.get(name)?))
    }
}

/// `library:name` that can be those of files.
fn plain_id(id: &str) -> String {
    let (library, name) = id.split_once(':').unwrap_or(("", id));
    let plain = |text: &str| text.replace(['/', '\\', ':', '"', '\n'], "_").trim_start_matches('.').to_string();
    let library = if library.is_empty() { "Imported".to_string() } else { plain(library) };
    format!("{library}:{}", plain(name))
}

/// The pins that are at one place, for each pin that is not alone.
fn stacks(found: &Found) -> Vec<Vec<String>> {
    let mut places: BTreeMap<[i64; 2], Vec<String>> = BTreeMap::new();
    for pin in &found.symbol.pins {
        let at = [pin.at.position.x.0, pin.at.position.y.0].map(|v| (v * 1e3).round() as i64);
        places.entry(at).or_default().push(pin.number.clone());
    }
    let mut stacks: Vec<Vec<String>> = places.into_values().filter(|pins| pins.len() > 1).collect();
    stacks.iter_mut().for_each(|pins| pins.sort());
    stacks.sort();
    stacks
}

/// Whether two symbols mean the same for a circuit.
fn alike(a: &Found, b: &Found) -> bool {
    cw_doc::symbol_pins(&a.symbol) == cw_doc::symbol_pins(&b.symbol) && stacks(a) == stacks(b)
}

/// A value in the words of the language, and what it says besides: `4.7K 1%`
/// is `4.7k` and `1%`.
fn quantity(value: &str, unit: BaseUnit) -> Option<(String, String)> {
    let value = value.trim();
    let end = value.find([' ', '/', ',', ';', '_']).unwrap_or(value.len());
    let (first, rest) = value.split_at(end);
    let first = first.replace(['Ω', 'Ω'], "").replace(['µ', 'μ'], "u");
    let first = match first.strip_suffix("Ohm").or(first.strip_suffix("ohm")).unwrap_or(&first) {
        text if text.ends_with('K') => format!("{}k", &text[..text.len() - 1]),
        text => text.to_string(),
    };
    let first = match first.strip_suffix(['R', 'r']) {
        Some(ohms) if unit == BaseUnit::Ohm => ohms.to_string(),
        _ => first,
    };
    let parsed = parse_value(&first, cw_lang::Span::new(0, 0))?;
    if !first.starts_with(|c: char| c.is_ascii_digit()) || parsed.base.is_some_and(|base| base != unit) || first.ends_with('%') {
        return None;
    }
    Some((first, rest.trim_matches([' ', '/', ',', ';', '_']).to_string()))
}

/// The kind of the language that a symbol of KiCad's is: its word, its own
/// symbol and what its value measures.
fn own(id: &str, pins: &[(String, String)]) -> Option<(String, &'static str, Option<BaseUnit>)> {
    let (library, name) = id.split_once(':')?;
    let numbers: Vec<&str> = pins.iter().map(|pin| pin.0.as_str()).collect();
    let names: Vec<&str> = pins.iter().map(|pin| pin.1.as_str()).collect();
    if library == "Device" && numbers == ["1", "2"] {
        let plain = name.replace("_Small", "").replace("_US", "");
        let diode = names == ["K", "A"];
        return Some(match plain.as_str() {
            "R" => ("resistor".into(), "R", Some(BaseUnit::Ohm)),
            "C" => ("capacitor".into(), "C", Some(BaseUnit::Farad)),
            "L" => ("inductor".into(), "L", Some(BaseUnit::Henry)),
            "LED" if diode => ("led".into(), "LED", None),
            "D" if diode => ("diode".into(), "D", None),
            "D_Schottky" if diode => ("schottky".into(), "D_Schottky", None),
            _ => return None,
        });
    }
    None
}

/// The libraries of the project that is being made.
pub(crate) struct Library {
    /// Its folder `library`.
    folder: PathBuf,
    /// The folder of the project in KiCad, for what its files name.
    source: PathBuf,
    /// The symbols it gets, by library.
    symbols: BTreeMap<String, Vec<Vec<Sexp>>>,
    /// The ids they have, by what the sheets call them.
    given: HashMap<String, Option<Found>>,
}

impl Library {
    pub fn new(made: &Path, source: &Path) -> Self {
        Self {
            folder: made.join(installed::PROJECT_FOLDER),
            source: source.to_path_buf(),
            symbols: BTreeMap::new(),
            given: HashMap::new(),
        }
    }

    /// What a part is, its pins and those of them that are one. `None` when
    /// it has no pins.
    #[allow(clippy::type_complexity)]
    pub fn kind(
        &mut self,
        part: &Part,
        symbols: &Symbols,
    ) -> Result<Option<(Kind, Vec<(String, String)>, Vec<Vec<String>>)>, String> {
        let found = match symbols.entry(part) {
            Some((name, entry)) => match self.given.get(&name) {
                Some(found) => found.clone(),
                None => {
                    let found = self.symbol(&name, &part.symbol, entry)?;
                    self.given.insert(name, found.clone());
                    found
                }
            },
            None => installed::symbol(&part.symbol).ok(),
        };
        let found = found.ok_or_else(|| format!("The symbol `{}` of {} cannot be read", part.symbol, part.reference))?;
        if found.symbol.pins.is_empty() {
            return Ok(None);
        }
        let pins = cw_doc::symbol_pins(&found.symbol);
        let id = found.symbol.lib_id.clone();
        let named = id.split_once(':').is_some_and(|(_, name)| name == part.value);
        let value = part.value.split_whitespace().collect::<Vec<_>>().join(" ");
        let quoted = || format!("\"{}\"", value.replace('"', "'").replace('\\', "/"));
        let of_library = Kind {
            word: format!("\"{id}\""),
            own: None,
            value: if value.is_empty() || named { String::new() } else { quoted() },
            note: String::new(),
            footprint: found.info.footprint.clone(),
        };
        let kind = match own(&id, &pins) {
            Some((word, own, unit)) => {
                // `R` for a resistor without a value.
                let bare = value.is_empty() || named || value == own;
                match unit.map(|unit| quantity(&value, unit)) {
                    _ if bare => Kind { word, own: Some(own), ..Kind::default() },
                    None => Kind { word, own: Some(own), value: quoted(), ..Kind::default() },
                    Some(Some((value, note))) => Kind { word, own: Some(own), value, note, ..Kind::default() },
                    // Its value is no number.
                    Some(None) => of_library,
                }
            }
            None => of_library,
        };
        Ok(Some((kind, pins, stacks(&found))))
    }

    /// The symbol `entry` of a sheet: that of the libraries here if it is
    /// the same, or else one of the project's own.
    fn symbol(&mut self, name: &str, id: &str, entry: &[Sexp]) -> Result<Option<Found>, String> {
        // A symbol that was changed on the sheet has a name of its own.
        let wanted = match name.contains(':') {
            true => plain_id(name),
            false => plain_id(&format!("{}:{name}", id.split_once(':').map_or("", |id| id.0))),
        };
        let (library, own_name) = wanted.split_once(':').unwrap_or(("Imported", name));
        let old = name.rsplit(':').next().unwrap_or(name);
        let mut entry = entry.to_vec();
        entry[1] = Sexp::String(own_name.into());
        for unit in &mut entry {
            // `NE555_1_1` is the first unit of `NE555`.
            if let Sexp::List(unit) = unit
                && matches!(unit.first(), Some(Sexp::Symbol(head)) if head == "symbol")
                && let Some(Sexp::String(name)) = unit.get_mut(1)
                && let Some(rest) = name.strip_prefix(old)
            {
                *name = format!("{own_name}{rest}");
            }
        }
        let text = format!("(kicad_symbol_lib {})", sexpr::write(&[Sexp::List(entry.clone())]));
        let Some(ours) = installed::symbol_in(library, own_name, &text) else { return Ok(None) };
        if let Ok(known) = installed::symbol(&wanted)
            && alike(&known, &ours)
        {
            return Ok(Some(known));
        }
        if !ours.symbol.pins.is_empty() {
            self.symbols.entry(library.to_string()).or_default().push(entry);
        }
        Ok(Some(ours))
    }

    /// Finds the footprint of each part on the board, and keeps those that
    /// are not as the libraries here have them.
    pub fn footprints(&mut self, layout: &Layout, circuit: &mut Circuit, notes: &mut Vec<String>) -> Result<(), String> {
        let mut own: BTreeMap<String, usize> = BTreeMap::new();
        let mut on_board: HashMap<&str, usize> = HashMap::new();
        for (index, part) in layout.board.footprints.iter().enumerate() {
            on_board.entry(part.reference.as_str()).or_insert(index);
        }
        for part in circuit.parts.iter_mut().filter(|part| !part.left_out) {
            let Some(index) = on_board.get(part.reference.as_str()).copied() else { continue };
            let there = &layout.board.footprints[index];
            part.footprint = plain_id(&there.library_id);
            let known = cw_pcb::library::footprint(&part.footprint).ok();
            if known.is_some_and(|known| fit(&known, there).is_some()) || there.pads.is_empty() {
                continue;
            }
            // One that is not turned over is told as it is.
            let kept = own.entry(part.footprint.clone()).or_insert(index);
            if layout.board.footprints[*kept].layer == Layer::Bcu && there.layer != Layer::Bcu {
                *kept = index;
            }
        }
        for (id, index) in &own {
            let (library, name) = id.split_once(':').unwrap_or(("Imported", id));
            let folder = self.folder.join("footprints").join(format!("{library}.pretty"));
            let entry = of_library(&layout.footprints[*index], name, &layout.board.footprints[*index]);
            self.models(&entry)?;
            save(&folder.join(format!("{name}.kicad_mod")), &sexpr::write(&[Sexp::List(entry)]))?;
        }
        installed::changed();
        // Two parts may have one footprint by its name, but not by its pads.
        let differ = circuit.parts.iter().filter(|part| !part.left_out).filter(|part| {
            let Some(there) = on_board.get(part.reference.as_str()).map(|index| &layout.board.footprints[*index]) else {
                return false;
            };
            !there.pads.is_empty()
                && cw_pcb::library::footprint(&part.footprint).map_or(true, |known| fit(&known, there).is_none())
        });
        let differ: Vec<&str> = differ.map(|part| part.name.as_str()).collect();
        if !differ.is_empty() {
            notes.push(format!("Changed on the board, so that their pads are not as in their footprint: {}", some(&differ)));
        }
        Ok(())
    }

    /// Copies the 3D models that are beside the KiCad project.
    fn models(&self, footprint: &[Sexp]) -> Result<(), String> {
        for model in lists(footprint, "model") {
            let Some(inner) = string(model, 1).and_then(|path| path.strip_prefix("${KIPRJMOD}/")) else { continue };
            let file = self.source.join(inner);
            let (true, Some(name)) = (file.is_file(), file.file_name()) else { continue };
            let folder = self.folder.join("models");
            std::fs::create_dir_all(&folder)
                .and_then(|()| std::fs::copy(&file, folder.join(name)))
                .map_err(|error| format!("Cannot copy {}: {error}", file.display()))?;
        }
        Ok(())
    }

    /// The folders of the footprint libraries that KiCad knows, those of the
    /// project before those of the user.
    fn tables(&self) -> HashMap<String, PathBuf> {
        let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_default();
        let config = std::env::var_os("KICAD_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".config/kicad/10.0"));
        // Where KiCad's package manager puts what it installs.
        let packages = std::env::var_os("KICAD10_3RD_PARTY").map(PathBuf::from);
        let packages = packages.unwrap_or_else(|| home.join(".local/share/kicad/10.0/3rdparty"));
        let mut folders = HashMap::new();
        for table in [self.source.join("fp-lib-table"), config.join("fp-lib-table")] {
            let text = std::fs::read_to_string(table).unwrap_or_default();
            let Some(Sexp::List(rows)) = sexpr::parse(&text).ok().and_then(|all| all.into_iter().next()) else { continue };
            for row in lists(&rows, "lib") {
                let (Some(name), Some(uri)) = (of(row, "name"), of(row, "uri")) else { continue };
                let uri = uri.replace("${KIPRJMOD}", &self.source.to_string_lossy());
                let uri = uri.replace("${KICAD10_3RD_PARTY}", &packages.to_string_lossy());
                folders.entry(name.to_string()).or_insert_with(|| PathBuf::from(uri));
            }
        }
        folders
    }

    /// Writes the symbols, and gets the footprints that are not on a board
    /// from the libraries the KiCad project names.
    pub fn missing(&self, circuit: &Circuit, notes: &mut Vec<String>) -> Result<(), String> {
        for (library, entries) in &self.symbols {
            let mut all = vec![
                Sexp::Symbol("kicad_symbol_lib".into()),
                list("version", vec![Sexp::Number(Number { value: 20241209.0, unit: None, text: "20241209".into() })]),
                list("generator", vec![Sexp::String("circuitwright".into())]),
            ];
            all.extend(entries.iter().cloned().map(Sexp::List));
            let file = self.folder.join("symbols").join(format!("{library}.kicad_sym"));
            save(&file, &sexpr::write(&[Sexp::List(all)]))?;
        }
        let rows = self.tables();
        let mut unknown: Vec<&str> = Vec::new();
        for part in circuit.parts.iter().filter(|part| !part.left_out && part.footprint.contains(':')) {
            if cw_pcb::library::footprint(&part.footprint).is_ok() || unknown.contains(&part.footprint.as_str()) {
                continue;
            }
            let (library, name) = part.footprint.split_once(':').unwrap_or_default();
            let file = format!("{name}.kicad_mod");
            let text = rows.get(library).and_then(|folder| std::fs::read_to_string(folder.join(&file)).ok());
            match text {
                Some(text) => {
                    if let Some(Sexp::List(entry)) = sexpr::parse(&text).ok().and_then(|all| all.into_iter().next()) {
                        self.models(&entry)?;
                    }
                    save(&self.folder.join("footprints").join(format!("{library}.pretty")).join(file), &text)?;
                    installed::changed();
                }
                None => unknown.push(&part.footprint),
            }
        }
        if !unknown.is_empty() {
            notes.push(format!("Footprints that are in no library here: {}", some(&unknown)));
        }
        Ok(())
    }
}

fn save(path: &Path, text: &str) -> Result<(), String> {
    let folder = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(folder)
        .and_then(|()| std::fs::write(path, text))
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))
}

fn list(head: &str, rest: Vec<Sexp>) -> Sexp {
    Sexp::List(std::iter::once(Sexp::Symbol(head.into())).chain(rest).collect())
}

/// How a footprint of a library has to be turned to lie as `there`, if its
/// pads then are where those are. On the bottom the language turns a part
/// over another edge than KiCad does.
pub(crate) fn fit(known: &Footprint, there: &Footprint) -> Option<f64> {
    if known.pads.len() != there.pads.len() {
        return None;
    }
    let bottom = there.layer == Layer::Bcu;
    let near = |a: f64, b: f64| (a - b).abs() < NEAR;
    let lies = |rotation: &f64| {
        there.pads.iter().all(|pad| {
            let at = there.pad_centre(pad);
            let size = pad.extent();
            known.pads.iter().filter(|other| other.number == pad.number).any(|other| {
                let [x, y] = other.at;
                let [x, y] = cw_pcb::board::rotated([if bottom { -x } else { x }, y], *rotation);
                let turn = if bottom { -other.rotation } else { other.rotation } + rotation;
                let turned = Pad { rotation: turn, ..other.clone() }.extent();
                near(there.at[0] + x, at[0])
                    && near(there.at[1] + y, at[1])
                    && near(turned[0], size[0])
                    && near(turned[1], size[1])
                    && near(other.drill.unwrap_or(0.0), pad.drill.unwrap_or(0.0))
            })
        })
    };
    let turned = [there.rotation, there.rotation + 180.0];
    // Many fit both ways round: the likelier first.
    let order = if bottom { [turned[1], turned[0]] } else { turned };
    order.into_iter().find(lies).map(|rotation| rotation.rem_euclid(360.0))
}

/// A footprint of a board as a library has it: at the origin, not turned, on
/// the top and on no net.
pub(crate) fn of_library(entry: &[Sexp], name: &str, there: &Footprint) -> Vec<Sexp> {
    const PLACE: [&str; 11] = [
        "at", "uuid", "tstamp", "path", "sheetname", "sheetfile", "locked", "placed", "zone", "group", "units",
    ];
    let bottom = there.layer == Layer::Bcu;
    let kept = entry.iter().enumerate().filter(|(index, item)| match item {
        Sexp::List(inner) => !matches!(inner.first(), Some(Sexp::Symbol(head)) if PLACE.contains(&head.as_str())),
        Sexp::Symbol(word) => *index == 0 || !PLACE.contains(&word.as_str()),
        _ => true,
    });
    let mut kept: Vec<Sexp> = kept.map(|(_, item)| laid_flat(item, there.rotation, bottom)).collect();
    kept[1] = Sexp::String(name.into());
    for item in &mut kept {
        if let Sexp::List(inner) = item
            && string(inner, 0) == Some("property")
            && let (Some("Reference"), Some(value)) = (string(inner, 1).map(str::to_owned).as_deref(), inner.get_mut(2))
        {
            *value = Sexp::String("REF**".into());
        }
    }
    kept
}

/// An item of a footprint as it is before the part is placed.
fn laid_flat(item: &Sexp, turn: f64, bottom: bool) -> Sexp {
    turned(item, bottom, &|angle| if bottom { turn - angle } else { angle - turn })
}

/// An item of a library's footprint as a board has it.
pub(crate) fn placed(item: &Sexp, turn: f64, bottom: bool) -> Sexp {
    turned(item, bottom, &|angle| if bottom { turn - angle } else { angle + turn })
}

/// An item of a footprint, on no net, with its angles as `angle` gives them
/// and turned over when it goes to the bottom or comes from there.
fn turned(item: &Sexp, over: bool, angle: &dyn Fn(f64) -> f64) -> Sexp {
    let Sexp::List(items) = item else {
        return match item {
            Sexp::String(name) if over => Sexp::String(other_side(name)),
            other => other.clone(),
        };
    };
    let value = |value: f64| Sexp::Number(Number { value, unit: None, text: crate::edit::number(value) });
    let word = |word: &str| Sexp::Symbol(word.into());
    let head = string(items, 0).unwrap_or_default().to_string();
    match head.as_str() {
        // These have words of their own, and a model is not mirrored.
        "model" | "descr" | "tags" => return item.clone(),
        "at" | "start" | "end" | "mid" | "center" | "xy" | "offset" => {
            let mut items = items.clone();
            if let (true, Some(y)) = (over, number(&items, 2)) {
                items[2] = value(-y);
            }
            if head == "at" {
                let angle = angle(number(&items, 3).unwrap_or(0.0)).rem_euclid(360.0);
                items.truncate(3);
                if angle != 0.0 {
                    items.push(value(angle));
                }
            }
            return Sexp::List(items);
        }
        "chamfer" if over => {
            let other = |corner: &Sexp| match corner {
                Sexp::Symbol(name) if name.starts_with("top") => word(&name.replacen("top", "bottom", 1)),
                Sexp::Symbol(name) => word(&name.replacen("bottom", "top", 1)),
                other => other.clone(),
            };
            return Sexp::List(items.iter().map(other).collect());
        }
        // A text on the bottom is read from there.
        "effects" if over => {
            let mut items = items.clone();
            let at = items.iter().position(|part| matches!(part, Sexp::List(part) if string(part, 0) == Some("justify")));
            let mut sides = match at.map(|at| items.remove(at)) {
                Some(Sexp::List(sides)) => sides,
                _ => vec![word("justify")],
            };
            match sides.iter().position(|side| *side == word("mirror")) {
                Some(at) => _ = sides.remove(at),
                None => sides.push(word("mirror")),
            }
            if sides.len() > 1 {
                items.push(Sexp::List(sides));
            }
            return Sexp::List(items);
        }
        _ => {}
    }
    let gone = |item: &&Sexp| match item {
        Sexp::List(inner) => {
            !matches!(string(inner, 0), Some("net" | "uuid" | "tstamp" | "pinfunction" | "pintype"))
        }
        _ => true,
    };
    // Names and texts are not those of layers.
    let words = match head.as_str() {
        "property" | "fp_text" | "fp_text_box" => 3,
        "pad" | "footprint" => 2,
        _ => 1,
    };
    // A point has a place, but no angle.
    let angle = if head == "point" { &|_| 0.0 } else { angle };
    let inner = items.iter().enumerate().filter(|(_, item)| gone(item));
    Sexp::List(inner.map(|(index, item)| if index < words { item.clone() } else { turned(item, over, angle) }).collect())
}

/// `F.Mask` for `B.Mask`.
fn other_side(layer: &str) -> String {
    match layer.split_once('.') {
        Some(("F", rest)) => format!("B.{rest}"),
        Some(("B", rest)) => format!("F.{rest}"),
        _ => layer.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_read_as_people_write_them() {
        let ohms = |text: &str| quantity(text, BaseUnit::Ohm);
        let two = |a: &str, b: &str| Some((a.to_string(), b.to_string()));
        assert_eq!(ohms("4.7K 1%"), two("4.7k", "1%"));
        assert_eq!(ohms("100R"), two("100", ""));
        assert_eq!(ohms("10kΩ"), two("10k", ""));
        assert_eq!((ohms("DNP"), ohms("100nF"), ohms("1%")), (None, None, None));
        assert_eq!(quantity("0.1µF/50V", BaseUnit::Farad), two("0.1uF", "50V"));
    }

    /// A part of a board, turned and on the bottom, is its footprint again.
    #[test]
    fn a_footprint_comes_off_the_board_as_it_was() {
        let text = r#"(footprint "L:N" (layer "B.Cu") (uuid "x") (at 10 20 90) (path "/a")
            (property "Reference" "U1" (at 0 2 270) (layer "B.SilkS"))
            (fp_line (start 0 -1) (end 1 -1) (layer "B.SilkS"))
            (pad "1" smd rect (at -2 -1 90) (size 1 0.5) (layers "B.Cu" "B.Mask") (net 3 "GND") (pintype "input"))
            (pad "2" smd rect (at 2 -1 90) (size 1 0.5) (layers "B.Cu" "B.Mask") (net 0 "")))"#;
        let parsed = sexpr::parse(text).unwrap();
        let Sexp::List(entry) = &parsed[0] else { panic!() };
        let board = cw_pcb::load(&format!("(kicad_pcb {text})")).unwrap();
        let flat = of_library(entry, "N", &board.footprints[0]);
        let written = sexpr::write(&[Sexp::List(flat)]);
        for gone in ["B.Cu", "B.SilkS", "path", "GND", "pintype", "U1"] {
            assert!(!written.contains(gone), "{gone}: {written}");
        }
        let flat = cw_pcb::load(&format!("(kicad_pcb {written})")).unwrap().footprints.remove(0);
        let pads: Vec<_> = flat.pads.iter().map(|pad| (pad.at, pad.rotation, pad.layers.clone())).collect();
        assert_eq!(pads, [([-2.0, 1.0], 0.0, vec![Layer::Fcu]), ([2.0, 1.0], 0.0, vec![Layer::Fcu])]);
        assert_eq!(fit(&flat, &board.footprints[0]), Some(270.0));
        let turned = Footprint { at: [1.0, 1.0], rotation: 0.0, ..flat.clone() };
        assert_eq!(fit(&flat, &turned), Some(0.0));
    }
}
