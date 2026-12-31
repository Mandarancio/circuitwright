//! A design as a KiCad project to go on with there: the schematic, the board
//! with its design rules, and the symbols and footprints that KiCad has not
//! itself.
//!
//! What `build` writes is for other tools to read. Here each part of the
//! board belongs to its symbol, is drawn as its library has it, and is on
//! nets of KiCad's names, so that KiCad finds the two alike and can bring one
//! up to date from the other.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use cw_core::geometry::{Degrees, Placement, Point};
use cw_core::schematic::{Item, LabelKind, Property, SymbolInstance, SymbolInstanceRef};
use cw_doc::Lowered;
use cw_kicad::installed::{self, Origin};
use cw_kicad::sch::{LibSymbol, PinType, SchematicFile, write_library, write_schematic};
use cw_kicad::sexpr::{self, Number, Sexp};
use cw_pcb::{Board, Footprint, Layer, Net};
use serde_json::{Value, json};

use crate::Carried;
use crate::export::{self, FLAG, property};
use crate::import::library::{of_library, placed};
use crate::import::{lists, number, string};

/// The folder it goes to, beside the code.
pub const FOLDER: &str = "kicad";

/// The file that remembers what was written, to notice what was changed since.
const WRITTEN: &str = ".circuitwright";

/// Writes the KiCad project `name` to `dir` and returns its files, the
/// `.kicad_pro` first. One that was changed in KiCad since it was written is
/// left alone, unless `force` says otherwise. `carried` is what the project of
/// code has for KiCad alone.
pub fn write(lowered: &Lowered, dir: &Path, name: &str, carried: &Carried, force: bool) -> Result<Vec<PathBuf>, String> {
    let files = project(lowered, name, carried)?;
    if !force {
        untouched(dir, name)?;
    }
    let mut written = Vec::new();
    for (inner, content) in &files {
        let path = dir.join(inner);
        let folder = path.parent().unwrap_or(dir);
        let failed = |error: std::io::Error| format!("Cannot write {}: {error}", path.display());
        std::fs::create_dir_all(folder).map_err(failed)?;
        match content {
            Content::Text(text) => std::fs::write(&path, text),
            Content::Copy(from) => std::fs::copy(from, &path).map(|_| ()),
        }
        .map_err(failed)?;
        written.push(path);
    }
    let sums = files.iter().filter_map(|(inner, content)| match content {
        Content::Text(text) if watched(inner, name) => Some(format!("{} {inner}\n", sum(text.as_bytes()))),
        _ => None,
    });
    let path = dir.join(WRITTEN);
    std::fs::write(&path, sums.collect::<String>())
        .map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    Ok(written)
}

/// Whether someone may have worked on this file in KiCad.
fn watched(inner: &str, name: &str) -> bool {
    ["kicad_sch", "kicad_pcb"].iter().any(|ending| inner == format!("{name}.{ending}"))
}

/// Whether `dir` has nothing that would be lost.
fn untouched(dir: &Path, name: &str) -> Result<(), String> {
    let known = std::fs::read_to_string(dir.join(WRITTEN)).unwrap_or_default();
    for file in [format!("{name}.kicad_sch"), format!("{name}.kicad_pcb")] {
        let path = dir.join(&file);
        let Ok(there) = std::fs::read(&path) else { continue };
        if !known.lines().any(|line| line == format!("{} {file}", sum(&there))) {
            return Err(format!("{} was changed in KiCad, so it is not replaced: move that folder away first", path.display()));
        }
    }
    Ok(())
}

