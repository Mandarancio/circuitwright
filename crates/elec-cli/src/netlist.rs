//! The `netlist`, `nets` and `components` commands.
//!
//! The netlist is the project's one source of truth for connectivity: the
//! JSON document the assistant reads, and the KiCad s-expression document
//! `kicad-cli sch export netlist` writes, so the two can be diffed against
//! KiCad itself. `elec nets` and `elec components` print the same JSON in
//! smaller pieces.

use std::path::Path;

use elec_core::project::Project;
use elec_kicad::sch::{SchematicFile, read_schematic};
use serde_json::{Value, json};

use crate::error::CliError;
use crate::project::{describe, resolve};

/// The output `netlist` writes: `sexpr` for the KiCad document, `json` for
/// the assistant-facing one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Sexpr,
    Json,
}

/// The nets and components of the root sheet of the project `--project`
/// names.
///
/// `sexpr` writes the document `kicad-cli sch export netlist` would produce
/// for the sheet, so a diff against KiCad's own export is a parity check;
/// `json` writes the resolved netlist with one entry per net and per
/// component.
pub fn netlist(cwd: &Path, project: Option<&Path>, format: Format) -> Result<Value, CliError> {
    let (file, opened) = open(cwd, project)?;
    let list = elec_netlist::resolve(&file.document, &file.lib_symbols);
    let nets = nets_json(&file, &list);
    let components = components_json(&file);
    let unconnected = unconnected_json(&file, &list);
    let sexpr = export_sexpr(&file, &list);
    match format {
        Format::Sexpr => Ok(json!({
            "sheet": opened.root_schematic.display().to_string(),
            "sexpr": sexpr,
        })),
        Format::Json => Ok(json!({
            "project": describe(&opened),
            "nets": nets,
            "components": components,
            "unconnected": unconnected,
            "sexpr": sexpr,
        })),
    }
}

/// `elec nets`: the resolved nets as JSON, with their pins.
pub fn nets(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let (file, _) = open(cwd, project)?;
    let list = elec_netlist::resolve(&file.document, &file.lib_symbols);
    Ok(json!({ "nets": nets_json(&file, &list) }))
}

/// `elec components`: the components of the sheet as JSON.
pub fn components(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let (file, _) = open(cwd, project)?;
    Ok(json!({ "components": components_json(&file) }))
}

/// Opens the project `--project` names and reads its root sheet.
fn open(cwd: &Path, project: Option<&Path>) -> Result<(SchematicFile, Project), CliError> {
    let pro = resolve(cwd, project)?;
    let opened = elec_kicad::project::open(&pro)
        .map_err(|error| CliError::new("project_error", error.to_string()))?;
    let sheet = opened.root_schematic.clone();
    let text = std::fs::read_to_string(&sheet).map_err(|error| {
        CliError::new(
            "io_error",
            format!("cannot read {}: {error}", sheet.display()),
        )
    })?;
    let file: SchematicFile = read_schematic(&text)
        .map_err(|error| CliError::new("invalid_schematic", error.to_string()))?;
    Ok((file, opened))
}

