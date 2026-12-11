//! The `symbol` commands: finding library symbols by name.
//!
//! KiCad locates symbol libraries through two `sym-lib-table` files: the
//! global one in its configuration directory and the project's own, next to
//! the `.kicad_pro`. The tables are read here and the libraries indexed by
//! `elec_kicad::library`; `show` reads only the one library it names, so a
//! lookup does not wait for every installed library to be parsed.

use std::path::{Path, PathBuf};

use elec_kicad::library::{LibraryTable, Symbol, SymbolIndex, SymbolLibrary};
use serde_json::map::Map;
use serde_json::{Value, json};

use crate::error::CliError;

/// The `symbol` subcommands.
#[derive(Debug, Clone, PartialEq)]
pub enum SymbolCommand {
    /// Report the symbol `lib_id` names, `library:nickname`.
    Show { lib_id: String },
    /// Report the symbols whose nickname contains the query.
    Search { query: String },
    /// Report the libraries of both tables.
    List,
}

/// The directory KiCad keeps its configuration in: `$KICAD_CONFIG_DIR`, or
/// `~/.config/kicad/10.0` as KiCad 10 defaults it on Linux.
fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("KICAD_CONFIG_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_default();
    home.join("kicad").join("10.0")
}

/// The `${...}` variables KiCad defines for library tables: the ones set in
/// the environment as they are, and the ones KiCad derives from its
/// installation otherwise.
fn kicad_vars() -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = [
        "KICAD10_SYMBOL_DIR",
        "KICAD9_SYMBOL_DIR",
        "KICAD10_3RD_PARTY",
        "KICAD9_3RD_PARTY",
        "KICAD10_TEMPLATE_DIR",
    ]
    .into_iter()
    .filter_map(|name| {
        std::env::var_os(name).map(|value| (name.to_owned(), value.to_string_lossy().into_owned()))
    })
    .collect();
    // KiCad's own defaults when the environment names no installation.
    let home = std::env::var_os("HOME").map(PathBuf::from);
    for (name, value) in [
        ("KICAD_CONFIG_DIR", Some(config_dir())),
        (
            "KICAD10_SYMBOL_DIR",
            Some(PathBuf::from("/usr/share/kicad/symbols")),
        ),
        (
            "KICAD9_SYMBOL_DIR",
            Some(PathBuf::from("/usr/share/kicad/symbols")),
        ),
        (
            "KICAD10_3RD_PARTY",
            home.as_ref()
                .map(|home| home.join(".local/share/kicad/10.0/3rdparty")),
        ),
        (
            "KICAD9_3RD_PARTY",
            home.as_ref()
                .map(|home| home.join(".local/share/kicad/9.0/3rdparty")),
        ),
    ] {
        if let Some(value) = value
            && !vars.iter().any(|(key, _)| key == name)
        {
            vars.push((name.to_owned(), value.to_string_lossy().into_owned()));
        }
    }
    vars
}

/// The project's tables: the global one and the one next to `kicad_pro`.
fn table_for(kicad_pro: &Path) -> Result<LibraryTable, CliError> {
    let project_dir = kicad_pro.parent();
    let global = config_dir().join("sym-lib-table");
    Ok(LibraryTable::load(
        Some(&global),
        project_dir,
        &kicad_vars(),
    )?)
}

/// A document describing `symbol`, as `show` and `search` print it.
fn describe(symbol: &Symbol) -> Value {
    json!({
        "lib_id": symbol.lib_id,
        "reference_prefix": symbol.reference_prefix,
        "description": symbol.description,
        "footprint_filters": symbol.footprint_filters,
        "units": symbol.units,
        "extends": symbol.extends,
        "power": symbol.power,
        "pins": symbol.pins.iter().map(|pin| json!({
            "number": pin.number,
            "name": pin.name,
            "type": pin.pin_type.as_str(),
            "at": [pin.at.0, pin.at.1, pin.at.2],
            "length": pin.length,
            "unit": pin.unit,
            "body_style": pin.body_style,
        })).collect::<Vec<_>>(),
    })
}

/// `symbol show <lib_id>`: the symbol `library:nickname` names.
pub fn show(cwd: &Path, project: Option<&Path>, lib_id: &str) -> Result<Value, CliError> {
    let table = table_for(&crate::project::resolve(cwd, project)?)?;
    let (library, name) = lib_id.split_once(':').ok_or_else(|| {
        CliError::new(
            "not_qualified",
            format!("`{lib_id}` names no library; write library:nickname"),
        )
    })?;
    let lib = table
        .libraries()
        .iter()
        .find(|lib| lib.name == library)
        .ok_or_else(|| CliError::new("no_library", format!("no library `{library}`")))?;
    let text = std::fs::read_to_string(&lib.uri)
        .map_err(|error| CliError::new("io_error", format!("{}: {error}", lib.uri)))?;
    let parsed = SymbolLibrary::parse(&lib.name, &text)?;
    let symbol = parsed
        .symbol(name)
        .ok_or_else(|| CliError::new("no_symbol", format!("no symbol `{lib_id}`")))?;
    Ok(json!({ "symbol": describe(symbol) }))
}

/// `symbol search <query>`: symbols whose nickname contains `query`,
/// case-insensitively, over every library of both tables. A library that
/// cannot be read is reported under `unreadable` rather than hiding the rest.
pub fn search(cwd: &Path, project: Option<&Path>, query: &str) -> Result<Value, CliError> {
    let kicad_pro = crate::project::resolve(cwd, project)?;
    let table = table_for(&kicad_pro)?;
    let dir = kicad_pro.parent().unwrap_or(Path::new(""));
    let (index, unreadable) = SymbolIndex::load(&table, dir);
    let symbols: Vec<Value> = index.search(query).map(describe).collect();
    let mut document = Map::new();
    document.insert("symbols".into(), Value::Array(symbols));
    document.insert(
        "unreadable".into(),
        json!(
            unreadable
                .iter()
                .map(|f| json!({ "library": f.library, "error": f.error }))
                .collect::<Vec<_>>()
        ),
    );
    Ok(Value::Object(document))
}

/// `symbol list`: the libraries of both tables, with the project's rows
/// overriding global rows of the same nickname.
pub fn list(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let table = table_for(&crate::project::resolve(cwd, project)?)?;
    Ok(json!({
        "libraries": table.libraries().iter().map(|lib| json!({
            "name": lib.name,
            "uri": lib.uri,
            "description": lib.description,
        })).collect::<Vec<_>>(),
    }))
}
