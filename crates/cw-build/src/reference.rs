//! Rules for the linter out of a design that is known to be good, such as a
//! maker's reference design: code, or a KiCad project.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use cw_core::geometry::{Degrees, Millimetres, Placement, Point};
use cw_core::schematic::{Item, Label, LabelKind, Property, Schematic, SymbolInstance};
use cw_doc::learn::{Finding, learn as learn_from};
use cw_kicad::sch::{LibPin, LibSymbol, PinType, read_schematic};
use cw_kicad::sexpr::{self, Sexp};
use cw_netlist::{Net, Netlist, PinRef};

use crate::{Design, find};

/// The most sheets of a project that are read.
const SHEETS: usize = 100;

#[derive(Debug, Default)]
pub struct Learnt {
    pub findings: Vec<Finding>,
    /// The sheets that could not be read, and why.
    pub unread: Vec<String>,
}

/// What the chips of the design in `path` have at their pins, or only the
/// chip `part`. KiCad itself reads its projects, of any version and over all
/// sheets, where it is installed. Without it each sheet is read by itself, and
/// what a pin has on another one is not seen.
pub fn learn(path: &Path, part: Option<&str>) -> Result<Learnt, String> {
    let extension = path.extension().and_then(|extension| extension.to_str()).unwrap_or_default();
    let source = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut learnt = match extension {
        "kicad_sch" => kicad(path, part, &source)?,
        "kicad_pro" => kicad(&path.with_extension("kicad_sch"), part, &source)?,
        "ecl" => code(path, part, &source)?,
        "pdf" => return Err("a PDF has no circuit to follow: read it with `rule extract`".into()),
        _ if path.is_dir() => match cw_kicad::project::find(path) {
            Ok(project) => return learn(&project, part),
            Err(_) => {
                let entry = find::entry(path);
                let entry = entry.ok_or_else(|| format!("there is no design in {}", path.display()))?;
                code(&entry, part, &source)?
            }
        },
        _ => return Err(format!("{} is no KiCad project or sheet and no .ecl file", path.display())),
    };
    if learnt.findings.is_empty() && learnt.unread.is_empty() {
        return Err(match part {
            Some(part) => format!("the design has no chip `{part}` with parts at its pins"),
            None => "the design has no chip with parts at its pins".into(),
        });
    }
    // The same circuit may be on several sheets.
    let mut findings: Vec<Finding> = Vec::new();
    for finding in learnt.findings.drain(..) {
        if !findings.contains(&finding) {
            findings.push(finding);
        }
    }
    learnt.findings = findings;
    Ok(learnt)
}

fn code(path: &Path, part: Option<&str>, source: &str) -> Result<Learnt, String> {
    let design = Design::open_unrouted(path);
    let lowered = design.lowered.ok_or("the design has errors: `check` tells which")?;
    let (sheet, netlist) = (&lowered.schematic, &lowered.netlist);
    let findings = learn_from(sheet, &lowered.library, netlist, part, source);
    Ok(Learnt { findings, unread: Vec::new() })
}

/// A KiCad design, by its first sheet.
fn kicad(root: &Path, part: Option<&str>, source: &str) -> Result<Learnt, String> {
    match netlist(root) {
        Ok(text) => {
            let design = of_netlist(&text).ok_or("KiCad's netlist is not as expected")?;
            let (sheet, library, nets) = &design;
            Ok(Learnt { findings: learn_from(sheet, library, nets, part, source), unread: Vec::new() })
        }
        // KiCad may be missing, or have a fault of its own.
        Err(why) => sheets(root, part, source).map_err(|error| format!("{error} ({why})")),
    }
}

/// Copies the sheets in a folder, and in those within it, to another.
pub(crate) fn copy_sheets(from: &Path, to: &Path, depth: usize, left: &mut usize) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)?.flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        let sheet = path.extension().is_some_and(|extension| extension == "kicad_sch");
        // Not through links, which may lead anywhere.
        let kind = entry.file_type()?;
        if kind.is_file() && sheet && *left > 0 {
            *left -= 1;
            std::fs::copy(&path, to.join(&name))?;
        } else if kind.is_dir() && depth > 0 && !name.to_string_lossy().starts_with('.') {
            copy_sheets(&path, &to.join(&name), depth - 1, left)?;
        }
    }
    Ok(())
}

/// The netlist that KiCad makes of a design. It works on a copy: KiCad
/// writes to the folder of a project even when it only reads that.
fn netlist(root: &Path) -> Result<String, String> {
    let name = root.file_name().ok_or("this is no file")?;
    let folder = root.parent().unwrap_or(Path::new("."));
    let copy = std::env::temp_dir().join(format!("cw-reference-{}", uuid::Uuid::new_v4()));
    let text = copy_sheets(folder, &copy, 3, &mut SHEETS.clone())
        .map_err(|error| error.to_string())
        .and_then(|()| export(&copy.join(name), &copy.join("design.net")));
    let _ = std::fs::remove_dir_all(&copy);
    text
}

pub(crate) fn export(root: &Path, out: &Path) -> Result<String, String> {
    let done = Command::new("kicad-cli")
        .args(["sch", "export", "netlist", "--output"])
        .arg(out)
        .arg(root)
        .output()
        .map_err(|_| "with KiCad 10 installed, older files can be read too".to_string())?;
    let text = std::fs::read_to_string(out);
    let said = String::from_utf8_lossy(&done.stderr);
    text.map_err(|_| format!("KiCad cannot read it: {}", said.lines().last().unwrap_or("no reason given")))
}