/// A number that another content hardly has (FNV-1a).
fn sum(bytes: &[u8]) -> String {
    let step = |sum: u64, byte: &u8| (sum ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
    format!("{:016x}", bytes.iter().fold(0xcbf2_9ce4_8422_2325, step))
}

enum Content {
    Text(String),
    Copy(PathBuf),
}

/// The files of the project, by their places in it.
fn project(lowered: &Lowered, name: &str, carried: &Carried) -> Result<Vec<(String, Content)>, String> {
    let mut sheet = export::sheet(lowered, name);
    fed(&mut sheet);
    let netlist = cw_netlist::resolve(&sheet.document, &sheet.lib_symbols);
    let nets = kicad_nets(&sheet, &netlist);
    let mut own = Own::new(name);
    let marks = own.symbols(&mut sheet);
    own.footprints(&mut sheet, lowered.board.as_ref());

    let mut schematic = write_schematic(&sheet);
    for (id, ours) in marks {
        schematic = schematic.replace(&format!("\"{id}\""), &format!("\"{ours}\""));
    }
    let schematic = own.embedded(schematic);
    let board = lowered.board.as_ref().map(|board| {
        let board = with_nets(board, &nets);
        let text = own.board(&board, &sheet);
        (board, text)
    });
    let mut settings = settings(name, &sheet, board.as_ref().map(|board| &board.0), lowered);
    carried.settle(&mut settings);
    let mut files = vec![
        (format!("{name}.kicad_pro"), Content::Text(settings.to_string())),
        (format!("{name}.kicad_sch"), Content::Text(schematic)),
    ];
    files.extend(board.map(|(_, text)| (format!("{name}.kicad_pcb"), Content::Text(text))));
    let rules = design_rules(lowered.board.as_ref(), carried.rules.as_deref());
    files.extend(rules.map(|rules| (format!("{name}.kicad_dru"), Content::Text(rules))));
    files.extend(own.files());
    Ok(files)
}

/// Whether KiCad's own libraries have the symbol `id`, with its pins where
/// they are in `items`.
fn kicads(id: &str, items: &[Sexp]) -> bool {
    cw_kicad::library_symbol::parse(items).is_some_and(|symbol| same(id, &symbol))
}

fn same(id: &str, symbol: &LibSymbol) -> bool {
    let Ok(theirs) = installed::symbol(id) else { return false };
    let library = id.split_once(':').map_or("", |id| id.0);
    // One of the same name that is nearer hides KiCad's.
    let mut near = installed::symbol_folders().into_iter().filter(|(origin, _)| *origin != Origin::KiCad);
    let hidden = near.any(|(_, folder)| folder.join(format!("{library}.kicad_sym")).is_file());
    let pins = |symbol: &LibSymbol| {
        let place = |v: f64| (v * 1e3).round() as i64;
        let pins = symbol.pins.iter().map(|pin| {
            (pin.number.clone(), place(pin.at.position.x.0), place(pin.at.position.y.0))
        });
        pins.collect::<BTreeSet<_>>()
    };
    theirs.plain && !hidden && pins(&theirs.symbol) == pins(symbol)
}

/// Puts a power flag on each net that is drawn as a supply and that no pin
/// feeds, as one that comes in by a connector: KiCad takes it for dead.
fn fed(sheet: &mut SchematicFile) {
    let netlist = cw_netlist::resolve(&sheet.document, &sheet.lib_symbols);
    let kinds: HashMap<uuid::Uuid, &LibSymbol> = export::symbols(sheet)
        .filter_map(|part| Some((part.uuid, sheet.lib_symbols.iter().find(|lib| lib.lib_id == part.lib_id)?)))
        .collect();
    let feeds = |pin: &cw_netlist::PinRef| {
        let kind = kinds.get(&pin.symbol).and_then(|lib| lib.pins.iter().find(|other| other.number == pin.number));
        kind.is_some_and(|pin| pin.pin_type == PinType::PowerOut)
    };
    let dead: HashSet<&str> = netlist.nets.iter().filter(|net| !net.pins.iter().any(feeds)).map(|net| net.name.as_str()).collect();
    let mut places: BTreeMap<String, Point> = BTreeMap::new();
    for item in &sheet.document.items {
        if let Item::Label(label) = item
            && label.kind == LabelKind::Power
            && dead.contains(label.text.as_str())
        {
            places.entry(label.text.clone()).or_insert(label.at);
        }
    }
    let Some(flag) = cw_kicad::seed_symbols::prefixed_symbols().into_iter().find(|symbol| symbol.lib_id == FLAG) else { return };
    if places.is_empty() {
        return;
    }
    if !sheet.lib_symbols.iter().any(|symbol| symbol.lib_id == FLAG) {
        sheet.lib_symbols.push(flag);
    }
    let path = format!("/{}", sheet.document.uuid);
    let project = export::symbols(sheet).find_map(|symbol| symbol.instances.first()).map(|there| there.project.clone());
    let before = export::symbols(sheet).filter(|symbol| symbol.lib_id == FLAG).count();
    for (index, position) in places.into_values().enumerate() {
        let reference = format!("#FLG{:02}", before + index + 1);
        let at = Placement { position, rotation: Degrees(90.0), mirror: None };
        let mut symbol = SymbolInstance::new(FLAG, at);
        let hidden = |name: &str, value: &str| Property { name: name.into(), value: value.into(), hidden: true };
        symbol.properties = vec![hidden("Reference", &reference), hidden("Value", "PWR_FLAG")];
        let project = project.clone().unwrap_or_default();
        symbol.instances = vec![SymbolInstanceRef { project, path: path.clone(), reference, unit: 1 }];
        sheet.document.items.push(Item::Symbol(symbol));
    }
}

/// The net of each pin, by the part and the pin's number, as KiCad calls it.
fn kicad_nets(sheet: &SchematicFile, netlist: &cw_netlist::Netlist) -> HashMap<(String, String), String> {
    let marks: HashSet<&str> = sheet
        .document
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Label(label) if matches!(label.kind, LabelKind::Power | LabelKind::Global) => Some(label.text.as_str()),
            _ => None,
        })
        .collect();
    let made = |name: &str| name.starts_with("Net-(") || name.starts_with("unconnected-(");
    let mut nets = HashMap::new();
    for (name, pins) in export::nets(sheet, netlist) {
        // A label is only known on its sheet, whose path goes before it.
        let name = if marks.contains(name.as_str()) || made(&name) { name } else { format!("/{name}") };
        nets.extend(pins.into_iter().map(|pin| (pin, name.clone())));
    }
    nets
}

