//! KiCad symbol library tables and `.kicad_sym` libraries.
//!
//! KiCad finds symbol libraries through two `sym-lib-table` files: a global
//! one in its configuration directory and, when a project is open, one next
//! to the `.kicad_pro`, whose rows win over global rows of the same
//! nickname. A `(lib ...)` row names a `.kicad_sym` file or, with type
//! `Table`, another table nested inside this one. Every path is made
//! absolute, relative to the table's own directory, so an index built from
//! tables found in different directories still names the same files.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::sch::{PinType, head, items, number, sub_symbol_suffix, text};
use crate::sexpr::{ParseError, Sexp};

/// One `(lib ...)` row of a `sym-lib-table`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    /// The nickname a symbol's `lib_id` names before the colon.
    pub name: String,
    /// Whether the row points at a library or at a nested table.
    pub kind: LibraryKind,
    /// The path, absolute and with its variables expanded.
    pub uri: String,
    /// The row's description; empty when it has none.
    pub description: String,
}

/// What a [`Library`] row points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryKind {
    /// A `.kicad_sym` file.
    KiCad,
    /// Another `sym-lib-table`, read as part of this one.
    Table,
}

/// The rows of one `sym-lib-table`, as the file lists them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SymLibTable {
    pub libs: Vec<Library>,
}

/// A table read from disk, nested tables flattened into it and every path
/// made absolute.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LibraryTable {
    pub libs: Vec<Library>,
}

/// Why a library table could not be read.
#[derive(Debug, Clone, PartialEq)]
pub enum LibraryError {
    /// The file is not an s-expression, with its path.
    Parse(String, ParseError),
    /// The root expression is not the one expected; the message names it.
    NotA(String),
    /// A `(lib ...)` row lacks a field. The library is its name, or `#n`
    /// for the n-th row when the row has no name.
    MissingField {
        library: String,
        field: &'static str,
    },
    /// A file could not be read, with its path and the error kind.
    Io(String, std::io::ErrorKind),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(path, error) => write!(f, "{path}: {error}"),
            Self::NotA(what) => write!(f, "not a {what}"),
            Self::MissingField { library, field } => write!(f, "library {library} has no {field}"),
            Self::Io(path, kind) => write!(f, "{path}: {kind}"),
        }
    }
}

impl std::error::Error for LibraryError {}

impl SymLibTable {
    /// Parses one table. A relative `uri` is made absolute against `dir`;
    /// pass an empty path when the URIs are already absolute.
    pub fn parse_in(
        text: &str,
        dir: &Path,
        vars: &[(String, String)],
    ) -> Result<Self, LibraryError> {
        Self::parse_named(text, dir, vars, "")
    }

    /// As [`SymLibTable::parse_in`], naming `path` in a parse error.
    fn parse_named(
        text: &str,
        dir: &Path,
        vars: &[(String, String)],
        path: &str,
    ) -> Result<Self, LibraryError> {
        let root = crate::sexpr::parse(text)
            .map_err(|error| LibraryError::Parse(path.to_owned(), error))?;
        let Some(table) = root.iter().find(|node| head(node) == Some("sym_lib_table")) else {
            return Err(LibraryError::NotA("sym-lib-table".to_owned()));
        };
        let mut libs = Vec::new();
        for (index, node) in items(table)
            .iter()
            .filter(|node| head(node) == Some("lib"))
            .enumerate()
        {
            let row = items(node);
            let name = match field(row, "name") {
                Ok(name) => name.to_owned(),
                Err(field) => {
                    return Err(LibraryError::MissingField {
                        library: format!("#{}", index + 1),
                        field,
                    });
                }
            };
            let missing = |field| LibraryError::MissingField {
                library: name.clone(),
                field,
            };
            let kind = match field(row, "type") {
                Ok("Table") => LibraryKind::Table,
                Ok(_) => LibraryKind::KiCad,
                Err(field) => return Err(missing(field)),
            };
            let uri = match field(row, "uri") {
                Ok(uri) => resolve(dir, &expand(uri, vars)),
                Err(field) => return Err(missing(field)),
            };
            libs.push(Library {
                name,
                kind,
                uri,
                description: field(row, "descr").unwrap_or_default().to_owned(),
            });
        }
        Ok(Self { libs })
    }

    /// Parses one table whose relative URIs are kept as written.
    pub fn parse(text: &str, vars: &[(String, String)]) -> Result<Self, LibraryError> {
        Self::parse_in(text, Path::new(""), vars)
    }
}

