//! The files other tools take: KiCad's, a netlist, a list of parts, Gerbers
//! and a 3D model.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cw_core::geometry::Degrees;
use cw_core::schematic::{Item, LabelKind, Property, SymbolInstance, SymbolInstanceRef, is_ground};
use cw_doc::Lowered;
use cw_kicad::sch::{KICAD10_VERSION, LibSymbol, PinType, SchematicFile, write_schematic};
use cw_netlist::Netlist;
use cw_pcb::Board;

/// What to make besides the files that need no KiCad.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Extras {
    pub gerbers: bool,
    pub glb: bool,
}

/// Writes the files of a design to `dir`, each called `name`. Returns their
/// paths.
pub fn build(
    lowered: &Lowered,
    dir: &Path,
    name: &str,
    extras: Extras,
) -> Result<Vec<PathBuf>, String> {
    if lowered.board.is_none() && (extras.gerbers || extras.glb) {
        return Err("The code has no board to make Gerbers or a 3D model of".into());
    }
    let sheet = sheet(lowered, name);
    let netlist = cw_netlist::resolve(&sheet.document, &sheet.lib_symbols);
    let mut texts = vec![
        ("kicad_sch", write_schematic(&sheet)),
        ("net", netlist_text(&sheet, &netlist)),
        ("csv", parts_list(&sheet)),
    ];
    if let Some(board) = &lowered.board {
        texts.insert(1, ("kicad_pcb", board_text(board)));
    }
    std::fs::create_dir_all(dir)
        .map_err(|error| format!("Cannot create {}: {error}", dir.display()))?;
    let mut files = Vec::new();
    for (extension, text) in texts {
        let path = dir.join(format!("{name}.{extension}"));
        write(&path, text.as_bytes())?;
        files.push(path);
    }
    for fpga in &lowered.fpgas {
        if let Some((format, text)) = cw_doc::fpga::constraints(lowered, fpga) {
            let path = dir.join(format!("{}.{}", fpga.reference, format.extension()));
            write(&path, text.as_bytes())?;
            files.push(path);
            let clocks = cw_doc::fpga::clocks(fpga);
            if format.clocks_apart() && !clocks.is_empty() {
                let path = dir.join(format!("{}.sdc", fpga.reference));
                write(&path, clocks.as_bytes())?;
                files.push(path);
            }
        }
    }
    let Some(board) = &lowered.board else { return Ok(files) };
    if extras.gerbers {
        files.extend(gerbers(&cw_pcb::write_board(board), &dir.join("gerbers"))?);
    }
    if extras.glb {
        let path = dir.join(format!("{name}.glb"));
        write(&path, &glb(board, &std::env::temp_dir())?)?;
        files.push(path);
    }
    Ok(files)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    std::fs::write(path, bytes).map_err(|error| format!("Cannot write {}: {error}", path.display()))
}

/// What the ids of the symbols that hold a supply's voltage begin with.
const SUPPLY: &str = "elec-seed:power:";
pub(crate) const FLAG: &str = "elec-seed:PWR_FLAG";
/// The property of a power flag that names the net whose voltage it has.
pub(crate) const SUPPLIES: &str = "Supply";

/// The power symbol `id`, drawn as KiCad's `GND` or `VCC`.
fn supply_symbol(id: &str, ground: bool, library: &[LibSymbol]) -> LibSymbol {
    let like = if ground { "elec-seed:GND" } else { "elec-seed:VCC" };
    let like = library.iter().find(|symbol| symbol.lib_id == like);
    LibSymbol { lib_id: id.into(), ..like.expect("a symbol the program brings along").clone() }
}