/// The board with KiCad's names for its nets, those of pins without a
/// connection included.
fn with_nets(board: &Board, names: &HashMap<(String, String), String>) -> Board {
    let mut board = board.clone();
    let mut known: HashMap<String, usize> = HashMap::new();
    for part in &board.footprints {
        for pad in part.pads.iter().filter(|pad| pad.net != 0) {
            let Some(name) = names.get(&(part.reference.clone(), pad.number.clone())) else { continue };
            if let Some(net) = board.nets.iter_mut().find(|net| net.index == pad.net) {
                net.name.clone_from(name);
                known.insert(name.clone(), pad.net);
            }
        }
    }
    let mut next = board.nets.iter().map(|net| net.index).max().unwrap_or(0) + 1;
    for part in &mut board.footprints {
        for pad in part.pads.iter_mut().filter(|pad| pad.net == 0) {
            let Some(name) = names.get(&(part.reference.clone(), pad.number.clone())) else { continue };
            pad.net = *known.entry(name.clone()).or_insert_with(|| {
                board.nets.push(Net { index: next, name: name.clone() });
                next += 1;
                next - 1
            });
        }
    }
    board
}

/// What the project has to bring along.
struct Own {
    /// The name of its library of symbols.
    name: String,
    symbols: Vec<(LibSymbol, String)>,
    /// The footprints, by library and name; `None` until the board has one.
    footprints: BTreeMap<(String, String), Option<Vec<Sexp>>>,
    /// The id each footprint gets that KiCad has not.
    ids: HashMap<String, String>,
    /// The 3D models, by the name of the file.
    models: BTreeMap<String, PathBuf>,
}

/// A name that a library can have for something.
fn plain(name: &str) -> String {
    name.replace(['/', '\\', ':', '"', ' ', '{', '}'], "_").trim_start_matches('.').to_string()
}

impl Own {
    fn new(name: &str) -> Self {
        let (symbols, footprints, ids, models) = Default::default();
        Self { name: plain(name), symbols, footprints, ids, models }
    }

    /// Gives each symbol the id KiCad has it by, or that of the project's
    /// library. Returns the ids of the supplies to change in the text, for a
    /// label becomes one only there.
    fn symbols(&mut self, sheet: &mut SchematicFile) -> Vec<(String, String)> {
        let mut taken: HashSet<String> = HashSet::new();
        let mut marks = Vec::new();
        let mut ids: HashMap<String, String> = HashMap::new();
        let letters: HashMap<String, String> = export::symbols(sheet)
            .filter_map(|part| Some((part.lib_id.clone(), property(part, "Reference")?.to_string())))
            .collect();
        let supply = |id: &str| id.starts_with("power:");
        for symbol in sheet.lib_symbols.iter().filter(|symbol| supply(&symbol.lib_id)) {
            let id = &symbol.lib_id;
            if !same(id, symbol) {
                let name = &id["power:".len()..];
                taken.insert(name.to_string());
                marks.push((id.clone(), format!("{}:{name}", self.name)));
                self.symbols.push((LibSymbol { lib_id: name.into(), ..symbol.clone() }, "#PWR".into()));
            }
        }
        for symbol in sheet.lib_symbols.iter_mut().filter(|symbol| !supply(&symbol.lib_id)) {
            let id = symbol.lib_id.clone();
            let name = id.rsplit(':').next().unwrap_or(&id);
            let theirs = match id.strip_prefix("elec-seed:") {
                Some(name) => ["Device", "Connector_Generic", "power"].iter().map(|library| format!("{library}:{name}")).collect(),
                None => vec![id.clone()],
            };
            let new = theirs.into_iter().find(|id| same(id, symbol)).unwrap_or_else(|| {
                let plain = plain(name);
                let name = std::iter::once(plain.clone()).chain((2..).map(|number| format!("{plain}_{number}")));
                let name = name.into_iter().find(|name| !taken.contains(name)).expect("there is another number");
                taken.insert(name.clone());
                let letter = letters.get(&id).map_or("U", String::as_str);
                let letter = letter.rsplit('_').next().unwrap_or("U").trim_end_matches(|c: char| c.is_ascii_digit());
                let letter = if letter.is_empty() { "U" } else { letter };
                self.symbols.push((LibSymbol { lib_id: name.clone(), ..symbol.clone() }, letter.into()));
                format!("{}:{name}", self.name)
            });
            symbol.lib_id.clone_from(&new);
            ids.insert(id, new);
        }
        for item in &mut sheet.document.items {
            if let Item::Symbol(symbol) = item
                && let Some(new) = ids.get(&symbol.lib_id)
            {
                symbol.lib_id.clone_from(new);
            }
        }
        marks
    }