impl LibraryTable {
    /// The table of a project: the global rows, overridden by the project's
    /// own `sym-lib-table` when it has one, in file order with the global
    /// rows first.
    ///
    /// Either file may be absent, which contributes no rows; a global table
    /// is commonly missing on a machine without KiCad.
    pub fn load(
        global: Option<&Path>,
        project_dir: Option<&Path>,
        vars: &[(String, String)],
    ) -> Result<Self, LibraryError> {
        let mut by_name: BTreeMap<String, Library> = BTreeMap::new();
        let mut order: Vec<String> = Vec::new();
        // The project table is read first so a global row of the same
        // nickname cannot replace it.
        let mut project_vars = vars.to_vec();
        if let Some(dir) = project_dir {
            // KiCad sets ${KIPRJMOD} to the project directory for its table.
            set_var(&mut project_vars, "KIPRJMOD", &dir.to_string_lossy());
        }
        let tables = [
            project_dir.map(|dir| dir.join("sym-lib-table")),
            global.map(Path::to_path_buf),
        ];
        for path in tables.into_iter().flatten() {
            for lib in Self::read(&path, &project_vars)?.libs {
                merge(&mut by_name, &mut order, lib);
            }
        }
        Ok(Self {
            libs: order
                .into_iter()
                .map(|name| by_name.remove(&name).expect("inserted above"))
                .collect(),
        })
    }

    /// The libraries of both tables, project rows first.
    pub fn libraries(&self) -> &[Library] {
        &self.libs
    }

    /// The one table in `path`, nested tables flattened into it; a missing
    /// file is an empty table.
    pub fn read(path: &Path, vars: &[(String, String)]) -> Result<Self, LibraryError> {
        let mut libs = Vec::new();
        if !path.exists() {
            return Ok(Self { libs });
        }
        let text = read(path)?;
        flatten(&text, path, vars, &mut libs)?;
        Ok(Self { libs })
    }
}

/// Appends the rows of the table in `text` to `out`, following each row of
/// type `Table` into the file it names, relative to `path`'s directory.
fn flatten(
    text: &str,
    path: &Path,
    vars: &[(String, String)],
    out: &mut Vec<Library>,
) -> Result<(), LibraryError> {
    let dir = path.parent().unwrap_or_else(|| Path::new(""));
    for lib in SymLibTable::parse_named(text, dir, vars, &path.display().to_string())?.libs {
        if lib.kind == LibraryKind::Table {
            let nested = PathBuf::from(&lib.uri);
            flatten(&read(&nested)?, &nested, vars, out)?;
        } else {
            out.push(lib);
        }
    }
    Ok(())
}

/// The text of the file `path`; a missing file is empty.
fn read(path: &Path) -> Result<String, LibraryError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(error) => Err(LibraryError::Io(path.display().to_string(), error.kind())),
    }
}

/// The string at index 1 of the first `(field ...)` child of `row`, or the
/// name of the field that is missing.
fn field<'a>(row: &'a [Sexp], field: &'static str) -> Result<&'a str, &'static str> {
    row.iter()
        .find(|node| head(node) == Some(field))
        .map(items)
        .and_then(|list| text(list, 1).ok())
        .ok_or(field)
}

/// Replaces every `${NAME}` in `uri` whose NAME is in `vars`. A variable
/// not listed stays as written, so the row still names something the user
/// can recognise.
fn expand(uri: &str, vars: &[(String, String)]) -> String {
    let mut out = String::with_capacity(uri.len());
    let mut rest = uri;
    while let Some(start) = rest.find("${") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('}') else {
            break;
        };
        let name = &rest[start + 2..start + end];
        match vars.iter().find(|(key, _)| key == name) {
            Some((_, value)) => out.push_str(value),
            None => out.push_str(&rest[start..=start + end]),
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    out
}

/// `path` as a string, made absolute against `dir` when it is relative.
fn resolve(dir: &Path, path: &str) -> String {
    let path = Path::new(path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        dir.join(path)
    };
    // Drop `.` components, as KiCad's own path normalisation does, so that
    // `./x.kicad_sym` and `x.kicad_sym` name the same file.
    let mut normal = PathBuf::new();
    for component in absolute.components() {
        if component != std::path::Component::CurDir {
            normal.push(component);
        }
    }
    normal.to_string_lossy().into_owned()
}

/// Replaces or appends `name` in `vars`.
fn set_var(vars: &mut Vec<(String, String)>, name: &str, value: &str) {
    match vars.iter_mut().find(|(key, _)| key == name) {
        Some(entry) => entry.1 = value.to_owned(),
        None => vars.push((name.to_owned(), value.to_owned())),
    }
}

/// Adds `lib` unless one of its nickname is already held: a project row
/// wins over a global row, and the first row of a nickname sets its place.
fn merge(by_name: &mut BTreeMap<String, Library>, order: &mut Vec<String>, lib: Library) {
    if by_name.contains_key(&lib.name) {
        return;
    }
    order.push(lib.name.clone());
    by_name.insert(lib.name.clone(), lib);
}

/// A pin of a library [`Symbol`], in library coordinates.
#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub number: String,
    pub name: String,
    pub pin_type: PinType,
    /// `x y rotation`, as the file writes them.
    pub at: (f64, f64, f64),
    pub length: f64,
    /// Unit the pin belongs to; 0 for pins shared by every unit.
    pub unit: u32,
    pub body_style: u32,
}

