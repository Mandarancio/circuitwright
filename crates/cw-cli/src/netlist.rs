//! The `netlist`, `nets` and `components` commands.
//!
//! The netlist is the project's one source of truth for connectivity: the
//! JSON document the assistant reads, and the KiCad s-expression document
//! `kicad-cli sch export netlist` writes, so the two can be diffed against
//! KiCad itself. `circuitwright-cli nets` and `circuitwright-cli components` print the same JSON in
//! smaller pieces.

use std::path::{Path, PathBuf};

use cw_build::export;
use cw_kicad::sch::{SchematicFile, read_schematic};
use serde_json::{Value, json};

use crate::code;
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
    let Opened { file, sheet, project } = open(cwd, project)?;
    let list = cw_netlist::resolve(&file.document, &file.lib_symbols);
    let nets = nets_json(&file, &list);
    let components = components_json(&file);
    let unconnected = unconnected_json(&file, &list);
    let sexpr = export::netlist_text(&file, &list);
    match format {
        Format::Sexpr => Ok(json!({
            "sheet": sheet.display().to_string(),
            "sexpr": sexpr,
        })),
        Format::Json => Ok(json!({
            "project": project,
            "nets": nets,
            "components": components,
            "unconnected": unconnected,
            "sexpr": sexpr,
        })),
    }
}

/// `circuitwright-cli nets`: the resolved nets as JSON, with their pins.
pub fn nets(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let Opened { file, .. } = open(cwd, project)?;
    let list = cw_netlist::resolve(&file.document, &file.lib_symbols);
    Ok(json!({ "nets": nets_json(&file, &list) }))
}

/// `circuitwright-cli components`: the components of the sheet as JSON.
pub fn components(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let Opened { file, .. } = open(cwd, project)?;
    Ok(json!({ "components": components_json(&file) }))
}

/// The schematic of a project, whichever kind it is.
struct Opened {
    file: SchematicFile,
    /// The file it is from.
    sheet: PathBuf,
    project: Value,
}

/// Opens the project `--project` names: the root sheet of a KiCad one, or
/// what the code makes where there is only code or a `.ecl` file is named.
fn open(cwd: &Path, project: Option<&Path>) -> Result<Opened, CliError> {
    let named = project.is_some_and(|project| project.extension().is_some_and(|e| e == "ecl"));
    let pro = match resolve(cwd, project) {
        _ if named => return open_code(cwd, project),
        Err(error) => {
            // Neither: the answer is about what was asked for first.
            let either = |code: CliError| if code.code == "no_project" { error } else { code };
            return open_code(cwd, project).map_err(either);
        }
        Ok(pro) => pro,
    };
    let opened = cw_kicad::project::open(&pro)
        .map_err(|error| CliError::new("project_error", error.to_string()))?;
    let sheet = opened.root_schematic.clone();
    let text = std::fs::read_to_string(&sheet).map_err(|error| {
        CliError::new("io_error", format!("cannot read {}: {error}", sheet.display()))
    })?;
    let file: SchematicFile = read_schematic(&text)
        .map_err(|error| CliError::new("invalid_schematic", error.to_string()))?;
    Ok(Opened { file, sheet, project: describe(&opened) })
}

fn open_code(cwd: &Path, project: Option<&Path>) -> Result<Opened, CliError> {
    let entry = code::entry(cwd, project)?;
    let file = code::sheet(&entry)?;
    Ok(Opened { file, project: json!({ "entry": entry }), sheet: entry })
}

/// The resolved nets as JSON: one entry per net, with its name and the
/// `(reference, pin)` pairs it groups. Each unconnected pin becomes its own
/// net, named as KiCad names it, and the nets sort by name.
fn nets_json(file: &SchematicFile, list: &cw_netlist::Netlist) -> Vec<Value> {
    let nets = export::nets(file, list).into_iter().map(|(name, pins)| {
        let pin = |(reference, pin): (String, String)| json!({ "reference": reference, "pin": pin });
        json!({ "name": name, "pins": pins.into_iter().map(pin).collect::<Vec<_>>() })
    });
    nets.collect()
}

/// The unconnected pins as JSON: one entry per pin the resolver reports.
fn unconnected_json(file: &SchematicFile, list: &cw_netlist::Netlist) -> Vec<Value> {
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
            cw_core::schematic::Item::Symbol(symbol) => Some(symbol),
            _ => None,
        })
        // What begins with `#` is no part: supplies and flags.
        .filter(|symbol| export::property(symbol, "Reference").is_none_or(|r| !r.starts_with('#')))
        .map(|symbol| {
            json!({
                "reference": export::property(symbol, "Reference")
                    .map_or_else(|| symbol.uuid.to_string(), String::from),
                "value": export::property(symbol, "Value").unwrap_or_default(),
                "lib_id": symbol.lib_id,
                "footprint": export::property(symbol, "Footprint"),
                "dnp": symbol.dnp,
                "on_board": symbol.on_board,
            })
        })
        .collect()
}

/// The reference of the symbol `uuid`, falling back to its uuid.
fn reference_of(file: &SchematicFile, symbol: &uuid::Uuid) -> String {
    file.document
        .find(*symbol)
        .and_then(|item| match item {
            cw_core::schematic::ItemRef::Item(cw_core::schematic::Item::Symbol(symbol)) => {
                Some(symbol)
            }
            _ => None,
        })
        .and_then(|symbol| export::property(symbol, "Reference"))
        .map_or_else(|| symbol.to_string(), String::from)
}