    /// The text of a schematic with its symbols as their libraries have them:
    /// ours leave out some of what KiCad's say.
    fn embedded(&self, text: String) -> String {
        let Ok(mut parsed) = sexpr::parse(&text) else { return text };
        let Some(Sexp::List(items)) = parsed.first_mut() else { return text };
        let ours = entry(&write_library(&self.symbols)).unwrap_or_default();
        let library = items.iter_mut().find_map(|item| match item {
            Sexp::List(item) if string(item, 0) == Some("lib_symbols") => Some(item),
            _ => None,
        });
        for symbol in library.into_iter().flat_map(|all| all.iter_mut().skip(1)) {
            let Sexp::List(items) = &*symbol else { continue };
            let id = string(items, 1).unwrap_or_default();
            let own = id.strip_prefix(&self.name).and_then(|rest| rest.strip_prefix(':'));
            let found = match own {
                Some(name) => lists(&ours, "symbol").find(|entry| string(entry, 1) == Some(name)).map(|entry| {
                    let mut entry = entry.to_vec();
                    entry[1] = Sexp::String(id.into());
                    Sexp::List(entry)
                }),
                None => installed::embedded(id).filter(|_| kicads(id, items)),
            };
            if let Some(found) = found {
                *symbol = found;
            }
        }
        sexpr::write(&parsed)
    }

    /// Decides under which id each footprint is known in the project, and
    /// tells the symbols.
    fn footprints(&mut self, sheet: &mut SchematicFile, board: Option<&Board>) {
        for item in &mut sheet.document.items {
            let Item::Symbol(symbol) = item else { continue };
            let reference = property(symbol, "Reference").unwrap_or_default().to_string();
            if reference.starts_with('#') {
                continue;
            }
            let said = property(symbol, "Footprint").filter(|said| !said.is_empty()).map(str::to_owned);
            let there = board.and_then(|board| board.footprint_by_reference(&reference));
            let id = match there {
                Some(part) => Some(part.library_id.clone()),
                // As the board would have it.
                None => {
                    let name = symbol.lib_id.rsplit(':').next().unwrap_or_default();
                    let pins = sheet.lib_symbols.iter().find(|lib| lib.lib_id == symbol.lib_id).map_or(0, |lib| lib.pins.len());
                    let full = cw_doc::full_package(&format!("elec-seed:{name}"), pins, said.as_deref());
                    full.or(said).filter(|id| cw_pcb::library::footprint(id).is_ok())
                }
            };
            let id = id.map(|id| self.footprint(&id)).unwrap_or_default();
            // KiCad calls a part without a value as its symbol.
            if property(symbol, "Value").is_none_or(str::is_empty) {
                let value = symbol.lib_id.rsplit(':').next().unwrap_or_default().to_string();
                symbol.properties.retain(|property| property.name != "Value");
                symbol.properties.push(Property { name: "Value".into(), value, hidden: false });
            }
            match symbol.properties.iter_mut().find(|property| property.name == "Footprint") {
                Some(property) => property.value = id,
                None => symbol.properties.push(Property { name: "Footprint".into(), value: id, hidden: true }),
            }
        }
    }

    /// The id of a footprint in the project.
    fn footprint(&mut self, id: &str) -> String {
        if let Some(known) = self.ids.get(id) {
            return known.clone();
        }
        let file = cw_pcb::library::text(id);
        let theirs = matches!(&file, Ok((Origin::KiCad, _)));
        let ours = if theirs {
            id.to_string()
        } else {
            let (library, name) = id.split_once(':').filter(|id| !id.0.starts_with("elec-")).unwrap_or((&self.name, id));
            let (library, name) = (plain(library), plain(name.rsplit(':').next().unwrap_or(name)));
            let entry = file.ok().and_then(|(_, text)| entry(&text)).map(|entry| self.with_models(entry, id));
            self.footprints.insert((library.clone(), name.clone()), entry);
            format!("{library}:{name}")
        };
        self.ids.insert(id.to_string(), ours.clone());
        ours
    }

    /// Where a 3D model is for the project: those that are no part of KiCad
    /// come along.
    fn model(&mut self, path: &str) -> String {
        let file = Path::new(path);
        let kicad = installed::footprint_folders().into_iter().filter(|(origin, _)| *origin == Origin::KiCad);
        let kicad = kicad.map(|(_, folder)| folder.with_file_name("3dmodels")).any(|folder| file.starts_with(folder));
        match file.file_name().map(|name| name.to_string_lossy().into_owned()) {
            Some(name) if file.is_file() && !kicad => {
                self.models.insert(name.clone(), file.to_path_buf());
                format!("${{KIPRJMOD}}/library/models/{name}")
            }
            _ => path.to_string(),
        }
    }