/// A library symbol as a `.kicad_sym` file describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Symbol {
    /// `library:nickname`, such as `Device:R`.
    pub lib_id: String,
    /// The nickname, the part of `lib_id` after the colon.
    pub name: String,
    /// The `Reference` property, such as `R` or `#PWR`.
    pub reference_prefix: String,
    /// The `Description` property; empty when absent.
    pub description: String,
    /// The `ki_fp_filters` property, split on whitespace.
    pub footprint_filters: Vec<String>,
    /// The highest unit the symbol has pins for; 1 when it has none.
    pub units: u32,
    /// The nickname of the symbol this one `extends`, whose pins it shares.
    pub extends: Option<String>,
    /// Whether the symbol is a power symbol.
    pub power: bool,
    /// Every pin of every unit, in file order.
    pub pins: Vec<Pin>,
}

/// The symbols of one `.kicad_sym` file.
#[derive(Debug, Clone, PartialEq)]
pub struct SymbolLibrary {
    /// The nickname the table gives this file.
    pub nickname: String,
    pub symbols: Vec<Symbol>,
}

impl SymbolLibrary {
    /// Parses the library `text` under the nickname `nickname`.
    pub fn parse(nickname: &str, text: &str) -> Result<Self, LibraryError> {
        let root = crate::sexpr::parse(text)
            .map_err(|error| LibraryError::Parse(nickname.to_owned(), error))?;
        let Some(lib) = root
            .iter()
            .find(|node| head(node) == Some("kicad_symbol_lib"))
        else {
            return Err(LibraryError::NotA("kicad_symbol_lib".to_owned()));
        };
        let mut symbols: Vec<Symbol> = items(lib)
            .iter()
            .filter(|node| head(node) == Some("symbol"))
            .map(|node| symbol(nickname, items(node)))
            .collect::<Result<_, _>>()?;
        inherit_pins(&mut symbols);
        Ok(Self {
            nickname: nickname.to_owned(),
            symbols,
        })
    }

    /// The symbol `name`, if the library has it.
    pub fn symbol(&self, name: &str) -> Option<&Symbol> {
        self.symbols.iter().find(|s| s.name == name)
    }
}

/// Reads one top-level `(symbol "NAME" ...)` of a library.
fn symbol(nickname: &str, node: &[Sexp]) -> Result<Symbol, LibraryError> {
    let name = text(node, 1).map_err(|_| not_a("symbol name"))?;
    let property = |key: &str| property(node, key).unwrap_or_default().to_owned();
    let extends = node
        .iter()
        .find(|n| head(n) == Some("extends"))
        .map(|n| text(items(n), 1).map(str::to_owned))
        .transpose()
        .map_err(|_| not_a("extends"))?;
    let mut pins = Vec::new();
    pins_of(node, 0, 0, &mut pins)?;
    let units = pins.iter().map(|pin| pin.unit).max().unwrap_or(1);
    Ok(Symbol {
        lib_id: format!("{nickname}:{name}"),
        name: name.to_owned(),
        reference_prefix: property("Reference"),
        description: property("Description"),
        footprint_filters: property("ki_fp_filters")
            .split_whitespace()
            .map(str::to_owned)
            .collect(),
        units,
        extends,
        power: node.iter().any(|n| head(n) == Some("power")),
        pins,
    })
}

/// The value of the `(property "key" "value" ...)` child of `node`.
fn property<'a>(node: &'a [Sexp], key: &str) -> Option<&'a str> {
    node.iter()
        .filter(|n| head(n) == Some("property"))
        .map(items)
        .find(|prop| text(prop, 1).ok() == Some(key))
        .and_then(|prop| text(prop, 2).ok())
}