fn children<'a>(node: &'a Sexp, name: &'a str) -> impl Iterator<Item = &'a Sexp> {
    let items = if let Sexp::List(items) = node { items.as_slice() } else { &[] };
    items.iter().filter(move |item| {
        matches!(item, Sexp::List(list) if matches!(list.first(), Some(Sexp::Symbol(head)) if head == name))
    })
}

fn text<'a>(node: &'a Sexp, name: &'a str) -> Option<&'a str> {
    match children(node, name).next()? {
        Sexp::List(list) => match list.get(1)? {
            Sexp::String(text) | Sexp::Symbol(text) => Some(text),
            _ => None,
        },
        _ => None,
    }
}

/// The parts and nets of KiCad's netlist as a schematic without places.
fn of_netlist(netlist: &str) -> Option<(Schematic, Vec<LibSymbol>, Netlist)> {
    let parsed = sexpr::parse(netlist).ok()?;
    let export = parsed.first()?;
    let nowhere = Point { x: Millimetres(0.0), y: Millimetres(0.0) };
    let place = Placement { position: nowhere, rotation: Degrees(0.0), mirror: None };
    let field = |name: &str, value: &str| Property {
        name: name.into(),
        value: value.into(),
        hidden: false,
    };
    let mut sheet = Schematic::new("netlist");
    let mut library: HashMap<String, LibSymbol> = HashMap::new();
    let mut parts: HashMap<&str, (uuid::Uuid, String)> = HashMap::new();
    for part in children(children(export, "components").next()?, "comp") {
        let Some(reference) = text(part, "ref") else { continue };
        let origin = children(part, "libsource").next();
        let of = |name| origin.and_then(|origin| text(origin, name)).unwrap_or_default();
        let id = format!("{}:{}", of("lib"), of("part"));
        let mut symbol = SymbolInstance::new(&id, place);
        symbol.dnp = children(part, "property").any(|property| text(property, "name") == Some("dnp"));
        symbol.properties = vec![
            field("Reference", reference),
            field("Value", text(part, "value").unwrap_or_default()),
        ];
        parts.insert(reference, (symbol.uuid, id.clone()));
        library.entry(id.clone()).or_insert_with(|| LibSymbol {
            lib_id: id,
            power: None,
            graphics: Vec::new(),
            pins: Vec::new(),
            pin_numbers: true,
            pin_names: true,
            pin_name_offset: Millimetres(0.0),
        });
        sheet.items.push(Item::Symbol(symbol));
    }
    let mut nets = Vec::new();
    for net in children(children(export, "nets").next()?, "net") {
        let name = text(net, "name").unwrap_or_default();
        let mut pins = Vec::new();
        for node in children(net, "node") {
            let (Some(reference), Some(number)) = (text(node, "ref"), text(node, "pin")) else { continue };
            let Some((symbol, id)) = parts.get(reference) else { continue };
            let known = &mut library.get_mut(id)?.pins;
            if !known.iter().any(|pin| pin.number == number) {
                // `passive+no_connect` for a pin with a cross.
                let kind = text(node, "pintype").and_then(|kind| kind.split('+').next());
                // KiCad 10 puts the number behind the name: `SCL_6`.
                let name = text(node, "pinfunction").unwrap_or_default();
                let plain = name.strip_suffix(number).and_then(|name| name.strip_suffix('_'));
                known.push(LibPin {
                    number: number.into(),
                    name: plain.unwrap_or(name).into(),
                    pin_type: kind.and_then(PinType::parse).unwrap_or(PinType::Unspecified),
                    at: place,
                    length: Millimetres(0.0),
                    unit: 0,
                    body_style: 0,
                });
            }
            pins.push(PinRef { symbol: *symbol, number: number.into() });
        }
        let mut items = Vec::new();
        // The signs of the supplies are not in it, but their names are.
        let last = name.rsplit('/').next().unwrap_or(name);
        if last.starts_with('+') || ["VCC", "VDD", "VBUS", "VBAT", "VIN"].contains(&last) {
            let label = Label::new(LabelKind::Power, last, nowhere, Degrees(0.0));
            items.push(label.uuid);
            sheet.items.push(Item::Label(label));
        }
        nets.push(Net { items, pins, name: name.into() });
    }
    let netlist = Netlist { symbols: Vec::new(), nets, unconnected: Vec::new() };
    Some((sheet, library.into_values().collect(), netlist))
}

/// A KiCad sheet and those within it.
fn sheets(root: &Path, part: Option<&str>, source: &str) -> Result<Learnt, String> {
    let mut learnt = Learnt::default();
    let mut next: Vec<PathBuf> = vec![root.to_path_buf()];
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    while let Some(path) = next.pop() {
        let known = path.canonicalize().unwrap_or_else(|_| path.clone());
        if seen.len() >= SHEETS || !seen.insert(known) {
            continue;
        }
        let read = std::fs::read_to_string(&path).map_err(|error| error.to_string());
        let file = match read.and_then(|text| read_schematic(&text).map_err(|error| error.to_string())) {
            Ok(file) => file,
            Err(error) => {
                let error = format!("{}: {error}", path.display());
                // Without the first one there is nothing.
                if path == root {
                    return Err(error);
                }
                learnt.unread.push(error);
                continue;
            }
        };
        let folder = path.parent().unwrap_or(Path::new("."));
        next.extend(file.document.items.iter().filter_map(|item| match item {
            Item::Sheet(sheet) => Some(folder.join(&sheet.file)),
            _ => None,
        }));
        let netlist = cw_netlist::resolve(&file.document, &file.lib_symbols);
        learnt.findings.extend(learn_from(&file.document, &file.lib_symbols, &netlist, part, source));
    }
    Ok(learnt)
}