    /// A footprint of a library with the 3D models found for it.
    fn with_models(&mut self, mut entry: Vec<Sexp>, id: &str) -> Vec<Sexp> {
        let Ok(known) = cw_pcb::library::footprint(id) else { return entry };
        let is_model = |part: &Sexp| matches!(part, Sexp::List(part) if string(part, 0) == Some("model"));
        entry.retain(|part| !is_model(part));
        let models: Vec<Sexp> = known.models.iter().map(|model| {
            let path = self.model(&model.path);
            cw_pcb::write::model(&cw_pcb::Model { path, ..model.clone() })
        }).collect();
        entry.extend(models);
        entry
    }

    /// The text of the board, its parts as their libraries have them.
    fn board(&mut self, board: &Board, sheet: &SchematicFile) -> String {
        let text = export::board_text(board);
        let Ok(mut parsed) = sexpr::parse(&text) else { return text };
        let Some(Sexp::List(items)) = parsed.first_mut() else { return text };
        let mut parts = board.footprints.iter();
        for item in items.iter_mut() {
            let Sexp::List(node) = item else { continue };
            if string(node, 0) != Some("footprint") {
                continue;
            }
            let Some(part) = parts.next() else { break };
            let id = self.footprint(&part.library_id);
            // One that no library has goes to that of the project.
            if let Some((library, name)) = id.split_once(':')
                && let Some(entry @ None) = self.footprints.get_mut(&(library.to_string(), name.to_string()))
            {
                *entry = Some(of_library(node, name, &cw_pcb::write::as_kicad(part)));
            }
            let symbol = export::symbols(sheet).find(|symbol| property(symbol, "Reference") == Some(&part.reference));
            *node = self.part(&cw_pcb::write::as_kicad(part), &board.nets, node, &id, symbol);
        }
        sexpr::write(&parsed)
    }

    /// A part of the board, from the footprint of its library where the pads
    /// of that are where those of the part are.
    fn part(&mut self, part: &Footprint, nets: &[Net], node: &[Sexp], id: &str, symbol: Option<&cw_core::schematic::SymbolInstance>) -> Vec<Sexp> {
        let bottom = part.layer == Layer::Bcu;
        let entry = cw_pcb::library::text(&part.library_id).ok().and_then(|(_, text)| entry(&text));
        let drawn = entry.map(|entry| drawn(&entry, part, nets, bottom)).filter(|drawn| agree(drawn, part));
        let head = |item: &Sexp| match item {
            Sexp::List(item) => string(item, 0).unwrap_or_default().to_string(),
            _ => String::new(),
        };
        let uuid = part.uuid.strip_prefix("fp-").unwrap_or(&part.uuid);
        let uuid = uuid::Uuid::try_parse(uuid).unwrap_or_else(|_| uuid::Uuid::new_v4()).to_string();
        let mut new = vec![word("footprint"), Sexp::String(id.into())];
        let mut own: Vec<Sexp> = node[2..].iter().filter(|item| !["uuid", "attr", "model"].contains(&head(item).as_str())).cloned().collect();
        let place = own.iter().position(|item| head(item) == "at").map_or(0, |at| at + 1);
        own.insert(place, list("uuid", [Sexp::String(uuid)]));
        let is_field = |item: &Sexp, name: &str| matches!(item, Sexp::List(item) if string(item, 0) == Some("property") && string(item, 1) == Some(name));
        let mut value = own.iter().find(|item| is_field(item, "Value")).cloned();
        let mut attr = node.iter().find(|item| head(item) == "attr").cloned();
        let unfitted = symbol.is_some_and(|symbol| symbol.dnp);
        let mut drawing = Vec::new();
        if let Some(drawn) = drawn {
            // Its pads are the library's, on the nets of ours.
            own.retain(|item| head(item) != "pad");
            value = drawn.iter().find(|item| is_field(item, "Value")).cloned().or(value);
            attr = drawn.iter().find(|item| head(item) == "attr").cloned().or(attr);
            drawing = drawn;
            drawing.retain(|item| !["property", "attr", "layer", "model", "descr", "tags"].contains(&head(item).as_str()));
        }
        own.retain(|item| !is_field(item, "Value"));
        new.extend(own);
        if let Some(Sexp::List(mut value)) = value {
            let text = symbol.and_then(|symbol| property(symbol, "Value")).unwrap_or(&part.reference);
            value[2] = Sexp::String(text.into());
            let at = new.iter().rposition(|item| head(item) == "property").map_or(new.len(), |at| at + 1);
            new.insert(at, Sexp::List(value));
        }
        // What belongs to a symbol, and what is only on the board.
        let at = new.iter().rposition(|item| head(item) == "property").map_or(new.len(), |at| at + 1);
        match symbol {
            Some(symbol) => {
                new.insert(at, list("path", [Sexp::String(format!("/{}", symbol.uuid))]));
                let known = ["Reference", "Value", "Footprint"];
                let fields = symbol.properties.iter().filter(|field| !known.contains(&field.name.as_str()));
                new.splice(at..at, fields.map(|field| {
                    let [name, text] = [&field.name, &field.value].map(|text| Sexp::String(text.clone()));
                    let place = list("at", [value_of(0.0), value_of(0.0), value_of(0.0)]);
                    let layer = list("layer", [Sexp::String(if bottom { "B.Fab" } else { "F.Fab" }.into())]);
                    list("property", [name, text, place, layer, list("hide", [word("yes")])])
                }).collect::<Vec<_>>());
                if let (true, Some(Sexp::List(attr))) = (unfitted, &mut attr)
                    && !attr.iter().any(|item| matches!(item, Sexp::Symbol(item) if item == "dnp"))
                {
                    attr.push(word("dnp"));
                }
                new.extend(attr);
            }
            None => {
                let kind = attr.as_ref().and_then(|attr| match attr {
                    Sexp::List(attr) => string(attr, 1).filter(|kind| ["smd", "through_hole"].contains(kind)),
                    _ => None,
                });
                let only = ["board_only", "exclude_from_pos_files", "exclude_from_bom"];
                new.push(list("attr", kind.into_iter().chain(only).map(word)));
            }
        }
        new.extend(drawing);
        for model in &part.models {
            let path = self.model(&model.path);
            new.push(cw_pcb::write::model(&cw_pcb::Model { path, ..model.clone() }));
        }
        new
    }