/// Collects the pins of `node` and of its `NAME_<unit>_<style>` sub-symbols
/// into `out`.
fn pins_of(
    node: &[Sexp],
    unit: u32,
    body_style: u32,
    out: &mut Vec<Pin>,
) -> Result<(), LibraryError> {
    for child in node {
        match head(child) {
            Some("pin") => out.push(pin(items(child), unit, body_style)?),
            Some("symbol") => {
                let sub = items(child);
                let (unit, body_style) =
                    sub_symbol_suffix(text(sub, 1).map_err(|_| not_a("symbol name"))?);
                pins_of(sub, unit, body_style, out)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// The `(pin type shape (at x y rot) (length l) (name n) (number n))` of a
/// library symbol.
fn pin(node: &[Sexp], unit: u32, body_style: u32) -> Result<Pin, LibraryError> {
    let value = |name: &str, index: usize| {
        node.iter()
            .find(|n| head(n) == Some(name))
            .map(items)
            .and_then(|list| text(list, index).ok())
            .unwrap_or_default()
            .to_owned()
    };
    let pin_type = PinType::parse(text(node, 1).unwrap_or(""))
        .ok_or_else(|| LibraryError::NotA(format!("pin type `{}`", text(node, 1).unwrap_or(""))))?;
    let at = node.iter().find(|n| head(n) == Some("at")).map(items);
    let length = node.iter().find(|n| head(n) == Some("length")).map(items);
    Ok(Pin {
        number: value("number", 1),
        name: value("name", 1),
        pin_type,
        at: (
            at.and_then(|at| number(at, 1).ok()).unwrap_or_default(),
            at.and_then(|at| number(at, 2).ok()).unwrap_or_default(),
            at.and_then(|at| number(at, 3).ok()).unwrap_or_default(),
        ),
        length: length.and_then(|l| number(l, 1).ok()).unwrap_or_default(),
        unit,
        body_style,
    })
}

/// Gives every symbol that `extends` another the pins of its parent, as
/// KiCad does: a derived symbol has no pins of its own.
fn inherit_pins(symbols: &mut [Symbol]) {
    let parents: BTreeMap<String, Vec<Pin>> = symbols
        .iter()
        .filter(|s| s.extends.is_none())
        .map(|s| (s.name.clone(), s.pins.clone()))
        .collect();
    for symbol in symbols.iter_mut() {
        if let Some(pins) = symbol.extends.as_deref().and_then(|name| parents.get(name)) {
            symbol.pins.clone_from(pins);
        }
    }
}

/// Why a symbol lookup failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupError {
    /// The library nickname is not in any table.
    NoLibrary(String),
    /// The library is known but has no symbol of that name.
    NotFound(String),
    /// The id has no colon, so it names no library.
    NotQualified(String),
}

impl fmt::Display for LookupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLibrary(name) => write!(f, "no library `{name}`"),
            Self::NotFound(id) => write!(f, "no symbol `{id}`"),
            Self::NotQualified(id) => write!(f, "`{id}` names no library; write library:nickname"),
        }
    }
}

impl std::error::Error for LookupError {}

impl LookupError {
    /// A short, stable identifier for scripts and the AI assistant.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoLibrary(_) => "no_library",
            Self::NotFound(_) => "no_symbol",
            Self::NotQualified(_) => "not_qualified",
        }
    }
}

/// A library the index could not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFailure {
    /// The nickname of the library.
    pub library: String,
    /// Why it could not be read, with the path for a file error.
    pub error: String,
}

/// Every symbol of a set of libraries, found by `library:nickname`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SymbolIndex {
    libraries: BTreeMap<String, SymbolLibrary>,
}

impl SymbolIndex {
    /// An index of `libraries`; a later library of the same nickname
    /// replaces an earlier one.
    pub fn new(libraries: impl IntoIterator<Item = SymbolLibrary>) -> Self {
        Self {
            libraries: libraries
                .into_iter()
                .map(|lib| (lib.nickname.clone(), lib))
                .collect(),
        }
    }

    /// The nicknames of the libraries held, in order.
    pub fn libraries(&self) -> impl Iterator<Item = &str> {
        self.libraries.keys().map(String::as_str)
    }

    /// The number of symbols held.
    pub fn len(&self) -> usize {
        self.libraries.values().map(|lib| lib.symbols.len()).sum()
    }

    /// Whether the index holds no symbols.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The symbol `lib_id` names, written `library:nickname`.
    pub fn lookup(&self, lib_id: &str) -> Result<&Symbol, LookupError> {
        let (library, name) = lib_id
            .split_once(':')
            .ok_or_else(|| LookupError::NotQualified(lib_id.to_owned()))?;
        self.libraries
            .get(library)
            .ok_or_else(|| LookupError::NoLibrary(library.to_owned()))?
            .symbol(name)
            .ok_or_else(|| LookupError::NotFound(lib_id.to_owned()))
    }

