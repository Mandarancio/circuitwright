//! A KiCad project as a project of code: its circuit, its board with the
//! tracks as they are, and the symbols and footprints that no library here
//! has.
//!
//! KiCad itself makes the netlist, so that sheets within sheets, buses and
//! files of older versions mean what they mean there. It works on a copy:
//! nothing is written to the project that is read. The code is lowered again
//! at the end and its nets are compared with KiCad's.

mod board;
mod circuit;
pub(crate) mod library;
mod rules;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use cw_kicad::installed;
use cw_kicad::sexpr::{self, Sexp};

use crate::reference::{copy_sheets, export};
use crate::Design;

/// The file the board is in.
const BOARD_FILE: &str = "board.ecl";

/// The most sheets of a project that are read.
const SHEETS: usize = 100;

/// The first versions of the files that are read as they are; KiCad brings
/// older ones up to date.
const SHEET_VERSION: f64 = 20230121.0;
const BOARD_VERSION: f64 = 20240108.0;

/// What an import brought.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Imported {
    /// The file the new project begins with.
    pub entry: PathBuf,
    pub parts: usize,
    pub nets: usize,
    /// Whether there is a board.
    pub board: bool,
    /// What is not as it is in KiCad. The code begins with it, too.
    pub notes: Vec<String>,
}

impl Imported {
    /// `153 parts and 98 nets, with the board`
    pub fn told(&self) -> String {
        let board = if self.board { ", with the board" } else { "" };
        let notes = match self.notes.len() {
            0 => String::new(),
            _ => "; the beginning of main.ecl tells what is different".into(),
        };
        format!("Imported {} parts and {} nets{board}{notes}", self.parts, self.nets)
    }
}

/// The files of a KiCad project, whichever of them is named.
struct Source {
    name: String,
    folder: PathBuf,
    sheet: PathBuf,
    board: Option<PathBuf>,
}

impl Source {
    fn of(path: &Path) -> Result<Self, String> {
        let ending = path.extension().and_then(|ending| ending.to_str()).unwrap_or_default();
        let file = match ending {
            _ if path.is_dir() => cw_kicad::project::find(path).map_err(|error| error.to_string())?,
            "kicad_pro" | "kicad_sch" | "kicad_pcb" => path.to_path_buf(),
            "pro" | "sch" => return Err("This is of KiCad 5 or older: open it in KiCad and save it anew".into()),
            _ => return Err(format!("{} is no KiCad project", path.display())),
        };
        let file = std::path::absolute(&file).map_err(|error| error.to_string())?;
        let sheet = file.with_extension("kicad_sch");
        if !sheet.is_file() {
            return Err(format!("There is no schematic {}", sheet.display()));
        }
        Ok(Self {
            name: file.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            folder: file.parent().unwrap_or(Path::new(".")).to_path_buf(),
            board: Some(file.with_extension("kicad_pcb")).filter(|board| board.is_file()),
            sheet,
        })
    }
}

/// What a KiCad project is called, for a proposal: by its file.
pub fn name(from: &Path) -> Option<String> {
    Source::of(from).ok().map(|source| source.name)
}

/// Whether `folder` is free for a project.
fn free(folder: &Path) -> Result<(), String> {
    match std::fs::read_dir(folder) {
        Ok(mut entries) => match entries.next() {
            None => Ok(()),
            Some(_) => Err(format!("There is something in {} already", folder.display())),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Cannot use {}: {error}", folder.display())),
    }
}

/// Makes the folder `folder` a project of code from the KiCad project
/// `from`: its folder or one of its files. When that fails nothing is left.
pub fn import(from: &Path, folder: &Path) -> Result<Imported, String> {
    let source = Source::of(from)?;
    let folder = std::path::absolute(folder).map_err(|error| error.to_string())?;
    free(&folder)?;
    let parent = folder.parent().ok_or("a project needs a folder")?;
    let failed = |error: std::io::Error| format!("Cannot create {}: {error}", folder.display());
    std::fs::create_dir_all(parent).map_err(failed)?;
    // Made beside its place, and put there once it is whole.
    let id = uuid::Uuid::new_v4();
    let (made, copy) = (parent.join(format!(".import-{id}")), std::env::temp_dir().join(format!("cw-import-{id}")));
    let done = std::fs::create_dir(&made).map_err(failed).and_then(|()| convert(&source, &copy, &made));
    installed::leave_project(&made);
    let _ = std::fs::remove_dir_all(&copy);
    let done = done.and_then(|imported| {
        std::fs::rename(&made, &folder).map_err(failed)?;
        Ok(Imported { entry: folder.join("main.ecl"), ..imported })
    });
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&made);
    }
    done
}