/// The nets that an output of a part feeds, by name.
fn driven(lowered: &Lowered) -> BTreeSet<String> {
    let netlist = cw_netlist::resolve(&lowered.schematic, &lowered.library);
    let part = |id| {
        let mut items = lowered.schematic.items.iter();
        items.find_map(|item| match item {
            Item::Symbol(symbol) if symbol.uuid == id => Some(symbol),
            _ => None,
        })
    };
    let feeds = |pin: &cw_netlist::PinRef| {
        let Some(part) = part(pin.symbol).filter(|part| !part.lib_id.starts_with(SUPPLY)) else { return false };
        let lib = lowered.library.iter().find(|lib| lib.lib_id == part.lib_id);
        let pin = lib.and_then(|lib| lib.pins.iter().find(|other| other.number == pin.number));
        pin.is_some_and(|pin| pin.pin_type == PinType::PowerOut)
    };
    netlist.nets.iter().filter(|net| net.pins.iter().any(feeds)).map(|net| net.name.clone()).collect()
}

/// The schematic of a design as the root sheet of the KiCad project `name`.
///
/// A supply is two things there: the label that names its net, which is
/// written as a power symbol, and the symbol that holds its voltage. The
/// second becomes a power flag, which tells KiCad's rules that the net is fed.
/// Where a part feeds the net, as a regulator does, KiCad would take the flag
/// for a second output: there it is one more power symbol.
pub fn sheet(lowered: &Lowered, name: &str) -> SchematicFile {
    let mut document = lowered.schematic.clone();
    document.version = KICAD10_VERSION;
    let path = format!("/{}", document.uuid);
    let mut lib_symbols = lowered.library.clone();
    let driven = driven(lowered);
    let mut flags = 0;
    let mut used = BTreeSet::new();
    for item in &mut document.items {
        let Item::Symbol(symbol) = item else { continue };
        if symbol.lib_id.starts_with(SUPPLY) {
            let net = property(symbol, "Value").unwrap_or_default().to_string();
            let id = format!("power:{net}");
            if used.insert(id.clone()) {
                lib_symbols.push(supply_symbol(&id, is_ground(&net), &lowered.library));
            }
            flags += 1;
            let hidden = |name: &str, value: String| Property {
                name: name.into(),
                value,
                hidden: true,
            };
            let (mark, value, lib_id) = match driven.contains(&net) {
                true => ("#SUP", net.as_str(), id.as_str()),
                false => ("#FLG", "PWR_FLAG", FLAG),
            };
            let named = [hidden("Reference", format!("{mark}{flags:02}")), hidden("Value", value.into())];
            symbol.lib_id = lib_id.into();
            symbol.properties.retain(|property| property.name == "Voltage");
            symbol.properties.splice(0..0, named);
            // For who reads it again: whose voltage it is.
            symbol.properties.push(hidden(SUPPLIES, net));
            // Beside the supply's own symbol, not over it.
            symbol.at.rotation = Degrees(90.0);
        }
        used.insert(symbol.lib_id.clone());
        // The usual footprint and one named in short are known in full to the
        // board alone.
        let reference = property(symbol, "Reference").unwrap_or_default();
        let on_board = lowered.board.iter().flat_map(|board| &board.footprints);
        let footprint = on_board.into_iter().find(|footprint| footprint.reference == reference);
        let id = footprint.map(|footprint| &footprint.library_id);
        if let Some(id) = id.filter(|id| cw_pcb::library::footprint(id).is_ok()).cloned() {
            match symbol.properties.iter_mut().find(|property| property.name == "Footprint") {
                Some(property) => property.value = id,
                None => symbol.properties.push(Property {
                    name: "Footprint".into(),
                    value: id,
                    hidden: true,
                }),
            }
        }
        // KiCad reads the reference from here, by the sheet's path.
        symbol.instances = vec![SymbolInstanceRef {
            project: name.into(),
            path: path.clone(),
            reference: property(symbol, "Reference").unwrap_or_default().into(),
            unit: symbol.unit,
        }];
    }
    // Nets that are drawn as supplies, though the code has none for them.
    for item in &document.items {
        let Item::Label(label) = item else { continue };
        let id = format!("power:{}", label.text);
        if label.kind == LabelKind::Power && !used.contains(&id) {
            lib_symbols.push(supply_symbol(&id, is_ground(&label.text), &lowered.library));
            used.insert(id);
        }
    }
    lib_symbols.retain(|symbol| used.contains(&symbol.lib_id));
    SchematicFile { document, lib_symbols, power_references: Vec::new() }
}