    /// The symbols whose nickname contains `query`, case-insensitively, in
    /// `library:nickname` order.
    pub fn search(&self, query: &str) -> impl Iterator<Item = &Symbol> {
        let query = query.to_lowercase();
        self.libraries
            .values()
            .flat_map(|lib| lib.symbols.iter())
            .filter(move |symbol| symbol.name.to_lowercase().contains(&query))
    }

    /// Indexes every library in `table`: the symbols found, and separately
    /// the libraries that could not be read, so one broken library does not
    /// hide the rest. A relative path is taken against `dir`.
    pub fn load(table: &LibraryTable, dir: &Path) -> (Self, Vec<LoadFailure>) {
        let mut libraries = BTreeMap::new();
        let mut failures = Vec::new();
        for lib in &table.libs {
            let path = Path::new(&lib.uri);
            let path = if path.is_absolute() {
                path.to_path_buf()
            } else {
                dir.join(path)
            };
            let failure = |error: String| LoadFailure {
                library: lib.name.clone(),
                error,
            };
            let text = match std::fs::read_to_string(&path) {
                Ok(text) => text,
                Err(error) => {
                    failures.push(failure(format!("{}: {error}", path.display())));
                    continue;
                }
            };
            match SymbolLibrary::parse(&lib.name, &text) {
                Ok(parsed) => {
                    libraries.insert(lib.name.clone(), parsed);
                }
                Err(error) => failures.push(failure(error.to_string())),
            }
        }
        (Self { libraries }, failures)
    }
}