/// A statement of the code and the file it is for, by its number.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub file: usize,
    pub text: String,
}

fn convert(source: &Source, copy: &Path, made: &Path) -> Result<Imported, String> {
    let failed = |error: std::io::Error| format!("Cannot read {}: {error}", source.folder.display());
    copy_sheets(&source.folder, copy, 3, &mut SHEETS.clone()).map_err(failed)?;
    let root = copy.join(source.sheet.file_name().unwrap_or_default());
    let netlist = export(&root, &copy.join("import.net"))?;
    let sheets = sheets(&root);
    installed::use_project(made);

    let mut notes = Vec::new();
    let symbols = library::Symbols::of(&sheets);
    let mut circuit = circuit::Circuit::read(&netlist, &symbols, &mut notes)?;
    let layout = source.board.as_deref().map(|file| board::Layout::read(file, copy)).transpose()?;
    let layout = layout.filter(|layout| !layout.board.footprints.is_empty());
    let mut library = library::Library::new(made, &source.folder);
    circuit.name_kinds(&symbols, &mut library)?;
    let project = settings(source);
    let mut classes = Vec::new();
    if let Some(layout) = &layout {
        circuit.name_copper(&layout.board);
        classes = rules::classes(&project, &layout.board, &mut notes);
        circuit.name_classes(&classes, &layout.board);
        library.footprints(layout, &mut circuit, &mut notes)?;
    }
    library.missing(&circuit, &mut notes)?;
    // The holes of the board are lines of the board.
    let is_hole = |part: &&circuit::Part| {
        layout.as_ref().is_some_and(|layout| layout.holes().iter().any(|hole| hole.reference == part.reference))
    };
    let bare = circuit.parts.iter().filter(|part| part.left_out && !is_hole(part));
    let bare: Vec<&str> = bare.map(|part| part.reference.as_str()).collect();
    if !bare.is_empty() {
        notes.push(format!("Without pins, so not in the circuit: {}", some(&bare)));
    }
    installed::changed();

    let mut files = circuit.files.clone();
    let mut lines = circuit.code(&mut notes);
    if let Some(layout) = &layout {
        let file = files.len();
        files.push(BOARD_FILE.into());
        let text = board::code(layout, &circuit, &source.name, &default_class(&project), &classes, &mut notes);
        lines.extend(text.into_iter().map(|text| Line { file, text }));
    }

    let expected = circuit.connected();
    let lowered = settle(made, &files, &mut lines, &source.name, &mut notes)?;
    let found: BTreeSet<BTreeSet<(String, String)>> = connected(&lowered);
    let wrong = expected.iter().filter(|net| !found.contains(&net.1)).map(|net| net.0.as_str());
    let wrong: Vec<&str> = wrong.collect();
    if !wrong.is_empty() {
        notes.push(format!("These nets do not join the same pins as in KiCad: {}", some(&wrong)));
    }
    let said = std::fs::read_to_string(source.folder.join(format!("{}.kicad_dru", source.name))).ok();
    let mut carried = rules::carried(&project, said, &sheets, layout.as_ref(), &circuit, &mut notes);
    if let (Some(text), Some(layout)) = (&mut carried.rules, &layout) {
        *text = rules::renamed(text, &layout.board, &crate::kicad::net_names(&lowered, &source.name));
    }
    carried.write(made)?;
    if carried.rules.is_some() {
        // The router tells which of the rules it does not go by.
        let design = Design::open_unrouted(&made.join("main.ecl"));
        let told = design.problems.iter().filter(|problem| problem.message.contains(crate::carried::RULES));
        notes.extend(told.map(|problem| problem.message.clone()));
    }
    write(made, &files, &lines, &source.name, &notes)?;
    Ok(Imported {
        entry: PathBuf::new(),
        parts: circuit.parts.iter().filter(|part| !part.left_out).count(),
        nets: expected.len(),
        board: layout.is_some(),
        notes,
    })
}