/// The board for KiCad, with the outline the views show around it: the code
/// states none, and KiCad cannot do much without one.
pub fn board_text(board: &Board) -> String {
    match cw_pcb::body(board) {
        Some((min, max)) => cw_pcb::write_board_outlined(board, min, max),
        None => cw_pcb::write_board(board),
    }
}

/// Plots a `.kicad_pcb`, given as its text, to `dir`: the Gerbers and the
/// drill file that a maker asks for.
pub fn gerbers(board: &str, dir: &Path) -> Result<Vec<PathBuf>, String> {
    cw_kicad::gerber::export_gerbers(board, dir).map_err(|error| error.to_string())
}

/// The 3D model of a board, with `scratch` for temporary files.
pub fn glb(board: &Board, scratch: &Path) -> Result<Vec<u8>, String> {
    if cw_pcb::body(board).is_none() {
        return Err("The board has no parts placed yet.".into());
    }
    // A directory of its own: KiCad leaves files next to a board it reads.
    let dir = scratch.join(format!("circuitwright-3d-{}", uuid::Uuid::new_v4()));
    let path = dir.join("board.kicad_pcb");
    let glb = std::fs::create_dir(&dir)
        .and_then(|()| std::fs::write(&path, board_text(board)))
        .map_err(|error| format!("cannot write the board: {error}"))
        .and_then(|()| cw_kicad::glb::export_glb(&path).map_err(|error| error.to_string()));
    let _ = std::fs::remove_dir_all(&dir);
    glb
}

pub(crate) fn symbols(sheet: &SchematicFile) -> impl Iterator<Item = &SymbolInstance> {
    sheet.document.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    })
}

/// A property of a symbol, when it has one.
pub fn property<'a>(symbol: &'a SymbolInstance, name: &str) -> Option<&'a str> {
    symbol.properties.iter().find(|property| property.name == name).map(|p| p.value.as_str())
}

/// What KiCad calls a pin in the name it makes for a net: by the pin's name,
/// if it has one, and by its number where that is not enough.
fn pin_label(sheet: &SchematicFile, part: &str, number: &str) -> String {
    let symbol = symbols(sheet).find(|symbol| property(symbol, "Reference") == Some(part));
    let lib = symbol.and_then(|s| sheet.lib_symbols.iter().find(|lib| lib.lib_id == s.lib_id));
    let pins = lib.map_or(&[][..], |lib| lib.pins.as_slice());
    let name = pins.iter().find(|pin| pin.number == number).map_or("", |pin| pin.name.as_str());
    let alike = pins.iter().filter(|pin| pin.name == name).count();
    // A slash is for the path of a sheet.
    match name.replace('/', "{slash}").as_str() {
        "" | "~" => format!("{part}-Pad{number}"),
        name if name == number => format!("{part}-Pad{number}"),
        name if alike > 1 => format!("{part}-{name}-Pad{number}"),
        name => format!("{part}-{name}"),
    }
}

/// Every net with its pins, by reference and number, by name. A net nobody
/// named and a pin on no net are called as KiCad calls them. What is no part,
/// such as a supply's symbol, is left out, as KiCad does.
pub fn nets(sheet: &SchematicFile, netlist: &Netlist) -> Vec<(String, Vec<(String, String)>)> {
    let reference = |id: uuid::Uuid| {
        let symbol = symbols(sheet).find(|symbol| symbol.uuid == id);
        let reference = symbol.and_then(|symbol| property(symbol, "Reference"));
        reference.map_or_else(|| id.to_string(), String::from)
    };
    let connected = netlist.nets.iter().filter_map(|net| {
        let mut pins: Vec<(String, String)> =
            net.pins.iter().map(|pin| (reference(pin.symbol), pin.number.clone())).collect();
        pins.retain(|pin| !pin.0.starts_with('#'));
        pins.sort();
        // Of a net without a name, which goes by an id.
        let made = pins.iter().map(|(part, number)| pin_label(sheet, part, number));
        let made = made.min_by_key(|label| (label.contains("-Pad"), label.clone()))?;
        let name = match uuid::Uuid::try_parse(&net.name) {
            Ok(_) => format!("Net-({made})"),
            Err(_) => net.name.clone(),
        };
        Some((name, pins))
    });
    let alone = netlist.unconnected.iter().filter_map(|pin| {
        let (part, number) = (reference(pin.symbol), pin.number.clone());
        let mut label = pin_label(sheet, &part, &number);
        if !label.contains("-Pad") {
            label += &format!("-Pad{number}");
        }
        let is_part = !part.starts_with('#');
        is_part.then(|| (format!("unconnected-({label})"), vec![(part, number)]))
    });
    let mut nets: Vec<_> = connected.chain(alone).collect();
    nets.sort();
    nets
}