    /// The libraries and the tables that name them.
    fn files(self) -> Vec<(String, Content)> {
        let mut files = Vec::new();
        let mut symbols = Vec::new();
        if !self.symbols.is_empty() {
            let file = format!("library/symbols/{}.kicad_sym", self.name);
            symbols.push((self.name.clone(), file.clone()));
            files.push((file, Content::Text(write_library(&self.symbols))));
        }
        let mut folders = BTreeSet::new();
        for ((library, name), entry) in self.footprints {
            let Some(entry) = entry else { continue };
            let folder = format!("library/footprints/{library}.pretty");
            files.push((format!("{folder}/{name}.kicad_mod"), Content::Text(sexpr::write(&[Sexp::List(entry)]))));
            folders.insert((library, folder));
        }
        files.extend(self.models.into_iter().map(|(name, from)| (format!("library/models/{name}"), Content::Copy(from))));
        // Without libraries of its own a table is empty, but in place of one
        // that was there before.
        files.push(("sym-lib-table".into(), Content::Text(table("sym_lib_table", &symbols))));
        files.push(("fp-lib-table".into(), Content::Text(table("fp_lib_table", &folders.into_iter().collect::<Vec<_>>()))));
        files
    }
}

fn table(head: &str, libraries: &[(String, String)]) -> String {
    let text = |name: &str, value: &str| list(name, [Sexp::String(value.into())]);
    let row = |(name, file): &(String, String)| {
        let uri = format!("${{KIPRJMOD}}/{file}");
        list("lib", [text("name", name), text("type", "KiCad"), text("uri", &uri), text("options", ""), text("descr", "")])
    };
    let version = list("version", [value_of(7.0)]);
    sexpr::write(&[list(head, std::iter::once(version).chain(libraries.iter().map(row)))])
}

fn entry(text: &str) -> Option<Vec<Sexp>> {
    match sexpr::parse(text).ok()?.into_iter().next()? {
        Sexp::List(items) => Some(items),
        _ => None,
    }
}

fn word(text: &str) -> Sexp {
    Sexp::Symbol(text.into())
}

fn value_of(value: f64) -> Sexp {
    Sexp::Number(Number { value, unit: None, text: crate::edit::number(value) })
}

fn list(head: &str, rest: impl IntoIterator<Item = Sexp>) -> Sexp {
    Sexp::List(std::iter::once(word(head)).chain(rest).collect())
}