fn not_a(what: &str) -> LibraryError {
    LibraryError::NotA(what.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = r#"(sym_lib_table
	(version 7)
	(lib (name "Device") (type "KiCad") (uri "${KICAD10_SYMBOL_DIR}/Device.kicad_sym") (options "") (descr "Devices"))
	(lib (name "KiCad") (type "Table") (uri "${KICAD10_SYMBOL_DIR}/../template/sym-lib-table") (options "") (descr "Defaults"))
	(lib (name "Local") (type "KiCad") (uri "${KIPRJMOD}/my.kicad_sym") (options "") (descr ""))
)
"#;

    fn vars() -> Vec<(String, String)> {
        vec![
            (
                "KICAD10_SYMBOL_DIR".into(),
                "/usr/share/kicad/symbols".into(),
            ),
            ("KIPRJMOD".into(), "/home/me/robot".into()),
        ]
    }

    #[test]
    fn a_table_lists_its_libraries_with_expanded_paths() {
        let table = SymLibTable::parse(TABLE, &vars()).unwrap();
        let names: Vec<&str> = table.libs.iter().map(|lib| lib.name.as_str()).collect();
        assert_eq!(names, ["Device", "KiCad", "Local"]);
        assert_eq!(
            table.libs[0].uri,
            "/usr/share/kicad/symbols/Device.kicad_sym"
        );
        assert_eq!(table.libs[0].kind, LibraryKind::KiCad);
        assert_eq!(table.libs[0].description, "Devices");
        assert_eq!(table.libs[1].kind, LibraryKind::Table);
        assert_eq!(table.libs[2].uri, "/home/me/robot/my.kicad_sym");
    }

    #[test]
    fn an_unknown_variable_is_left_as_written() {
        let table = SymLibTable::parse(
            r#"(sym_lib_table (lib (name "X") (type "KiCad") (uri "${NOPE}/x.kicad_sym") (options "") (descr "")))"#,
            &[],
        )
        .unwrap();
        assert_eq!(table.libs[0].uri, "${NOPE}/x.kicad_sym");
    }

    #[test]
    fn a_table_without_version_or_descriptions_is_accepted() {
        let table = SymLibTable::parse(
            r#"(sym_lib_table (lib (name "X") (type "KiCad") (uri "x.kicad_sym") (options "")))"#,
            &[],
        )
        .unwrap();
        assert_eq!(table.libs[0].description, "");
        assert_eq!(table.libs[0].uri, "x.kicad_sym");
    }

    #[test]
    fn a_library_needs_a_name_type_and_uri() {
        let error = SymLibTable::parse(
            r#"(sym_lib_table (lib (name "X") (uri "x.kicad_sym")))"#,
            &[],
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "library X has no type");
        let error = SymLibTable::parse(r#"(sym_lib_table (lib (type "KiCad")))"#, &[]).unwrap_err();
        assert_eq!(error.to_string(), "library #1 has no name");
    }

    #[test]
    fn a_table_that_is_not_a_table_is_rejected() {
        let error = SymLibTable::parse("(kicad_symbol_lib)", &[]).unwrap_err();
        assert_eq!(error.to_string(), "not a sym-lib-table");
    }

    // ------------------------------------------------------------------
    // .kicad_sym libraries

    const LIB: &str = r##"(kicad_symbol_lib
	(version 20241209)
	(generator "kicad_symbol_editor")
	(symbol "R"
		(pin_numbers hide)
		(property "Reference" "R" (at 2.032 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "ki_fp_filters" "R_* R_*M_*" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "Description" "Resistor" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "R_0_1"
			(rectangle (start -1.016 -2.54) (end 1.016 2.54) (stroke (width 0.254) (type default)) (fill (type none)))
		)
		(symbol "R_1_1"
			(pin passive line (at 0 3.81 270) (length 1.27)
				(name "~" (effects (font (size 1.27 1.27))))
				(number "1" (effects (font (size 1.27 1.27))))
			)
			(pin passive line (at 0 -3.81 90) (length 1.27)
				(name "~" (effects (font (size 1.27 1.27))))
				(number "2" (effects (font (size 1.27 1.27))))
			)
		)
	)
	(symbol "R_Small"
		(property "Reference" "R" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "R_Small" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "ki_fp_filters" "R_*" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "R_Small_1_1"
			(pin passive line (at 0 2.54 270) (length 0.762)
				(name "~" (effects (font (size 1.27 1.27))))
				(number "1" (effects (font (size 1.27 1.27))))
			)
			(pin passive line (at 0 -2.54 90) (length 0.762)
				(name "~" (effects (font (size 1.27 1.27))))
				(number "2" (effects (font (size 1.27 1.27))))
			)
		)
	)
	(symbol "Filter_EMI_C"
		(extends "R")
		(property "Reference" "FB" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "Filter_EMI_C" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "ki_fp_filters" "Filter_*" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
	)
	(symbol "+5V"
		(power)
		(property "Reference" "#PWR" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(property "Value" "+5V" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "+5V_0_1"
			(polyline (pts (xy -0.762 0) (xy 0 0.762) (xy 0.762 0)) (stroke (width 0) (type default)) (fill (type none)))
		)
		(symbol "+5V_1_1"
			(pin power_in line (at 0 0 90) (length 0)
				(name "+5V" (effects (font (size 1.27 1.27))))
				(number "1" (effects (font (size 1.27 1.27))))
			)
		)
	)
	(symbol "Unit_Part"
		(property "Reference" "U" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Value" "Unit_Part" (at 0 0 0) (effects (font (size 1.27 1.27))))
		(property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "Unit_Part_1_1"
			(pin input line (at 0 0 0) (length 0) (name "A" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27)))))
		)
		(symbol "Unit_Part_2_1"
			(pin output line (at 0 0 0) (length 0) (name "B" (effects (font (size 1.27 1.27)))) (number "2" (effects (font (size 1.27 1.27)))))
		)
	)
)
"##;

    #[test]
    fn a_library_lists_its_symbols_with_pins_and_footprint_filters() {
        let lib = SymbolLibrary::parse("Device", LIB).unwrap();
        let names: Vec<&str> = lib.symbols.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["R", "R_Small", "Filter_EMI_C", "+5V", "Unit_Part"]);

        let r = lib.symbol("R").unwrap();
        assert_eq!(r.lib_id, "Device:R");
        assert_eq!(r.reference_prefix, "R");
        assert_eq!(r.description, "Resistor");
        assert_eq!(r.footprint_filters, ["R_*", "R_*M_*"]);
        assert_eq!(r.pins.len(), 2);
        assert_eq!(r.pins[0].number, "1");
        assert_eq!(r.pins[0].pin_type, PinType::Passive);
        assert_eq!(r.pins[1].number, "2");
        assert!(r.extends.is_none());
        assert!(!r.power);
    }

    #[test]
    fn an_extending_symbol_inherits_the_pins_and_keeps_its_own_filters() {
        let lib = SymbolLibrary::parse("Device", LIB).unwrap();
        let derived = lib.symbol("Filter_EMI_C").unwrap();
        assert_eq!(derived.extends.as_deref(), Some("R"));
        assert_eq!(derived.reference_prefix, "FB");
        assert_eq!(derived.footprint_filters, ["Filter_*"]);
        let numbers: Vec<&str> = derived.pins.iter().map(|p| p.number.as_str()).collect();
        assert_eq!(numbers, ["1", "2"]);
    }

    #[test]
    fn pins_of_every_unit_are_kept_with_their_unit() {
        let lib = SymbolLibrary::parse("Device", LIB).unwrap();
        let part = lib.symbol("Unit_Part").unwrap();
        assert_eq!(part.units, 2);
        let units: Vec<(u32, &str)> = part
            .pins
            .iter()
            .map(|p| (p.unit, p.number.as_str()))
            .collect();
        assert_eq!(units, [(1, "1"), (2, "2")]);
    }

    #[test]
    fn a_power_symbol_is_flagged() {
        let lib = SymbolLibrary::parse("power", LIB).unwrap();
        let power = lib.symbol("+5V").unwrap();
        assert!(power.power);
        assert_eq!(power.pins[0].pin_type, PinType::PowerIn);
        assert_eq!(power.footprint_filters, Vec::<String>::new());
    }

    #[test]
    fn a_library_that_is_not_a_library_is_rejected() {
        let error = SymbolLibrary::parse("X", "(kicad_sch)").unwrap_err();
        assert_eq!(error.to_string(), "not a kicad_symbol_lib");
    }

    // ------------------------------------------------------------------
    // Index

    fn index() -> SymbolIndex {
        let device = SymbolLibrary::parse("Device", LIB).unwrap();
        let other = SymbolLibrary::parse(
            "Other",
            r#"(kicad_symbol_lib
	(symbol "R" (property "Reference" "R" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property "Value" "R" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "R_1_1" (pin passive line (at 0 1 270) (length 0) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))
	)
	(symbol "LED" (property "Reference" "D" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property "Value" "LED" (at 0 0 0) (effects (font (size 1.27 1.27)))) (property "Footprint" "" (at 0 0 0) (effects (font (size 1.27 1.27)) hide))
		(symbol "LED_1_1" (pin passive line (at 0 1 270) (length 0) (name "~" (effects (font (size 1.27 1.27)))) (number "1" (effects (font (size 1.27 1.27))))))
	)
)
"#,
        )
        .unwrap();
        SymbolIndex::new([device, other])
    }

    #[test]
    fn the_index_looks_up_a_symbol_by_library_and_name() {
        let index = index();
        let r = index.lookup("Device:R").unwrap();
        assert_eq!(r.lib_id, "Device:R");
        assert_eq!(r.pins.len(), 2);
        assert_eq!(index.lookup("Other:R").unwrap().pins.len(), 1);
        assert_eq!(index.lookup("Other:LED").unwrap().reference_prefix, "D");
    }

    #[test]
    fn the_index_tells_an_unknown_name_from_an_unknown_library() {
        let index = index();
        assert_eq!(
            index.lookup("Device:Nope"),
            Err(LookupError::NotFound("Device:Nope".into()))
        );
        assert_eq!(
            index.lookup("Nope:R"),
            Err(LookupError::NoLibrary("Nope".into()))
        );
        assert_eq!(
            index.lookup("R"),
            Err(LookupError::NotQualified("R".into()))
        );
        assert_eq!(
            index.lookup("Nope:Nope"),
            Err(LookupError::NoLibrary("Nope".into()))
        );
    }

    #[test]
    fn the_index_searches_symbols_by_name_fragment_across_libraries() {
        let index = index();
        let found: Vec<&str> = index.search("led").map(|s| s.lib_id.as_str()).collect();
        assert_eq!(found, ["Other:LED"]);
        let found: Vec<&str> = index.search("r_s").map(|s| s.lib_id.as_str()).collect();
        assert_eq!(found, ["Device:R_Small"]);
        assert_eq!(index.search("zzz").count(), 0);
    }

    #[test]
    fn the_index_lists_its_libraries() {
        let index = index();
        let names: Vec<&str> = index.libraries().collect();
        assert_eq!(names, ["Device", "Other"]);
    }

    // ------------------------------------------------------------------
    // Loading from disk

    /// A scratch directory that exists and is removed when the test ends.
    struct Scratch(std::path::PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("elec-kicad-lib-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &std::path::Path {
            &self.0
        }

        fn write(&self, name: &str, text: &str) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, text).unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn kicad_vars(scratch: &Scratch) -> Vec<(String, String)> {
        vec![
            (
                "KICAD10_SYMBOL_DIR".into(),
                scratch.path().to_string_lossy().into_owned(),
            ),
            (
                "KICAD_CONFIG_DIR".into(),
                scratch.path().join("config").to_string_lossy().into_owned(),
            ),
        ]
    }

    #[test]
    fn a_table_on_disk_reads_with_relative_uris_against_its_own_directory() {
        let scratch = Scratch::new();
        scratch.write(
            "global-table",
            r#"(sym_lib_table (version 7)
	(lib (name "Device") (type "KiCad") (uri "./Device.kicad_sym") (options "") (descr ""))
	(lib (name "Nested") (type "Table") (uri "./nested-table") (options "") (descr ""))
)"#,
        );
        scratch.write(
            "nested-table",
            r#"(sym_lib_table (lib (name "Power") (type "KiCad") (uri "${KICAD10_SYMBOL_DIR}/pwr.kicad_sym") (options "") (descr "")))"#,
        );
        let table = LibraryTable::read(&scratch.path().join("global-table"), &kicad_vars(&scratch))
            .unwrap();
        let names: Vec<&str> = table.libs.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["Device", "Power"]);
        assert_eq!(
            table.libs[0].uri,
            scratch.path().join("Device.kicad_sym").to_string_lossy()
        );
        assert_eq!(
            table.libs[1].uri,
            format!("{}/pwr.kicad_sym", scratch.path().display())
        );
    }

    #[test]
    fn a_project_table_overrides_a_global_library_of_the_same_name() {
        let scratch = Scratch::new();
        let global = scratch.write(
            "sym-lib-table",
            r#"(sym_lib_table (lib (name "Device") (type "KiCad") (uri "global.kicad_sym") (options "") (descr "g")) (lib (name "Extra") (type "KiCad") (uri "extra.kicad_sym") (options "") (descr "")))"#,
        );
        std::fs::create_dir_all(scratch.path().join("proj")).unwrap();
        scratch.write(
            "proj/sym-lib-table",
            r#"(sym_lib_table (lib (name "Device") (type "KiCad") (uri "${KIPRJMOD}/dev.kicad_sym") (options "") (descr "p")))"#,
        );
        let table = LibraryTable::load(
            Some(global.as_path()),
            Some(&scratch.path().join("proj")),
            &kicad_vars(&scratch),
        )
        .unwrap();
        let seen: Vec<(&str, &str, &str)> = table
            .libs
            .iter()
            .map(|l| (l.name.as_str(), l.description.as_str(), l.uri.as_str()))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    "Device",
                    "p",
                    scratch.path().join("proj/dev.kicad_sym").to_str().unwrap()
                ),
                (
                    "Extra",
                    "",
                    scratch.path().join("extra.kicad_sym").to_str().unwrap(),
                ),
            ]
        );
    }

    #[test]
    fn a_missing_table_file_is_an_empty_table() {
        let scratch = Scratch::new();
        let table = LibraryTable::read(&scratch.path().join("nope"), &[]).unwrap();
        assert!(table.libs.is_empty());
    }

    #[test]
    fn a_broken_table_file_is_reported_with_its_path() {
        let scratch = Scratch::new();
        let path = scratch.write("bad", "(sym_lib_table (lib (name");
        let error = LibraryTable::read(&path, &[]).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!("{}: unclosed list at line 1, column 21", path.display())
        );
    }

    #[test]
    fn the_index_loads_every_library_of_a_table_and_skips_unreadable_ones() {
        let scratch = Scratch::new();
        scratch.write("Device.kicad_sym", LIB);
        scratch.write("Broken.kicad_sym", "(kicad_symbol_lib (symbol \"X\"");
        scratch.write("Empty.kicad_sym", "(kicad_symbol_lib (version 20241209))");
        let table = SymLibTable::parse(
            r#"(sym_lib_table
	(lib (name "Device") (type "KiCad") (uri "Device.kicad_sym") (options "") (descr ""))
	(lib (name "Broken") (type "KiCad") (uri "Broken.kicad_sym") (options "") (descr ""))
	(lib (name "Empty") (type "KiCad") (uri "Empty.kicad_sym") (options "") (descr ""))
	(lib (name "Gone") (type "KiCad") (uri "Gone.kicad_sym") (options "") (descr ""))
)"#,
            &[],
        )
        .unwrap();
        let on_disk = LibraryTable { libs: table.libs };
        let (index, failures) = SymbolIndex::load(&on_disk, scratch.path());
        let names: Vec<&str> = index.libraries().collect();
        assert_eq!(names, ["Device", "Empty"]);
        assert_eq!(failures.len(), 2);
        assert!(
            failures
                .iter()
                .any(|f| f.library == "Broken" && f.error.contains("unclosed list"))
        );
        assert!(failures.iter().any(|f| f.library == "Gone"));
    }
}