/// The document `kicad-cli sch export netlist` would write.
pub fn netlist_text(sheet: &SchematicFile, netlist: &Netlist) -> String {
    let mut out = String::from(
        "(export\n\t(version \"E\")\n\t(design\n\t\t(source \"circuitwright\")\n\t)\n\t(nets\n",
    );
    for (name, pins) in nets(sheet, netlist) {
        out += &format!("\t\t(net\n\t\t\t(name \"{name}\")\n");
        for (part, number) in pins {
            out += &format!(
                "\t\t\t(node\n\t\t\t\t(ref \"{part}\")\n\t\t\t\t(pin \"{number}\")\n\t\t\t)\n"
            );
        }
        out += "\t\t)\n";
    }
    out + "\t)\n)\n"
}

/// The parts to buy, as a table: those of one value and footprint together.
pub fn parts_list(sheet: &SchematicFile) -> String {
    let mut lines: Vec<([&str; 2], Vec<&str>)> = Vec::new();
    for symbol in symbols(sheet) {
        let of = |name| property(symbol, name).unwrap_or_default();
        let (reference, kind) = (of("Reference"), [of("Value"), of("Footprint")]);
        if reference.starts_with('#') || symbol.dnp {
            continue;
        }
        match lines.iter_mut().find(|line| line.0 == kind) {
            Some(line) => line.1.push(reference),
            None => lines.push((kind, vec![reference])),
        }
    }
    let mut out = String::from("References,Quantity,Value,Footprint\n");
    for ([value, footprint], references) in lines {
        let count = references.len().to_string();
        let fields = [&references.join(" "), &count, value, footprint];
        out += &fields.map(field).join(",");
        out.push('\n');
    }
    out
}

/// A field of a table, in quotes where it needs them.
fn field(text: &str) -> String {
    match text.contains([',', '"', '\n']) {
        true => format!("\"{}\"", text.replace('"', "\"\"")),
        false => text.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sheet_names_the_footprints_of_the_board() {
        if !cw_pcb::library::installed() {
            return;
        }
        let code = "VCC = 5V\nR1 = 10k pkg=0603\nR2 = 1k\nVCC -- (R1, R2) -- GND\n\
                    board \"b\" {\n    place R1 at 5, 5\n    place R2 at 15, 5\n}\n";
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = cw_doc::lower_unrouted(&document).unwrap();
        let table = parts_list(&sheet(&lowered, "p"));
        assert!(table.contains("\nR1,1,10k,Resistor_SMD:R_0603_1608Metric\n"), "{table}");
        assert!(table.contains("\nR2,1,1k,Resistor_SMD:R_0805_2012Metric\n"), "{table}");
    }

    #[test]
    fn parts_of_one_kind_are_one_line() {
        let code = "VCC = 5V\nR1, R2 = 10k pkg=\"a,b\"\nR3 = 1k\nVCC -- (R1, R2, R3) -- GND\n";
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = cw_doc::lower_unrouted(&document).unwrap();
        let table = parts_list(&sheet(&lowered, "p"));
        assert!(table.contains("\nR1 R2,2,10k,\"a,b\"\n"), "{table}");
        assert!(table.contains("\nR3,1,1k,"), "{table}");
    }
}