/// What is in a library's footprint as it lies on the board, its pads on the
/// nets of the part.
fn drawn(entry: &[Sexp], part: &Footprint, nets: &[Net], bottom: bool) -> Vec<Sexp> {
    let kept = entry.iter().skip(2).filter(|item| {
        !matches!(item, Sexp::List(item) if matches!(string(item, 0), Some("version" | "generator" | "generator_version" | "embedded_fonts" | "at")))
    });
    let mut drawn: Vec<Sexp> = kept.filter(|item| matches!(item, Sexp::List(_))).map(|item| placed(item, part.rotation, bottom)).collect();
    for item in &mut drawn {
        let Sexp::List(item) = item else { continue };
        match string(item, 0) {
            Some("pad") => {
                let number = string(item, 1).unwrap_or_default().to_string();
                if let Some(pad) = part.pads.iter().find(|pad| pad.number == number && pad.net != 0) {
                    let name = nets.iter().find(|net| net.index == pad.net).map_or("", |net| net.name.as_str());
                    item.push(list("net", [value_of(pad.net as f64), Sexp::String(name.into())]));
                }
            }
            // The areas in a footprint are where they are on the board.
            Some("zone") => {
                let Some(polygon) = item.iter_mut().find_map(|inner| match inner {
                    Sexp::List(inner) if string(inner, 0) == Some("polygon") => Some(inner),
                    _ => None,
                }) else {
                    continue;
                };
                let corners: Vec<Sexp> = lists(polygon, "pts")
                    .flat_map(|points| lists(points, "xy"))
                    .filter_map(|point| {
                        let [x, y] = cw_pcb::rotated([number(point, 1)?, number(point, 2)?], part.rotation);
                        Some(list("xy", [value_of(part.at[0] + x), value_of(part.at[1] + y)]))
                    })
                    .collect();
                *polygon = vec![word("polygon"), list("pts", corners)];
            }
            _ => {}
        }
    }
    drawn
}

/// Whether the pads that are drawn are those the part has.
fn agree(drawn: &[Sexp], part: &Footprint) -> bool {
    let pads: Vec<(String, [f64; 2])> = lists(drawn, "pad")
        .filter_map(|pad| {
            let at = lists(pad, "at").next()?;
            Some((string(pad, 1)?.to_string(), [number(at, 1)?, number(at, 2)?]))
        })
        .collect();
    part.pads.iter().all(|pad| {
        pads.iter().any(|(number, at)| {
            *number == pad.number && (0..2).all(|axis| (at[axis] - pad.at[axis]).abs() < 1e-3)
        })
    })
}

/// What a class of nets asks for, as far as something does.
#[derive(Default)]
struct Class {
    width: Option<f64>,
    clearance: Option<f64>,
    pair: Option<[f64; 2]>,
    nets: Vec<usize>,
}

impl Class {
    /// Takes in what another net of it asks for, unless the two differ.
    fn take(&mut self, asks: &Class) -> bool {
        fn agree<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            a.is_none() || b.is_none() || a == b
        }
        let alike = agree(&self.width, &asks.width)
            && agree(&self.pair, &asks.pair)
            && (self.nets.is_empty() || self.clearance == asks.clearance);
        if alike {
            self.width = self.width.or(asks.width);
            self.pair = self.pair.or(asks.pair);
            self.clearance = asks.clearance;
        }
        alike
    }
}

/// The design rules in KiCad's own language: those that the project brings
/// along, after those for the areas of the code. The later one counts.
fn design_rules(board: Option<&Board>, carried: Option<&str>) -> Option<String> {
    let said = carried.unwrap_or_default();
    let areas = board.into_iter().flat_map(|board| &board.areas);
    let rules: String = areas
        .filter_map(|area| Some((area.name.replace(['"', '\'', '\\'], "_"), area.clearance?)))
        .filter(|(name, _)| !said.contains(&format!("\"area {name}\"")))
        .map(|(name, least)| {
            // Without the first test a plane that reaches into it keeps the
            // distance everywhere.
            let on = format!("A.Type != 'Zone' && A.intersectsArea('{name}')");
            let least = crate::edit::number(least);
            format!("(rule \"area {name}\"\n    (condition \"{on}\")\n    (constraint clearance (min {least}mm)))\n")
        })
        .collect();
    if rules.is_empty() {
        return carried.map(str::to_string);
    }
    // The version has to come first.
    let version = said.find("(version").and_then(|at| Some(at + said[at..].find(')')? + 1));
    let (head, rest) = said.split_at(version.unwrap_or(0));
    let head = if head.is_empty() { "(version 1)" } else { head };
    Some(format!("{head}\n{rules}{}", rest.trim_start_matches('\n')))
}

/// The name that KiCad gives the net of each pin.
pub(crate) fn net_names(lowered: &Lowered, name: &str) -> HashMap<(String, String), String> {
    let mut sheet = export::sheet(lowered, name);
    fed(&mut sheet);
    let netlist = cw_netlist::resolve(&sheet.document, &sheet.lib_symbols);
    kicad_nets(&sheet, &netlist)
}