/// The resolved nets as JSON: one entry per net, with its name and the
/// `(reference, pin)` pairs it groups. Each unconnected pin becomes its own
/// net, named as KiCad names it, and the nets sort by name.
fn nets_json(file: &SchematicFile, list: &elec_netlist::Netlist) -> Vec<Value> {
    let mut result: Vec<Value> = list
        .nets
        .iter()
        .filter(|net| !net.pins.is_empty())
        .map(|net| {
            json!({
                "name": net.name,
                "pins": net.pins.iter().map(|pin| json!({
                    "reference": reference_of(file, &pin.symbol),
                    "pin": pin.number,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    for pin in &list.unconnected {
        let reference = reference_of(file, &pin.symbol);
        result.push(json!({
            "name": format!("unconnected-({reference}-Pad{})", pin.number),
            "pins": [json!({ "reference": reference, "pin": pin.number })],
        }));
    }
    result.sort_by(|a, b| {
        a["name"]
            .as_str()
            .unwrap_or_default()
            .cmp(b["name"].as_str().unwrap_or_default())
    });
    result
}

/// The unconnected pins as JSON: one entry per pin the resolver reports.
fn unconnected_json(file: &SchematicFile, list: &elec_netlist::Netlist) -> Vec<Value> {
    list.unconnected
        .iter()
        .map(|pin| {
            json!({
                "reference": reference_of(file, &pin.symbol),
                "pin": pin.number,
            })
        })
        .collect()
}

/// The components of the sheet: one entry per symbol instance.
fn components_json(file: &SchematicFile) -> Vec<Value> {
    file.document
        .items
        .iter()
        .filter_map(|item| match item {
            elec_core::schematic::Item::Symbol(symbol) => Some(symbol),
            _ => None,
        })
        .map(|symbol| {
            json!({
                "reference": property(symbol, "Reference").unwrap_or_else(|| symbol.uuid.to_string()),
                "value": property(symbol, "Value").unwrap_or_default(),
                "lib_id": symbol.lib_id,
                "footprint": property(symbol, "Footprint"),
                "dnp": symbol.dnp,
                "on_board": symbol.on_board,
            })
        })
        .collect()
}

/// The `Reference` property of `symbol`, when it carries one.
fn property(symbol: &elec_core::schematic::SymbolInstance, name: &str) -> Option<String> {
    symbol
        .properties
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.value.clone())
}

/// The reference of the symbol `uuid`, falling back to its uuid.
fn reference_of(file: &SchematicFile, symbol: &uuid::Uuid) -> String {
    file.document
        .find(*symbol)
        .and_then(|item| match item {
            elec_core::schematic::ItemRef::Item(elec_core::schematic::Item::Symbol(symbol)) => {
                Some(symbol)
            }
            _ => None,
        })
        .and_then(|symbol| property(symbol, "Reference"))
        .unwrap_or_else(|| symbol.to_string())
}

/// The `kicad-cli sch export netlist` document for `file`, as the CLI would
/// write it: `(export (version "E") (design ...) (nets ...))`.
///
/// The resolver's nets are written as KiCad names them; only nets that carry
/// pins appear, and each pin is a `(node (ref) (pin))` pair. Unconnected pins
/// become nets named `unconnected-(<ref>-Pad<pin>)`, as KiCad names them.
fn export_sexpr(file: &SchematicFile, list: &elec_netlist::Netlist) -> String {
    let mut out = String::new();
    out.push_str("(export\n");
    out.push_str("\t(version \"E\")\n");
    out.push_str("\t(design\n");
    out.push_str("\t\t(source \"elecagent\")\n\t)\n");
    out.push_str("\t(nets\n");
    let mut named: Vec<(String, Vec<(String, String)>)> = list
        .nets
        .iter()
        .filter(|net| !net.pins.is_empty())
        .map(|net| {
            (
                net.name.clone(),
                net.pins
                    .iter()
                    .map(|pin| (reference_of(file, &pin.symbol), pin.number.clone()))
                    .collect(),
            )
        })
        .collect();
    for pin in &list.unconnected {
        let reference = reference_of(file, &pin.symbol);
        named.push((
            format!("unconnected-({reference}-Pad{})", pin.number),
            vec![(reference, pin.number.clone())],
        ));
    }
    named.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, pins) in &named {
        out.push_str("\t\t(net\n");
        out.push_str(&format!("\t\t\t(name \"{name}\")\n"));
        for (reference, number) in pins {
            out.push_str("\t\t\t(node\n");
            out.push_str(&format!(
                "\t\t\t\t(ref \"{reference}\")\n\t\t\t\t(pin \"{number}\")\n"
            ));
            out.push_str("\t\t\t)\n");
        }
        out.push_str("\t\t)\n");
    }
    out.push_str("\t)\n");
    out.push_str(")\n");
    out
}