/// The first of some names, and how many more there are.
pub(crate) fn some(names: &[&str]) -> String {
    const SHOWN: usize = 12;
    let shown = names.iter().take(SHOWN).copied().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(SHOWN) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// The nets of a design by their pins, without pins that are alone.
fn connected(lowered: &cw_doc::Lowered) -> BTreeSet<BTreeSet<(String, String)>> {
    let references: BTreeMap<uuid::Uuid, String> = lowered
        .schematic
        .items
        .iter()
        .filter_map(|item| match item {
            cw_core::schematic::Item::Symbol(symbol) => {
                Some((symbol.uuid, crate::export::property(symbol, "Reference")?.to_string()))
            }
            _ => None,
        })
        .collect();
    let nets = lowered.netlist.nets.iter().map(|net| {
        let pins = net.pins.iter().filter_map(|pin| Some((references.get(&pin.symbol)?.clone(), pin.number.clone())));
        pins.filter(|pin| !pin.0.starts_with('#')).collect::<BTreeSet<_>>()
    });
    nets.filter(|pins: &BTreeSet<_>| pins.len() > 1).collect()
}

/// Writes the code and reads it again. What the language does not take
/// becomes a remark, so that the rest of the design is there.
fn settle(
    made: &Path,
    files: &[String],
    lines: &mut [Line],
    name: &str,
    notes: &mut Vec<String>,
) -> Result<cw_doc::Lowered, String> {
    // Each time at least one line is taken out.
    for _ in 0..200 {
        let starts = write(made, files, lines, name, &[])?;
        let design = Design::open_unrouted(&made.join("main.ecl"));
        if let Some(lowered) = design.lowered {
            return Ok(lowered);
        }
        let mut found = false;
        for problem in design.problems.iter().filter(|problem| problem.severity == cw_lang::Severity::Error) {
            let (path, line, _) = design.place(problem.span);
            let file = files.iter().position(|file| made.join(file) == path);
            let at = |index: &usize| {
                let first = starts[*index];
                Some(lines[*index].file) == file && (first..first + lines[*index].text.lines().count()).contains(&line)
            };
            let Some(index) = (0..lines.len()).find(at).filter(|index| !lines[*index].text.starts_with('#')) else {
                continue;
            };
            let text = &mut lines[index].text;
            // The opening of a block is needed by all in it.
            if text.ends_with('{') || text == "}" {
                continue;
            }
            notes.push(format!("Left out, for {}: {}", problem.message, text.split_whitespace().collect::<Vec<_>>().join(" ")));
            *text = text.lines().map(|line| format!("# {line}")).collect::<Vec<_>>().join("\n");
            found = true;
        }
        if !found {
            let why = design.problems.iter().map(|problem| problem.message.as_str()).next().unwrap_or("no reason given");
            return Err(format!("The code made of it has an error: {why}"));
        }
    }
    Err("Too much of it cannot be written as code".into())
}

/// Writes the files, and returns the number of the line each statement
/// begins at.
fn write(made: &Path, files: &[String], lines: &[Line], name: &str, notes: &[String]) -> Result<Vec<usize>, String> {
    let mut starts = vec![0; lines.len()];
    for (number, file) in files.iter().enumerate() {
        let mut text = match number {
            0 => format!("# {name}, imported from KiCad.\n"),
            _ => format!("# Part of {name}: imported by main.ecl.\n"),
        };
        if number == 0 && !notes.is_empty() {
            text += "#\n# What is not as it is in KiCad:\n";
            for note in notes {
                text += &format!("# - {}\n", note.replace('\n', " "));
            }
        }
        text += "\n";
        if number == 0 {
            for file in &files[1..] {
                text += &format!("import \"{file}\"\n");
            }
            if files.len() > 1 {
                text += "\n";
            }
        }
        for (index, line) in lines.iter().enumerate().filter(|(_, line)| line.file == number) {
            starts[index] = text.lines().count() + 1;
            text += &line.text;
            text.push('\n');
        }
        let path = made.join(file);
        std::fs::write(&path, text).map_err(|error| format!("Cannot write {}: {error}", path.display()))?;
    }
    Ok(starts)
}

/// All sheets of a project, each file once.
fn sheets(root: &Path) -> Vec<Vec<Sexp>> {
    let mut sheets = Vec::new();
    let (mut next, mut seen) = (vec![root.to_path_buf()], BTreeSet::new());
    while let Some(path) = next.pop() {
        if seen.len() >= SHEETS || !seen.insert(path.clone()) {
            continue;
        }
        let Some(items) = current(&path, "sch", SHEET_VERSION) else { continue };
        let folder = path.parent().unwrap_or(Path::new("."));
        for sheet in lists(&items, "sheet") {
            let file = lists(sheet, "property").find(|property| string(property, 1) == Some("Sheetfile"));
            next.extend(file.and_then(|file| string(file, 2)).map(|file| folder.join(file)));
        }
        sheets.push(items);
    }
    sheets
}

/// What is in a KiCad file, one of ours to change: an old one is brought up
/// to date first.
fn current(path: &Path, kind: &str, least: f64) -> Option<Vec<Sexp>> {
    let read = || match sexpr::parse(&std::fs::read_to_string(path).ok()?).ok()?.into_iter().next()? {
        Sexp::List(items) => Some(items),
        _ => None,
    };
    let items = read()?;
    let version = lists(&items, "version").next().and_then(|version| number(version, 1));
    if version.is_some_and(|version| version >= least) {
        return Some(items);
    }
    let _ = Command::new("kicad-cli").args([kind, "upgrade"]).arg(path).output();
    read()
}

/// The settings of the project.
fn settings(source: &Source) -> serde_json::Value {
    let text = std::fs::read_to_string(source.folder.join(format!("{}.kicad_pro", source.name)));
    text.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// The design rules of the project: those of its default class of nets.
fn default_class(project: &serde_json::Value) -> serde_json::Value {
    let classes = project["net_settings"]["classes"].as_array().cloned().unwrap_or_default();
    classes.into_iter().find(|class| class["name"] == "Default").unwrap_or_default()
}

// ------------------------------------------------------- s-expressions

/// The lists in `items` that begin with the word `head`.
pub(crate) fn lists<'a>(items: &'a [Sexp], head: &'a str) -> impl Iterator<Item = &'a [Sexp]> {
    items.iter().filter_map(move |item| match item {
        Sexp::List(list) if matches!(list.first(), Some(Sexp::Symbol(word)) if word == head) => Some(list.as_slice()),
        _ => None,
    })
}

pub(crate) fn string(items: &[Sexp], index: usize) -> Option<&str> {
    match items.get(index)? {
        Sexp::String(text) | Sexp::Symbol(text) => Some(text),
        _ => None,
    }
}

pub(crate) fn number(items: &[Sexp], index: usize) -> Option<f64> {
    match items.get(index)? {
        Sexp::Number(number) => Some(number.value),
        _ => None,
    }
}

/// The string of the one list `(head "…")` in `items`.
pub(crate) fn of<'a>(items: &'a [Sexp], head: &'a str) -> Option<&'a str> {
    lists(items, head).next().and_then(|list| string(list, 1))
}