/// The `.kicad_pro`: the root sheet, and the design rules by classes of nets.
fn settings(name: &str, sheet: &SchematicFile, board: Option<&Board>, lowered: &Lowered) -> Value {
    let routing = &lowered.routing;
    let plan = &routing.asked;
    let rules = &plan.rules;
    let round = |v: f64| (v * 1e4).round() / 1e4;
    let named = |net: usize| {
        routing.classes.iter().find(|class| class.0 == net && class.1 != "Default").map(|class| class.1.as_str())
    };
    let own = |net: usize| routing.spacing.iter().find(|own| own.0 == net).map(|own| round(own.1));
    // The width of most routes is that of the default class.
    let mut widths: BTreeMap<i64, usize> = BTreeMap::new();
    for order in plan.orders.iter().filter(|order| named(order.net).is_none()) {
        *widths.entry((order.width * 1e4).round() as i64).or_default() += 1;
    }
    let least = if routing.width > 0.0 { routing.width } else { 0.2 };
    let usual = widths.iter().max_by_key(|width| width.1).map_or(least, |width| *width.0 as f64 / 1e4);
    let class = |name: &str, width: f64, clearance: f64, pair: [f64; 2], priority: i64| {
        json!({
            "name": name,
            "priority": priority,
            "clearance": round(clearance),
            "track_width": round(width),
            "via_diameter": round(rules.via_size),
            "via_drill": round(rules.via_drill),
            "diff_pair_width": round(pair[0]),
            "diff_pair_gap": round(pair[1]),
            "diff_pair_via_gap": 0.25,
            "microvia_diameter": 0.3,
            "microvia_drill": 0.1,
            "wire_width": 6,
            "bus_width": 12,
            "line_style": 0,
            "pcb_color": "rgba(0, 0, 0, 0.000)",
            "schematic_color": "rgba(0, 0, 0, 0.000)",
        })
    };
    let mut classes = vec![class("Default", usual, rules.clearance, [usual, 0.25], 2_147_483_647)];
    let mut patterns: Vec<Value> = Vec::new();
    let net = |index: usize| board.map(|board| board.net_name(index)).unwrap_or_default().to_string();
    let size = crate::edit::number;
    let mut others: BTreeMap<String, Class> = BTreeMap::new();
    let mut put = |net: usize, usual: String, asks: Class| {
        let name = named(net).map_or(usual, str::to_string);
        let there = others.entry(name.clone()).or_default();
        if there.take(&asks) {
            return there.nets.push(net);
        }
        // The nets of one class that are not alike get another.
        let own = [asks.width.map(|width| format!("{} mm", size(width))), asks.clearance.map(|least| format!("{} mm apart", size(least)))];
        let name = format!("{name}, {}", own.into_iter().flatten().collect::<Vec<_>>().join(", "));
        let there = others.entry(name).or_default();
        there.take(&asks);
        there.nets.push(net);
    };
    for order in &plan.orders {
        let (width, clearance) = (round(order.width), own(order.net));
        if width == round(usual) && clearance.is_none() && named(order.net).is_none() {
            continue;
        }
        let apart = clearance.map(|least| format!(", {} mm apart", size(least))).unwrap_or_default();
        put(order.net, format!("{} mm{apart}", size(width)), Class { width: Some(width), clearance, ..Class::default() });
    }
    for pair in &plan.pairs {
        let (width, gap) = (round(pair.width), round(pair.gap));
        for net in pair.nets {
            let clearance = own(net);
            let name = format!("Pair {} mm, {} mm apart", size(width), size(gap));
            let from = clearance.map(|least| format!(", {} mm from others", size(least))).unwrap_or_default();
            let name = format!("{name}{from}");
            put(net, name, Class { pair: Some([width, gap]), clearance, ..Class::default() });
        }
    }
    for (priority, (name, asks)) in others.into_iter().enumerate() {
        patterns.extend(asks.nets.iter().map(|index| json!({ "netclass": name, "pattern": net(*index) })));
        let width = asks.width.or(asks.pair.map(|pair| pair[0])).unwrap_or(usual);
        let clearance = asks.clearance.unwrap_or(rules.clearance);
        classes.push(class(&name, width, clearance, asks.pair.unwrap_or([width, 0.25]), priority as i64));
    }
    let least = |all: Vec<f64>, usual: f64| round(all.into_iter().fold(usual, f64::min));
    let vias = || board.into_iter().flat_map(|board| &board.vias);
    let tracks = board.into_iter().flat_map(|board| &board.segments).map(|track| track.width).collect();
    json!({
        "meta": { "filename": format!("{name}.kicad_pro"), "version": 3 },
        "sheets": [[sheet.document.uuid.to_string(), "Root"]],
        "board": { "design_settings": {
            "rules": {
                "min_clearance": 0.0,
                "min_hole_clearance": round(rules.clearance),
                "min_track_width": least(tracks, rules.least_width),
                "min_via_diameter": least(vias().map(|via| via.size).collect(), rules.via_size),
                "min_through_hole_diameter": least(vias().map(|via| via.drill).collect(), rules.via_drill),
                "min_via_annular_width": least(vias().map(|via| (via.size - via.drill) / 2.0).collect(), 0.1),
                "min_copper_edge_clearance": cw_pcb::EDGE,
            },
        }},
        "net_settings": {
            "classes": classes,
            "meta": { "version": 4 },
            "netclass_patterns": patterns,
        },
        "libraries": { "pinned_footprint_libs": [], "pinned_symbol_libs": [] },
        "schematic": { "legacy_lib_dir": "", "legacy_lib_list": [] },
        "text_variables": {},
    })
}
