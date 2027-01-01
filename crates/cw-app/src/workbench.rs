//! The workbench: the open file, what it lowers to, and the files around
//! it. This is the state every view of the window reads; [`crate::desk`]
//! draws it.
//!
//! Every edit goes through [`Workbench::refresh`], which parses the buffer
//! and, when it is sound, replaces the schematic and the board. While it is
//! not (a line half typed), the last sound ones stay, so no view goes blank
//! in the middle of a word.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use cw_build::behaviours;
use cw_build::rules;
use cw_core::schematic::{Item, Schematic, SymbolInstance};
use cw_lang::{self as lang, diagnostic::Diagnostic};
use uuid::Uuid;

use crate::drawing::Drawing;
use crate::highlight::Highlight;

pub mod code;

/// How long an edit waits for the board's tracks. Most are there by then,
/// and nothing flickers.
const AT_ONCE: Duration = Duration::from_millis(30);

/// The file of the project that new parts are written to.
pub const PARTS_FILE: &str = "parts.ecl";

/// How a file imports [`PARTS_FILE`] of the folder `root`.
fn way_to(from: &Path, root: &Path) -> String {
    let inner = from.parent().and_then(|folder| folder.strip_prefix(root).ok());
    let up = inner.map_or(0, |inner| inner.components().count());
    format!("{}{PARTS_FILE}", "../".repeat(up))
}

/// `text` with one more import, after those it has, or else below the
/// remarks it begins with.
fn with_import(text: &str, file: &str) -> String {
    let import = format!("import \"{file}\"\n");
    let mut at = 0;
    let mut end = 0;
    let mut remarks = true;
    let mut imports = false;
    for line in text.split_inclusive('\n') {
        end += line.len();
        let trimmed = line.trim();
        if trimmed.starts_with("import ") {
            (at, imports, remarks) = (end, true, false);
        } else if remarks && trimmed.starts_with('#') {
            at = end;
        } else {
            remarks = false;
        }
    }
    let (before, after) = text.split_at(at);
    let first = if before.is_empty() || before.ends_with('\n') { "" } else { "\n" };
    // Apart from the remarks above it and the code below.
    let above = if !imports && !before.is_empty() { "\n" } else { "" };
    let below = if imports || after.trim().is_empty() || after.starts_with('\n') { "" } else { "\n" };
    format!("{before}{first}{above}{import}{below}{after}")
}

/// One entry in the file tree.
#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Full path.
    pub path: PathBuf,
    /// Whether this is a directory.
    pub is_dir: bool,
    /// Children, if a directory.
    pub children: Vec<FileEntry>,
}

/// A file's text in the editor and on disk.
#[derive(Debug, Clone, Default)]
struct Draft {
    buffer: String,
    saved: String,
}

/// A file the document was made from.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub path: PathBuf,
    pub text: String,
}

fn net_of(netlist: &cw_netlist::Netlist, uuid: &Uuid) -> Option<String> {
    netlist.nets.iter().find(|net| net.items.contains(uuid)).map(|net| net.name.clone())
}

/// A part of the circuit on a sheet of its own.
#[derive(Debug)]
pub struct PartSheet {
    pub schematic: Schematic,
    pub drawing: Drawing,
    netlist: cw_netlist::Netlist,
    /// Whether its parts are where the code puts them.
    pub put: bool,
}

impl PartSheet {
    /// The net that a wire, a junction or a name is of.
    pub fn net_of(&self, uuid: &Uuid) -> Option<String> {
        net_of(&self.netlist, uuid)
    }

    /// The reference of symbol `uuid`.
    pub fn reference_of(&self, uuid: &Uuid) -> Option<String> {
        let symbol = self.netlist.symbols.iter().find(|symbol| symbol.uuid == *uuid);
        symbol.map(cw_thermal::reference_of)
    }
}

/// A file as it was before and after a change made in a view.
#[derive(Debug, Clone)]
struct Changed {
    path: PathBuf,
    before: String,
    after: String,
}

#[derive(Debug, Default)]
struct Edits {
    done: Vec<Vec<Changed>>,
    undone: Vec<Vec<Changed>>,
}

/// The state behind the window.
#[derive(Debug)]
pub struct Workbench {
    /// Project root directory.
    pub root: PathBuf,
    /// The file tree, built from the project root.
    pub tree: Vec<FileEntry>,
    /// The file in the editor.
    pub open_file: Option<PathBuf>,
    /// The text buffer of the open file.
    pub buffer: String,
    /// The open file's text as it is on disk.
    saved: String,
    /// The files edited and left without saving.
    drafts: BTreeMap<PathBuf, Draft>,
    /// The files that were in the editor, the latest first, with the place
    /// of the cursor when they were left.
    visited: Vec<(PathBuf, usize)>,
    /// Diagnostics from the last parse of `buffer`.
    pub diagnostics: Vec<Diagnostic>,
    /// The rules of the linter that wait for the user's approval, each with
    /// what it would warn of.
    pub suggested: Vec<(rules::Suggestion, Vec<Diagnostic>)>,
    /// The models of chips that wait for it.
    pub models: Vec<behaviours::Draft>,
    /// The schematic of the last sound parse.
    pub schematic: Option<Schematic>,
    /// `schematic`, drawn.
    pub drawing: Option<Arc<Drawing>>,
    /// The parts of the circuit that have a sheet of their own.
    pub sections: Vec<cw_doc::Section>,
    /// The symbols of the parts.
    library: Vec<cw_kicad::sch::LibSymbol>,
    /// What the views show, for those to be drawn from: it is sound, which
    /// `document` need not be.
    shown: Option<lang::Document>,
    /// The sheets drawn since then.
    sheets: HashMap<cw_doc::Subsheet, Arc<PartSheet>>,
    /// The document of the last parse.
    pub document: Option<lang::Document>,
    /// Byte-offset -> line/col map for the open buffer, kept in sync with
    /// `buffer` on every parse.
    pub line_map: lang::span::LineMap,
    /// The files the document was made from, the entry first, with the text
    /// they had: spans point into these.
    pub sources: Vec<Source>,
    /// Where in the buffer, in bytes, the editor should put the cursor and
    /// show it, without asking for the keyboard.
    pub pending_show: Option<usize>,
    /// The net picked in the schematic, by its name in the netlist.
    pub selected_net: Option<String>,
    /// The code that the last simulation was of.
    pub simulated: Vec<Source>,
    /// Where in the buffer, in bytes, the editor should put the cursor
    /// for the user to go on there.
    pub pending_cursor: Option<usize>,
    /// What is known of files in other languages.
    pub code: code::Code,
    /// What the names in the project mean.
    names: Option<cw_lsp::Project>,
    /// What the code calls each part, by its reference.
    pub paths: BTreeMap<String, String>,
    /// The chips that take a program, and whether each has one.
    pub chips: Vec<cw_build::program::Chip>,
    /// Whether the project is electronics only.
    pub kind: cw_build::program::Kind,
    /// The chip that the user has a program for, until it is chosen.
    pub wants_program: Option<cw_build::program::Chip>,
    /// The guide to tools that the user asks for, by its goal.
    pub wants_setup: Option<&'static str>,
    /// How the firmware is built, where its source is beside it.
    pub recipes: Vec<cw_build::toolchain::Recipe>,
    /// The chips with firmware, and their programs.
    pub firmware: Vec<(String, PathBuf)>,
    /// What the settings say of builds.
    builds: Vec<cw_build::settings::Build>,
    /// The folders with the designs of FPGAs and the models of chips.
    designs: Vec<PathBuf>,
    /// The impedances that the code asks for.
    pub impedances: Vec<cw_doc::Impedance>,
    /// The circuits in use, to put on the board as a whole.
    pub blocks: Vec<cw_doc::Block>,
    /// Where the code has what is on the board by hand.
    pub hand: cw_doc::Hand,
    /// What the router was asked for.
    pub plan: cw_pcb::Plan,
    /// What was changed in the views, for undoing it.
    edits: Edits,
    /// The part picked in one view and shown in all of them, by reference.
    pub selected: Option<String>,
    /// The nets of the schematic, and what the names in the code are there.
    nets: Option<(cw_netlist::Netlist, cw_doc::Meanings)>,
    /// Where the cursor was last, in which file, and what is there.
    cursor: Option<(PathBuf, usize)>,
    /// Whether the user has put it there, and not a view.
    cursor_by_hand: bool,
    focus: cw_lsp::Focus,
    /// What the views point out.
    lit: Highlight,
    /// The parts that the views are to look at: those the user picked last,
    /// in a view or with the cursor.
    aim: BTreeSet<String>,
    /// How many times the user picked some.
    aims: u64,
    /// Whether the user has moved on from them, for the same ones to count
    /// as picked again.
    aim_left: bool,
    /// The last simulation run.
    pub sim: crate::sim::SimState,
    /// The firmware, while it runs.
    pub live: crate::live::LiveState,
    /// The code that it runs with.
    live_with: Vec<Source>,
    /// The code whose timing was checked last.
    timed_with: Vec<Source>,
    /// The board under the PCB views.
    pub pcb: crate::sim::PcbState,
    /// The board's 3D model.
    pub view3d: crate::view3d::View3d,
    /// What KiCad's own checks say.
    pub kicad: crate::kicad_checks::KicadChecks,
    /// The last thing worth telling the user.
    pub message: Option<String>,
    routing: crate::routing::Router,
    /// The files the views come from and when each last changed.
    watched: Vec<(PathBuf, Option<SystemTime>)>,
}

impl Workbench {
    /// A workbench on `root` with no file open.
    pub fn empty(root: PathBuf) -> Self {
        Self {
            root,
            tree: Vec::new(),
            open_file: None,
            buffer: String::new(),
            saved: String::new(),
            drafts: BTreeMap::new(),
            visited: Vec::new(),
            diagnostics: Vec::new(),
            suggested: Vec::new(),
            models: Vec::new(),
            chips: Vec::new(),
            kind: Default::default(),
            wants_program: None,
            wants_setup: None,
            recipes: Vec::new(),
            firmware: Vec::new(),
            builds: Vec::new(),
            designs: Vec::new(),
            paths: BTreeMap::new(),
            blocks: Vec::new(),
            impedances: Vec::new(),
            hand: Default::default(),
            plan: Default::default(),
            edits: Edits::default(),
            schematic: None,
            drawing: None,
            sections: Vec::new(),
            library: Vec::new(),
            shown: None,
            sheets: HashMap::new(),
            document: None,
            line_map: lang::span::LineMap::new(""),
            sources: Vec::new(),
            pending_show: None,
            simulated: Vec::new(),
            selected_net: None,
            pending_cursor: None,
            code: code::Code::default(),
            names: None,
            selected: None,
            nets: None,
            cursor: None,
            focus: Default::default(),
            lit: Highlight::default(),
            aim: BTreeSet::new(),
            aims: 0,
            aim_left: false,
            cursor_by_hand: false,
            sim: Default::default(),
            live: Default::default(),
            timed_with: Vec::new(),
            live_with: Vec::new(),
            pcb: Default::default(),
            view3d: Default::default(),
            message: None,
            routing: crate::routing::Router::default(),
            kicad: Default::default(),
            watched: Vec::new(),
        }
    }

    /// Opens the project at `root` on the file it begins with.
    pub fn open(root: PathBuf) -> Self {
        cw_kicad::installed::use_project(&root);
        let mut workbench = Self::empty(root);
        workbench.rescan();
        if let Some(path) = cw_build::find::entry(&workbench.root) {
            workbench.open_path(path);
        }
        workbench
    }

    /// Reads the file tree again.
    pub fn rescan(&mut self) {
        self.tree = scan_dir(&self.root, 0);
    }

    /// Whether the open file is one the views are made from.
    fn open_is_ecl(&self) -> bool {
        self.open_file.as_deref().is_none_or(|path| has_extension(path, "ecl"))
    }

    /// The project the open file belongs to. A file that another one
    /// imports is a part of that one's circuit, which stays in the views
    /// while the file is edited: the entry so far is asked first, then
    /// `main.ecl`. Otherwise the open file is an entry itself.
    fn resolve(&self, open: &Path) -> lang::project::ProjectFiles {
        self.resolve_with(open, &[])
    }

    /// [`Workbench::resolve`] as if `changes` had been made to the files.
    pub(crate) fn resolve_with(
        &self,
        open: &Path,
        changes: &[(PathBuf, String)],
    ) -> lang::project::ProjectFiles {
        let unsaved = |path: &Path| {
            if let Some((_, text)) = changes.iter().find(|(changed, _)| same_file(path, changed)) {
                return Some(text.clone());
            }
            self.unsaved_text(path)
        };
        let entry = self.sources.first().map(|source| source.path.clone());
        let main = Some(self.root.join("main.ecl")).filter(|main| main.is_file());
        for entry in entry.into_iter().chain(main) {
            let project = lang::project::resolve_with(&entry, &self.root, &unsaved);
            if project.files.iter().any(|file| same_file(file, open)) {
                return project;
            }
        }
        lang::project::resolve_with(open, &self.root, &unsaved)
    }

    /// The text of a file in the editor or left unsaved.
    fn unsaved_text(&self, path: &Path) -> Option<String> {
        if self.open_file.as_deref().is_some_and(|open| same_file(path, open)) {
            return Some(self.buffer.clone());
        }
        let draft = self.drafts.iter().find(|(draft, _)| same_file(path, draft));
        draft.map(|(_, draft)| draft.buffer.clone())
    }

    /// The first file of the project of code, be it open or not.
    pub fn first_file(&self) -> Option<&Path> {
        self.sources.first().map(|source| source.path.as_path())
    }

    /// The entry of the project, where that is not the open file.
    pub fn entry(&self) -> Option<&Path> {
        let entry = &self.sources.first()?.path;
        let open = self.open_file.as_ref()?;
        (self.open_is_ecl() && !same_file(entry, open)).then_some(entry)
    }

    /// Whether a span is in the open file.
    pub fn is_here(&self, span: lang::Span) -> bool {
        match (self.sources.get(span.file as usize), &self.open_file) {
            (Some(source), Some(open)) => same_file(&source.path, open),
            // A buffer without a file is all there is.
            _ => span.file == 0,
        }
    }

    /// The file, the line and the column of a span, all for people.
    pub fn place(&self, span: lang::Span) -> (String, usize, usize) {
        let Some(source) = self.sources.get(span.file as usize) else {
            let (line, column) = self.line_map.line_col(span.start);
            return (String::new(), line, column);
        };
        let (line, column) = lang::LineMap::new(&source.text).line_col(span.start);
        (file_name(&source.path), line, column)
    }

    /// Takes the editor to a span, in whatever file it is.
    pub fn go_to(&mut self, span: lang::Span) {
        if !self.is_here(span)
            && let Some(source) = self.sources.get(span.file as usize)
        {
            self.open_path(source.path.clone());
        }
        self.pending_show = Some(span.start.min(self.buffer.len()));
    }

    /// Puts the cursor on the check whose outcome is number `index`. Returns
    /// whether it is still in the code.
    pub fn go_to_test(&mut self, index: usize) -> bool {
        let Some(outcome) = self.sim.outcomes.get(index) else { return false };
        let Some(span) = self
            .document
            .as_ref()
            .and_then(|document| cw_doc::tests::place(document, index, &outcome.name)) else {
            self.message = Some(format!("“{}” is no longer in the code", outcome.name));
            return false;
        };
        self.go_to(span);
        self.pending_cursor = self.pending_show.take();
        true
    }

    /// Parses the project with the buffer in it and brings the views up to
    /// date. An unsound one only updates the diagnostics.
    pub fn refresh(&mut self) {
        self.line_map = lang::span::LineMap::new(&self.buffer);
        if !self.open_is_ecl() {
            self.diagnostics.clear();
            self.names = None;
            self.watch(Vec::new());
            self.serve();
            return;
        }
        let (document, mut diagnostics, files) = match self.open_file.clone() {
            Some(path) => {
                let project = self.resolve(&path);
                self.names = Some(cw_lsp::Project::new(project.clone()));
                let sources = project.files.iter().cloned().zip(project.texts);
                self.sources = sources.map(|(path, text)| Source { path, text }).collect();
                (project.document, project.diagnostics, project.files)
            }
            None => {
                self.sources.clear();
                self.names = None;
                let (document, diagnostics, _) = lang::parse(&self.buffer);
                (document, diagnostics, Vec::new())
            }
        };
        let entry = self.sources.first().map(|source| source.path.clone());
        let rules = entry.as_deref().map_or_else(|| cw_doc::Rules::built_in().clone(), rules::of);
        self.models = entry.as_deref().map(behaviours::drafts).unwrap_or_default();
        let suggested = entry.map(|entry| rules::suggestions(&entry, &rules)).unwrap_or_default();
        self.suggested = suggested.into_iter().map(|suggestion| (suggestion, Vec::new())).collect();
        if diagnostics.is_empty() {
            match cw_doc::lower_unrouted(&document) {
                Ok(mut lowered) => {
                    diagnostics.append(&mut lowered.warnings);
                    let texts: Vec<&str> = match self.sources.is_empty() {
                        true => vec![&self.buffer],
                        false => self.sources.iter().map(|source| source.text.as_str()).collect(),
                    };
                    diagnostics.extend(cw_doc::lint(&lowered, &texts, &rules));
                    diagnostics.extend(cw_build::firmware::problems(&lowered));
                    for (suggestion, would) in &mut self.suggested {
                        if let Ok(rule) = &suggestion.rule {
                            *would = rules::trial(&lowered, &texts, &rules, rule);
                        }
                    }
                    self.shown = Some(document.clone());
                    diagnostics.extend(self.show(lowered));
                }
                Err(error) => diagnostics.push(Diagnostic::error(error.span, error.message)),
            }
        }
        self.document = Some(document);
        self.diagnostics = diagnostics;
        self.look();
        self.watch(files);
    }

    /// Puts a sound document in the views. Returns what there is to tell
    /// about its board, if that is routed by then.
    fn show(&mut self, lowered: cw_doc::Lowered) -> Vec<Diagnostic> {
        self.drawing = Some(Arc::new(Drawing::new(&lowered.schematic, &lowered.library)));
        self.chips = cw_build::program::chips(&lowered);
        self.recipes = cw_build::toolchain::recipes(&lowered, &self.root, &self.builds);
                    self.firmware = lowered.firmware.iter().map(|program| (program.reference.clone(), program.file.clone())).collect();
        let sources = lowered.fpgas.iter().flat_map(|fpga| &fpga.sources);
        let models = lowered.behaviours.iter().map(|behaviour| &behaviour.file);
        self.designs = sources.map(|(file, _)| file).chain(models).filter_map(|file| Some(file.parent()?.to_path_buf())).collect();
        self.kind = cw_build::program::kind(&lowered);
        self.schematic = Some(lowered.schematic);
        self.library = lowered.library;
        self.sections = lowered.sections;
        self.sheets.clear();
        self.paths = lowered.paths;
        self.blocks = lowered.blocks;
        self.impedances = lowered.routing.impedances.clone();
        self.hand = lowered.hand;
        self.plan = lowered.routing.asked.clone();
        self.nets = Some((lowered.netlist, lowered.meanings));
        // Another file of the same code may just have been opened.
        self.sim.outdated = self.sources.is_empty() || self.simulated != self.sources;
        self.live.outdated = self.sources.is_empty() || self.live_with != self.sources;
        match lowered.board {
            Some(board) => {
                let file = self.sources.first().map(|entry| cw_build::routes::file(&entry.path));
                self.routing.start(board, lowered.routing, file);
                if let Some((board, warnings)) = self.routing.wait(AT_ONCE) {
                    self.set_board(Some(board), None);
                    return warnings;
                }
                // Until the tracks are there, the connections to make.
                let board = self.routing.unrouted().cloned();
                self.set_board(board, None);
            }
            // A `.kicad_pcb` opened by hand stays; a board whose block was
            // deleted goes.
            None if self.pcb.file.is_none() => self.set_board(None, None),
            None => {}
        }
        Vec::new()
    }

    /// Takes in the tracks of the board once they are found. Returns
    /// whether the router is still at it.
    pub fn poll_routing(&mut self) -> bool {
        if !self.routing.running() {
            return false;
        }
        let Some((board, warnings)) = self.routing.wait(Duration::ZERO) else {
            return self.routing.running();
        };
        // A `.kicad_pcb` may have been opened in the meantime.
        if self.pcb.file.is_none() && self.pcb.board.is_some() {
            self.set_board(Some(board), None);
            self.diagnostics.extend(warnings);
        }
        false
    }

    /// Looks for all tracks of the board again, not only for those that an
    /// edit has changed.
    pub fn route_anew(&mut self) {
        if self.pcb.file.is_none() && self.pcb.board.is_some() {
            self.routing.anew();
            self.set_board(self.routing.unrouted().cloned(), None);
        }
    }

    /// Whether the board's tracks are still being looked for.
    pub fn routing(&self) -> bool {
        self.routing.running() && self.pcb.file.is_none()
    }

    fn set_board(&mut self, board: Option<cw_pcb::Board>, file: Option<PathBuf>) {
        let changed = match (&self.pcb.board, &board) {
            (Some(old), Some(new)) => !same_look(old, new),
            (None, None) => false,
            _ => true,
        };
        if changed || self.pcb.file != file {
            self.view3d.board_changed();
        }
        self.pcb.rats = board.as_ref().map(cw_pcb::ratsnest).unwrap_or_default();
        self.pcb.violations =
            board.as_ref().map(cw_build::violations).unwrap_or_default();
        self.pcb.board = board;
        self.pcb.file = file;
        self.pcb.load_error = None;
    }

    /// Whether the views show an older version than the buffer, because
    /// the buffer has problems.
    pub fn outdated(&self) -> bool {
        self.diagnostics.iter().any(|problem| problem.severity == lang::Severity::Error)
    }

    /// Sets the buffer text and refreshes.
    pub fn set_buffer(&mut self, text: String) {
        self.buffer = text;
        self.refresh();
    }

    /// Opens a file: a board in the PCB view, a model in the 3D view and
    /// text in the editor. What was in the editor is kept, saved or not.
    pub fn open_path(&mut self, path: PathBuf) {
        self.message = None;
        if has_extension(&path, "kicad_pcb") {
            self.load_board(&path);
            return;
        }
        if has_extension(&path, "glb") {
            match std::fs::read(&path) {
                Ok(glb) => self.view3d.load_file(glb, file_name(&path)),
                Err(error) => self.message = Some(cannot("read", &path, &error)),
            }
            return;
        }
        if self.open_file.as_ref() == Some(&path) {
            return;
        }
        let draft = match self.drafts.remove(&path) {
            Some(draft) => draft,
            // Anything but text is refused: as an empty or mangled buffer
            // it would be written over the file by the next save.
            None => match std::fs::read_to_string(&path) {
                Ok(text) => Draft { buffer: text.clone(), saved: text },
                Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                    self.message = Some(format!("{} is not a text file", file_name(&path)));
                    return;
                }
                Err(error) => {
                    self.message = Some(cannot("read", &path, &error));
                    return;
                }
            },
        };
        self.visit(&path);
        self.left();
        self.stash();
        self.buffer = draft.buffer;
        self.saved = draft.saved;
        let ecl = has_extension(&path, "ecl");
        self.open_file = Some(path);
        let known = |path: &Path| self.sources.iter().any(|source| same_file(&source.path, path));
        if ecl && !self.open_file.as_deref().is_some_and(known) {
            // Another circuit: nothing of the last one may linger if this
            // one has problems.
            self.schematic = None;
            self.drawing = None;
            self.selected = None;
            self.selected_net = None;
            self.nets = None;
            self.set_board(None, None);
        }
        self.refresh();
    }

    /// Puts `path` first among the files that were open.
    fn visit(&mut self, path: &Path) {
        if let (Some((left, cursor)), Some(first)) = (&self.cursor, self.visited.first_mut())
            && *left == first.0
        {
            first.1 = *cursor;
        }
        let known = self.visited.iter().position(|(other, _)| same_file(other, path));
        let cursor = known.map_or(0, |index| self.visited.remove(index).1);
        self.visited.insert(0, (path.to_path_buf(), cursor));
    }

    /// The files that were in the editor and still are there, the latest
    /// first, and then those changed without having been opened.
    pub fn recent_files(&self) -> Vec<PathBuf> {
        let there = |path: &&PathBuf| path.is_file() || self.is_dirty(path);
        let visited = self.visited.iter().map(|(path, _)| path);
        let mut files: Vec<PathBuf> = visited.filter(there).cloned().collect();
        for draft in self.drafts.keys() {
            if !files.iter().any(|file| same_file(file, draft)) {
                files.push(draft.clone());
            }
        }
        files
    }

    /// Opens a file to go on writing where the cursor was in it.
    pub fn resume(&mut self, path: PathBuf) {
        self.open_path(path.clone());
        if self.open_file.as_ref() == Some(&path) {
            let kept = self.visited.iter().find(|(visited, _)| same_file(visited, &path));
            let here = self.cursor.as_ref().filter(|cursor| cursor.0 == path);
            let cursor = here.or(kept).map_or(0, |cursor| cursor.1);
            self.pending_cursor = Some(self.buffer.floor_char_boundary(cursor));
        }
    }

    /// Every file of the project, in the order of the tree.
    pub fn all_files(&self) -> Vec<PathBuf> {
        fn collect(entries: &[FileEntry], files: &mut Vec<PathBuf>) {
            for entry in entries {
                match entry.is_dir {
                    true => collect(&entry.children, files),
                    false => files.push(entry.path.clone()),
                }
            }
        }
        let mut files = Vec::new();
        collect(&self.tree, &mut files);
        files
    }

    /// Keeps the open file's unsaved text while another file is open.
    fn stash(&mut self) {
        if let (true, Some(path)) = (self.dirty(), self.open_file.take()) {
            let draft = Draft {
                buffer: std::mem::take(&mut self.buffer),
                saved: std::mem::take(&mut self.saved),
            };
            self.drafts.insert(path, draft);
        }
    }

    /// Loads a `.kicad_pcb` file into the PCB views, or records why not.
    pub fn load_board(&mut self, path: &Path) {
        let loaded = std::fs::read_to_string(path)
            .map_err(|error| cannot("read", path, &error))
            .and_then(|text| {
                cw_pcb::load(&text)
                    .map_err(|error| format!("cannot load {}: {error}", file_name(path)))
            });
        match loaded {
            Ok(board) => {
                self.set_board(Some(board), Some(path.to_path_buf()));
                // The file may differ in what the board model leaves out.
                self.view3d.board_changed();
            }
            Err(error) => {
                self.message = Some(error.clone());
                self.pcb.load_error = Some(error);
            }
        }
        let files = self.watched.iter().map(|watched| watched.0.clone()).collect();
        self.watch(files);
    }

    /// Goes back from a `.kicad_pcb` opened by hand to the code's board.
    pub fn close_board_file(&mut self) {
        self.set_board(None, None);
        self.refresh();
    }

    /// Keeps the 3D model up to date, called while a 3D view is on screen.
    /// Returns how soon to call again when there is more to come.
    pub fn update_model(&mut self) -> Option<std::time::Duration> {
        let mut view3d = std::mem::take(&mut self.view3d);
        let next = view3d.update(|| self.board_source());
        self.view3d = view3d;
        next
    }

    /// What a 3D model of the current board is built from.
    pub fn board_source(&self) -> Option<crate::view3d::Source> {
        use crate::view3d::Source;
        let board = self.pcb.board.as_ref()?;
        Some(match &self.pcb.file {
            Some(path) => Source::File(path.clone()),
            None => Source::Board(Box::new(board.clone())),
        })
    }

    /// Whether the open file has unsaved changes.
    pub fn dirty(&self) -> bool {
        self.buffer != self.saved
    }

    /// Whether `path` has unsaved changes, open or not.
    pub fn is_dirty(&self, path: &Path) -> bool {
        if self.open_file.as_deref() == Some(path) {
            self.dirty()
        } else {
            self.drafts.contains_key(path)
        }
    }

    /// The files with unsaved changes.
    pub fn unsaved(&self) -> Vec<PathBuf> {
        let open = self.open_file.iter().filter(|_| self.dirty());
        self.drafts.keys().chain(open).cloned().collect()
    }

    /// Saves the open file.
    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(path) = self.open_file.clone() {
            write_file(&path, &self.buffer)?;
            self.saved = self.buffer.clone();
            self.rewatch(&path);
            self.told_saved(&path);
        }
        Ok(())
    }

    /// The unsaved files that a build of the firmware reads from the disk:
    /// those in its folders. The circuit is taken as it is in the editor.
    pub fn unsaved_sources(&self) -> Vec<PathBuf> {
        self.unsaved_in(self.recipes.iter().map(|recipe| recipe.source.clone()).collect())
    }

    /// The unsaved files that a run of the FPGAs' designs, or of the models of
    /// chips, reads from the disk.
    pub fn unsaved_designs(&self) -> Vec<PathBuf> {
        let is_read = |path: &PathBuf| ["v", "sv", "vh", "svh", "vhd", "vhdl", "toml"].iter().any(|kind| has_extension(path, kind));
        self.unsaved_in(self.designs.clone()).into_iter().filter(is_read).collect()
    }

    fn unsaved_in(&self, folders: Vec<PathBuf>) -> Vec<PathBuf> {
        let whole = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let folders: Vec<PathBuf> = folders.iter().map(|folder| whole(folder)).collect();
        let mut unsaved = self.unsaved();
        unsaved.retain(|path| !has_extension(path, "ecl") && folders.iter().any(|folder| whole(path).starts_with(folder)));
        unsaved
    }

    /// Saves these files, and leaves others unsaved.
    pub fn save_files(&mut self, files: &[PathBuf]) -> std::io::Result<()> {
        for path in files {
            if self.open_file.as_ref() == Some(path) {
                self.save()?;
            } else if let Some(draft) = self.drafts.get(path) {
                write_file(path, &draft.buffer)?;
                self.drafts.remove(path);
            }
        }
        Ok(())
    }

    /// Saves every file with unsaved changes.
    pub fn save_all(&mut self) -> std::io::Result<()> {
        self.save()?;
        while let Some((path, draft)) = self.drafts.first_key_value() {
            let path = path.clone();
            write_file(&path, &draft.buffer)?;
            self.drafts.remove(&path);
        }
        // An import may have been among them.
        self.refresh();
        Ok(())
    }

    /// The text of a file as the user has it: in the editor, left unsaved, or
    /// on disk. `None` when there is no such file.
    pub fn text_of(&self, path: &Path) -> Option<String> {
        if self.open_file.as_deref().is_some_and(|open| same_file(path, open)) {
            return Some(self.buffer.clone());
        }
        match self.drafts.get(path) {
            Some(draft) => Some(draft.buffer.clone()),
            None => std::fs::read_to_string(path).ok(),
        }
    }

    /// The errors the project would have with `changes` in it, for people.
    pub fn check(&self, changes: &[(PathBuf, String)]) -> Vec<String> {
        let Some((first, _)) = changes.first() else { return Vec::new() };
        let open = self.open_file.as_ref().filter(|path| has_extension(path, "ecl"));
        let mut projects = vec![self.resolve_with(open.unwrap_or(first), changes)];
        // What nothing imports yet has to be sound by itself.
        for (path, _) in changes {
            let known = |project: &lang::project::ProjectFiles| {
                project.files.iter().any(|file| same_file(file, path))
            };
            if !projects.iter().any(known) {
                projects.push(self.resolve_with(path, changes));
            }
        }
        let mut errors = Vec::new();
        for mut project in projects {
            project.diagnostics = cw_doc::lower_project(&project).1;
            let found = project.diagnostics.iter();
            for problem in found.filter(|problem| problem.severity == lang::Severity::Error) {
                let file = problem.span.file as usize;
                let text = project.texts.get(file).map_or("", String::as_str);
                let line = lang::LineMap::new(text).line_col(problem.span.start).0;
                let name = project.files.get(file).map(|path| file_name(path)).unwrap_or_default();
                errors.push(format!("{name}, line {line}: {}", problem.message));
            }
        }
        errors
    }

    /// Puts texts in place of what files have, without saving them. `None`
    /// takes a file that was never saved away again.
    pub fn replace(&mut self, changes: Vec<(PathBuf, Option<String>)>) {
        for (path, text) in changes {
            let open = self.open_file.as_deref().is_some_and(|open| same_file(&path, open));
            match text {
                Some(text) if open => self.buffer = text,
                Some(buffer) => {
                    let disk = std::fs::read_to_string(&path).ok();
                    if disk.as_ref() == Some(&buffer) {
                        self.drafts.remove(&path);
                    } else {
                        let saved = disk.unwrap_or_default();
                        self.drafts.insert(path, Draft { buffer, saved });
                    }
                }
                None if open => {
                    self.open_file = None;
                    self.buffer.clear();
                    self.saved.clear();
                }
                None => _ = self.drafts.remove(&path),
            }
        }
        self.refresh();
    }

    // ----- the names in the code --------------------------------------------

    /// What the names mean, and the number of the open file in it.
    pub fn names(&self) -> Option<(&cw_lsp::Project, u32)> {
        let names = self.names.as_ref()?;
        Some((names, names.file(self.open_file.as_deref()?)?))
    }

    /// What can be written at a byte of the buffer, and where the word there
    /// begins.
    pub fn completions(&mut self, offset: usize) -> Option<(usize, Vec<cw_lsp::Completion>)> {
        if let Some(language) = self.language() {
            return self.code_completions(language, offset);
        }
        let (names, file) = self.names()?;
        Some(names.complete(file, &self.buffer, offset))
    }

    /// Where what is at a byte of the buffer is defined.
    pub fn definition(&mut self, offset: usize) -> Option<cw_lsp::Place> {
        if self.language().is_some() {
            return self.code_definition(offset);
        }
        let (names, file) = self.names()?;
        names.definition(file, offset)
    }

    /// The name at a byte of the buffer.
    pub fn name_at(&self, offset: usize) -> Option<(usize, usize)> {
        if self.language().is_some() {
            return self.code_name_at(offset);
        }
        let (names, file) = self.names()?;
        names.index.at(file, offset).map(|used| (used.span.start, used.span.end))
    }

    /// Every place in the open file that means what is at a byte of it.
    pub fn same_name(&self, offset: usize) -> Vec<(usize, usize)> {
        let Some((names, file)) = self.names() else { return Vec::new() };
        let Some(used) = names.index.at(file, offset) else { return Vec::new() };
        let same = names.index.uses_of(&used.target).into_iter();
        same.filter(|used| used.span.file == file)
            .map(|used| (used.span.start, used.span.end))
            .collect()
    }

    /// Every place in the project that means what is at a byte of the
    /// buffer.
    pub fn uses(&mut self, offset: usize) -> Vec<cw_lsp::Place> {
        if self.language().is_some() {
            return self.code_uses(offset);
        }
        let Some(open) = &self.open_file else { return Vec::new() };
        cw_lsp::references(&self.root, open, offset, &|path| self.unsaved_text(path))
    }

    /// What there is to tell about the name at a byte of the buffer, as
    /// Markdown, with what the last simulation says of it.
    pub fn hover(&mut self, offset: usize) -> Option<String> {
        if self.language().is_some() {
            return self.code_hover(offset);
        }
        let (names, file) = self.names()?;
        let hover = names.hover(file, offset)?;
        let mut text = hover.text;
        let Some(about) = hover.about.filter(|_| !self.sim.outdated) else { return Some(text) };
        let plot = self.sim.plot.as_ref();
        if let Some(voltage) = plot.and_then(|plot| plot.op.voltages.get(&about)) {
            text += &format!("\n\nAt rest: `{}`", crate::sim::quantity(*voltage, "V"));
        }
        let parts = self.sim.thermal.iter().flat_map(|thermal| &thermal.parts);
        if let Some(part) = parts.into_iter().find(|part| part.reference == about) {
            let power = crate::sim::quantity(part.power_w, "W");
            text += &format!("\n\nTakes `{power}`, about `{:.0} °C`", part.tj_c);
        }
        Some(text)
    }

    /// The name at a byte of the buffer, or why it cannot be another.
    pub fn renamable(&self, offset: usize) -> Result<String, String> {
        if self.language().is_some() {
            return self.code_renamable(offset);
        }
        let (names, file) = self.names().ok_or("There is no name here")?;
        cw_lsp::renamable(names, file, offset).map(|name| name.0)
    }

    /// Gives what is at a byte of the buffer another name in every file of
    /// the project, without saving them. The cursor stays at the name. Returns
    /// `false` while the language server of another language thinks.
    pub fn rename(&mut self, offset: usize, new: &str) -> Result<bool, String> {
        if self.language().is_some() {
            return self.code_rename(offset, new);
        }
        let open = self.open_file.clone().ok_or("There is no name here")?;
        let edits =
            cw_lsp::rename(&self.root, &open, offset, new, &|path| self.unsaved_text(path))?;
        let mut changes = Vec::new();
        let mut cursor = offset;
        let count: usize = edits.values().map(Vec::len).sum();
        for (path, edits) in edits {
            let path = self.known(&path);
            let text = self.unsaved_text(&path).or_else(|| std::fs::read_to_string(&path).ok());
            let text = text.ok_or_else(|| format!("cannot read {}", file_name(&path)))?;
            if same_file(&path, &open) {
                // By as much as the names before it have grown.
                for (start, end, new) in edits.iter().filter(|edit| edit.0 <= offset) {
                    cursor = if offset <= *end {
                        cursor + start - offset
                    } else {
                        cursor + new.len() + start - end
                    };
                }
            }
            changes.push((path, Some(cw_lsp::apply(&text, &edits))));
        }
        if count > 0 {
            let files = changes.len();
            self.replace(changes);
            self.pending_cursor = Some(cursor);
            self.message = Some(match files {
                1 => format!("Renamed in {count} places, not saved yet"),
                _ => format!("Renamed in {count} places of {files} files, not saved yet"),
            });
        }
        Ok(true)
    }

    /// Opens a file with the cursor at a place in it.
    pub fn go_to_place(&mut self, place: &cw_lsp::Place) {
        self.open_path(self.known(&place.path));
        self.pending_cursor = Some(place.start.min(self.buffer.len()));
    }

    // ----- parts of the libraries -------------------------------------------

    /// The code file a new part goes to: the open one, or else the first of
    /// the project.
    fn file_for_parts(&self) -> Option<PathBuf> {
        let open = self.open_file.clone().filter(|_| self.open_is_ecl());
        open.or_else(|| cw_build::find::entry(&self.root))
    }

    /// Writes a new part into the code, without saving it: `value` is what
    /// it is, `"Timer:NE555P"`, and `letters` what its name begins with.
    /// Returns the name it got.
    pub fn add_part(&mut self, letters: &str, value: &str) -> Result<String, String> {
        let path = self.file_for_parts().ok_or("Open or make a file of code first")?;
        if self.open_file.as_ref() != Some(&path) {
            self.open_path(path);
        }
        let (names, file) = self.names().ok_or("Open or make a file of code first")?;
        let name = names.free_name(letters);
        let at = names.room_for_part(file).min(self.buffer.len());
        let before = if at > 0 && !self.buffer[..at].ends_with('\n') { "\n" } else { "" };
        let mut text = self.buffer.clone();
        text.insert_str(at, &format!("{before}{name} = {value}\n"));
        self.set_buffer(text);
        self.select(Some(name.clone()));
        self.pending_show = Some(at + before.len());
        self.message = Some(format!("Added {name}; connect it in the code"));
        Ok(name)
    }

    /// Changes the size, the format or the holes of the board in the code,
    /// without saving it.
    pub fn shape_board(&mut self, change: &cw_build::shape::Change) {
        let texts: Vec<&str> = self.sources.iter().map(|source| source.text.as_str()).collect();
        let document = self.document.as_ref();
        let changed = document.and_then(|document| cw_build::shape::change(document, &texts, change));
        if let Some((file, text)) = changed {
            let path = self.sources[file].path.clone();
            self.replace(vec![(path, Some(text))]);
        }
    }

    // ----- changes made in the views -----------------------------------------

    /// Changes the code as something in a view was changed, without saving
    /// it. What the code would then have errors by is not done. Returns
    /// whether it is, and else says why.
    pub fn edit_code(&mut self, by: impl FnOnce(&mut cw_build::edit::Editor)) -> bool {
        if self.outdated() {
            self.message = Some("Fix the problems in the code first: the views show an older version".into());
            return false;
        }
        let Some(document) = &self.document else { return false };
        let texts: Vec<&str> = self.sources.iter().map(|source| source.text.as_str()).collect();
        let mut editor = cw_build::edit::Editor::new(document, &texts);
        by(&mut editor);
        let edit: Vec<Changed> = editor
            .finish()
            .into_iter()
            .map(|(file, after)| {
                let Source { path, text } = &self.sources[file];
                Changed { path: path.clone(), before: text.clone(), after }
            })
            .collect();
        if edit.is_empty() {
            return false;
        }
        self.message = None;
        self.replace(edit.iter().map(|one| (one.path.clone(), Some(one.after.clone()))).collect());
        if self.outdated() {
            let error = self.diagnostics.iter().find(|problem| problem.severity == lang::Severity::Error);
            let why = error.map(|error| error.message.clone()).unwrap_or_default();
            self.replace(edit.into_iter().map(|one| (one.path, Some(one.before))).collect());
            self.message = Some(format!("Not done: {why}"));
            return false;
        }
        self.edits.done.push(edit);
        self.edits.undone.clear();
        true
    }

    /// Takes back the last change made in a view, or makes it again.
    pub fn undo_edit(&mut self, again: bool) {
        let Edits { done, undone } = &mut self.edits;
        let (from, to) = if again { (undone, done) } else { (done, undone) };
        let Some(edit) = from.pop() else { return };
        // What was written since then is not to be lost.
        let as_left = |one: &Changed| {
            let text = if again { &one.before } else { &one.after };
            self.sources.iter().any(|source| same_file(&source.path, &one.path) && source.text == *text)
        };
        if !edit.iter().all(as_left) {
            self.edits = Edits::default();
            self.message = Some("The code has been changed since: undo it there".into());
            return;
        }
        let text = |one: &Changed| if again { one.after.clone() } else { one.before.clone() };
        let changes = edit.iter().map(|one| (one.path.clone(), Some(text(one)))).collect();
        to.push(edit);
        self.message = None;
        self.replace(changes);
    }

    /// Takes back the change just made, for good, and says why.
    pub fn refuse_edit(&mut self, why: &str) {
        self.undo_edit(false);
        self.edits.undone.clear();
        self.message = Some(why.into());
    }

    /// What the code calls the sheet of a part of the circuit.
    pub fn on_sheet(&self, part: Option<&cw_doc::Subsheet>) -> cw_build::edit::On {
        use cw_build::edit::On;
        match part {
            None => On::Whole,
            Some(cw_doc::Subsheet::File(number)) => {
                let source = self.sources.get(*number as usize);
                On::File(source.map(|source| file_name(&source.path)).unwrap_or_default())
            }
            Some(cw_doc::Subsheet::Use(prefix)) => {
                // A part of its own tells the path of its circuit.
                let path = self.paths.iter().find_map(|(reference, path)| {
                    path.strip_suffix(reference.strip_prefix(prefix)?)?.strip_suffix('.')
                });
                On::Use(path.unwrap_or(prefix.trim_end_matches('_')).to_string())
            }
        }
    }

    /// The number of the file for what is new on a sheet.
    pub fn file_of_sheet(&self, part: Option<&cw_doc::Subsheet>) -> u32 {
        match part {
            Some(cw_doc::Subsheet::File(number)) => *number,
            _ => 0,
        }
    }

    /// Whether there is something to undo, and to do again.
    pub fn undoable(&self) -> [bool; 2] {
        [!self.edits.done.is_empty(), !self.edits.undone.is_empty()]
    }

    /// What the code can call a net, by its name in the netlist.
    pub fn net_in_code(&self, net: &str) -> Option<String> {
        let (netlist, meanings) = self.nets.as_ref()?;
        meanings.name_of(net, netlist, &self.paths)
    }

    /// The symbols of the parts.
    pub fn library(&self) -> &[cw_kicad::sch::LibSymbol] {
        &self.library
    }

    /// The net a pin is on, by the reference of its part and its number.
    pub fn net_of_pin(&self, part: &str, number: &str) -> Option<String> {
        let (netlist, _) = self.nets.as_ref()?;
        let symbol = netlist.symbols.iter().find(|symbol| cw_thermal::reference_of(symbol) == part)?;
        let on = |net: &&cw_netlist::Net| {
            net.pins.iter().any(|pin| pin.symbol == symbol.uuid && pin.number == number)
        };
        netlist.nets.iter().find(on).map(|net| net.name.clone())
    }

    /// What is connected: the pins and the name of each net with several of
    /// them, `without` some pins; and whether those are on nets of their own.
    fn connections(&self, without: &BTreeSet<(String, String)>) -> (BTreeSet<BTreeSet<(String, String)>>, bool) {
        let mut all = BTreeSet::new();
        let mut alone = true;
        let Some((netlist, _)) = &self.nets else { return (all, alone) };
        let parts: BTreeMap<Uuid, String> =
            netlist.symbols.iter().map(|symbol| (symbol.uuid, cw_thermal::reference_of(symbol))).collect();
        for net in &netlist.nets {
            let pins = net.pins.iter().filter_map(|pin| Some((parts.get(&pin.symbol)?.clone(), pin.number.clone())));
            let mut pins: BTreeSet<_> = pins.filter(|pin| self.paths.contains_key(&pin.0)).collect();
            let name = self.net_in_code(&net.name).filter(|name| !name.contains('.'));
            pins.extend(name.map(|name| (String::new(), name)));
            let count = pins.len();
            pins.retain(|pin| !without.contains(pin));
            alone &= pins.len() == count || pins.is_empty();
            if pins.len() > 1 {
                all.insert(pins);
            }
        }
        (all, alone)
    }

    /// Takes a pin off its net, with those that are at the same place of the
    /// symbol. Everything else has to stay connected as it is.
    pub fn disconnect(&mut self, part: &str, number: &str) -> bool {
        let Some(path) = self.paths.get(part).cloned() else { return false };
        let found = self.symbols().find(|symbol| cw_thermal::reference_of(symbol) == part);
        let kind = found.and_then(|symbol| self.library.iter().find(|kind| kind.lib_id == symbol.lib_id));
        let Some(kind) = kind else { return false };
        let place = |number: &str| kind.pins.iter().find(|pin| pin.number == number).map(|pin| pin.at.position);
        let pins = cw_doc::symbol_pins(kind);
        let here = place(number);
        let mut off: BTreeSet<usize> = (0..pins.len()).filter(|pin| place(&pins[*pin].0) == here).collect();
        let these = |off: &BTreeSet<usize>| -> BTreeSet<(String, String)> {
            off.iter().map(|pin| (part.to_string(), pins[*pin].0.clone())).collect()
        };
        if self.connections(&these(&off)).1 {
            self.message = Some(format!("{path}.{number} is not connected"));
            return false;
        }
        const ELSEWHERE: &str = "Not done: this is connected in a way that only the code can change";
        let nets = self.nets.clone();
        let done = self.edit_code(|code| code.disconnect(&path, &pins, &mut off));
        if !done {
            self.message.get_or_insert_with(|| ELSEWHERE.into());
            return false;
        }
        let these = these(&off);
        let after = self.connections(&these);
        let now = std::mem::replace(&mut self.nets, nets);
        let before = self.connections(&these).0;
        self.nets = now;
        if !after.1 || after.0 != before {
            self.refuse_edit(ELSEWHERE);
            return false;
        }
        true
    }

    /// Whether the design defines a kind of part of this name.
    pub fn has_kind(&self, name: &str) -> bool {
        let items = self.document.iter().flat_map(|document| &document.items);
        items.into_iter().any(|item| matches!(item, lang::ast::Item::Part(part) if part.name.name == name))
    }

    /// Writes a new kind of part, `part … { }`, into the project's file of
    /// parts and imports that where parts are used, without saving either.
    pub fn add_kind(&mut self, name: &str, code: &str) -> Result<(), String> {
        let path = self.file_for_parts().ok_or("Open or make a file of code first")?;
        let parts = self.root.join(PARTS_FILE);
        let known = self.text_of(&parts).unwrap_or_default();
        let defined = |text: &str| {
            let (document, _, _) = lang::parse(text);
            document.items.iter().any(|item| matches!(item, lang::ast::Item::Part(part) if part.name.name == name))
        };
        let user = self.text_of(&path).unwrap_or_default();
        if defined(&known) || defined(&user) {
            return Err(format!("There is a part {name} already"));
        }
        let gap = if known.trim().is_empty() { "" } else { "\n" };
        let mut text = known;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text += &format!("{gap}{code}");
        // By itself, so that a mistake elsewhere is no matter here.
        let (document, problems, _) = lang::parse(&text);
        if let Some(problem) = problems.first() {
            return Err(problem.message.clone());
        }
        cw_doc::lower_unrouted(&document).map_err(|error| error.message)?;
        let mut changes = vec![(parts.clone(), Some(text))];
        let imported = self.sources.iter().any(|source| same_file(&source.path, &parts));
        if !imported && !same_file(&path, &parts) {
            changes.push((path.clone(), Some(with_import(&user, &way_to(&path, &self.root)))));
        }
        self.replace(changes);
        self.message = Some(format!("{name} is in {PARTS_FILE}, not saved yet"));
        Ok(())
    }

    /// A path as the file tree writes it, for one that may write it
    /// otherwise.
    fn known(&self, path: &Path) -> PathBuf {
        fn find(entries: &[FileEntry], path: &Path) -> Option<PathBuf> {
            entries.iter().find_map(|entry| match entry.is_dir {
                true => find(&entry.children, path),
                false => same_file(&entry.path, path).then(|| entry.path.clone()),
            })
        }
        let mut open = self.open_file.iter().chain(self.drafts.keys());
        let open = open.find(|open| same_file(open, path)).cloned();
        open.or_else(|| find(&self.tree, path)).unwrap_or_else(|| path.to_path_buf())
    }

    /// Creates an empty `.ecl` file in the project and opens it.
    pub fn create_file(&mut self, name: &str) {
        let name = name.trim();
        let mut path = self.root.join(name);
        if name.is_empty() || !path.starts_with(&self.root) || name.contains("..") {
            self.message = Some(format!("\"{name}\" is not a file name"));
            return;
        }
        if path.extension().is_none() {
            path.set_extension("ecl");
        }
        match std::fs::File::create_new(&path) {
            Ok(_) => {
                self.rescan();
                self.open_path(path);
            }
            Err(error) => self.message = Some(cannot("create", &path, &error)),
        }
    }

    fn watch(&mut self, mut files: Vec<PathBuf>) {
        if let Some(entry) = self.sources.first() {
            files.extend(rules::watched(&entry.path));
            files.extend(behaviours::watched(&entry.path));
            files.push(entry.path.with_file_name(lang::ast::KICAD_RULES));
            files.extend(lang::stackups::watched(entry.path.parent().unwrap_or(&self.root)));
        }
        files.extend(self.open_file.clone());
        files.extend(self.pcb.file.clone());
        files.sort();
        files.dedup();
        self.watched = files.into_iter().map(|path| (path.clone(), modified(&path))).collect();
    }

    fn rewatch(&mut self, path: &Path) {
        for watched in &mut self.watched {
            if watched.0 == path {
                watched.1 = modified(path);
            }
        }
    }

    /// Puts a suggested rule of the linter in force, as the user was shown
    /// it, or deletes it.
    pub fn decide(&mut self, name: &str, approve: bool) {
        let Some(entry) = self.sources.first().map(|source| source.path.clone()) else { return };
        let Some((suggestion, _)) = self.suggested.iter().find(|one| one.0.name == name) else { return };
        let done = match approve {
            true => rules::approve(&entry, name, Some(&suggestion.text)),
            false => rules::reject(&entry, name),
        };
        self.message = done.err();
        self.refresh();
    }

    /// Takes a suggested model of a chip into use, as the user was shown it,
    /// with a line in the code for each such chip, or deletes it.
    pub fn decide_model(&mut self, name: &str, approve: bool) {
        let Some(entry) = self.sources.first().map(|source| source.path.clone()) else { return };
        let Some(draft) = self.models.iter().find(|draft| draft.name == name) else { return };
        let done = match approve {
            true => behaviours::approve(&entry, name, Some(&draft.text)),
            false => behaviours::reject(&entry, name),
        };
        let approved = approve && done.is_ok();
        self.message = done.err();
        self.refresh();
        if !approved {
            return;
        }
        let lowered = self.document.as_ref().and_then(|document| cw_doc::lower_unrouted(document).ok());
        let lines = lowered.map(|lowered| behaviours::lines(&lowered, name)).unwrap_or_default();
        if !lines.is_empty() {
            self.edit_code(|editor| lines.into_iter().for_each(|line| editor.append(line)));
        }
    }

    /// Takes in what other programs have changed on disk. An open file with
    /// unsaved changes is left alone, with a word about it. Returns whether
    /// anything had changed.
    pub fn check_disk(&mut self) -> bool {
        let changed: Vec<PathBuf> = self
            .watched
            .iter()
            .filter(|(path, seen)| modified(path) != *seen)
            .map(|watched| watched.0.clone())
            .collect();
        for path in &changed {
            self.rewatch(path);
        }
        if let Some(path) = changed.iter().find(|path| self.open_file.as_ref() == Some(path))
            && let Ok(text) = std::fs::read_to_string(path) {
                if text == self.saved {
                    // Touched, not changed.
                } else if self.dirty() {
                    self.message = Some(format!(
                        "{} changed on disk; saving will replace that version",
                        file_name(path)
                    ));
                } else {
                    self.buffer = text.clone();
                    self.saved = text;
                }
            }
        if let Some(board) = self.pcb.file.clone().filter(|board| changed.contains(board)) {
            self.load_board(&board);
        }
        let mut folders = self.sources.first().map(|entry| rules::watched(&entry.path)).unwrap_or_default();
        folders.extend(self.sources.first().map(|entry| behaviours::watched(&entry.path)).unwrap_or_default());
        folders.extend(lang::stackups::watched(&self.root));
        let of_rules = |path: &PathBuf| has_extension(path, "toml") || folders.contains(path);
        if changed.iter().any(|path| has_extension(path, "ecl") || of_rules(path)) {
            self.refresh();
        }
        !changed.is_empty()
    }

    fn symbols(&self) -> impl Iterator<Item = &SymbolInstance> {
        self.schematic.iter().flat_map(|schematic| &schematic.items).filter_map(|item| match item {
            Item::Symbol(symbol) => Some(symbol),
            _ => None,
        })
    }

    /// The reference of symbol `uuid`.
    pub fn reference_of(&self, uuid: &Uuid) -> Option<String> {
        self.symbols().find(|symbol| symbol.uuid == *uuid).map(cw_thermal::reference_of)
    }

    /// Picks a part in every view, and shows its place in the code.
    pub fn select(&mut self, reference: Option<String>) {
        let span = reference.as_ref().and_then(|reference| {
            let symbol = self
                .symbols()
                .find(|symbol| cw_thermal::reference_of(symbol) == *reference)?;
            self.source_of(symbol)
        });
        if let Some(span) = span {
            self.go_to(span);
        }
        self.selected = reference;
        self.selected_net = None;
        // Until the cursor is there.
        self.focus = Default::default();
        self.light();
        self.aim_left = true;
        self.take_aim();
    }

    /// The parts that the views are to look at, and a number that is another
    /// one each time the user picks some.
    pub fn aim(&self) -> (u64, &BTreeSet<String>) {
        (self.aims, &self.aim)
    }

    /// Notes what the user has just picked. The parts of what the cursor is
    /// on count, and the part of a pin.
    fn take_aim(&mut self) {
        let parts: BTreeSet<String> = match &self.selected {
            Some(part) => BTreeSet::from([part.clone()]),
            None if !self.focus.parts.is_empty() => self.focus.parts.clone(),
            None => self.focus.pins.iter().map(|pin| pin.0.clone()).collect(),
        };
        if parts.is_empty() {
            self.aim_left = true;
        } else if self.aim_left || parts != self.aim {
            self.aim = parts;
            self.aims += 1;
            self.aim_left = false;
        }
    }

    /// The net that a wire, a junction or a name on the whole sheet is of.
    pub fn net_of(&self, uuid: &Uuid) -> Option<String> {
        self.nets.as_ref().and_then(|(netlist, _)| net_of(netlist, uuid))
    }

    /// Points out a net, by its name in the netlist, with lines between the
    /// pieces that only their names join.
    pub fn select_net(&mut self, name: String) {
        self.selected = None;
        self.selected_net = Some(name);
        self.focus = Default::default();
        self.light();
    }

    /// Picks a part and puts the cursor in its code, to write there. Returns
    /// whether it has any.
    pub fn edit(&mut self, reference: &str) -> bool {
        self.pending_show = None;
        self.select(Some(reference.to_string()));
        self.pending_cursor = self.pending_show.take();
        self.pending_cursor.is_some()
    }

    // ----- parts of the circuit ---------------------------------------------

    /// What to call a part of the circuit.
    pub fn section_name(&self, section: &cw_doc::Section) -> String {
        match &section.part {
            cw_doc::Subsheet::File(number) => {
                let source = self.sources.get(*number as usize);
                source.map_or_else(|| "This file".into(), |source| file_name(&source.path))
            }
            cw_doc::Subsheet::Use(_) => section.name.clone(),
        }
    }

    /// The sheet of a part of the circuit; `None` when there is no such part
    /// any more.
    pub fn sheet(&mut self, part: &cw_doc::Subsheet) -> Option<Arc<PartSheet>> {
        if let Some(sheet) = self.sheets.get(part) {
            return Some(sheet.clone());
        }
        let section = self.sections.iter().find(|section| section.part == *part)?;
        let (netlist, _) = self.nets.as_ref()?;
        let sheet = cw_doc::draw_section(self.shown.as_ref()?, part, &section.parts, netlist).ok()?;
        let drawing = Drawing::new(&sheet.schematic, &self.library);
        let sheet = PartSheet { schematic: sheet.schematic, drawing, netlist: sheet.netlist, put: sheet.put };
        let sheet = Arc::new(sheet);
        self.sheets.insert(part.clone(), sheet.clone());
        Some(sheet)
    }

    /// What the views point out, on the sheet of a part of the circuit.
    pub fn lit_on(&self, sheet: &PartSheet) -> Highlight {
        self.highlight(&sheet.netlist)
    }

    fn highlight(&self, netlist: &cw_netlist::Netlist) -> Highlight {
        let part = self.selected.as_deref();
        match &self.selected_net {
            Some(net) => Highlight::with_net(&self.focus, part, net, netlist),
            None => Highlight::new(&self.focus, part, netlist),
        }
    }

    // ----- what the views point out -----------------------------------------

    /// What the views point out.
    pub fn lit(&self) -> &Highlight {
        &self.lit
    }

    /// Tells where the cursor is in the buffer. The views show what is
    /// there; a part picked in a view is let go when the user, `by_hand`,
    /// moves on from it.
    pub fn cursor_at(&mut self, offset: usize, by_hand: bool) {
        let Some(open) = self.open_file.clone() else { return };
        let here = Some((open, offset));
        if self.cursor == here {
            // They went there by a command, such as to a definition.
            if by_hand && !std::mem::replace(&mut self.cursor_by_hand, true) {
                self.take_aim();
            }
            return;
        }
        self.cursor = here;
        self.cursor_by_hand = by_hand;
        self.look();
        if by_hand && self.selected.as_ref().is_some_and(|part| !self.focus.parts.contains(part)) {
            self.selected = None;
            self.light();
        }
        if by_hand && self.selected_net.take().is_some() {
            self.light();
        }
        if by_hand {
            self.take_aim();
        }
    }

    /// Finds what is at the cursor.
    fn look(&mut self) {
        let offset = self.cursor.as_ref().filter(|at| self.open_file.as_ref() == Some(&at.0));
        let offset = offset.map(|at| at.1);
        let references: Vec<String> = self.symbols().map(cw_thermal::reference_of).collect();
        let focus = offset.zip(self.names()).zip(self.nets.as_ref()).map(
            |((offset, (names, file)), (_, meanings))| {
                // The wires are where they were in the last sound code.
                match self.outdated() && names.index.at(file, offset).is_none() {
                    true => Default::default(),
                    false => names.focus(file, offset, meanings, &references),
                }
            },
        );
        self.focus = focus.unwrap_or_default();
        self.light();
    }

    fn light(&mut self) {
        let nets = self.schematic.as_ref().and(self.nets.as_ref());
        let lit = nets.map(|(netlist, _)| self.highlight(netlist));
        self.lit = lit.unwrap_or_default();
    }

    /// The code that places `symbol`, unless it has changed since the views
    /// were last brought up to date.
    fn source_of(&self, symbol: &SymbolInstance) -> Option<lang::Span> {
        let source = symbol.source?;
        let text = match self.sources.get(source.file as usize) {
            Some(file) => &file.text,
            None => &self.buffer,
        };
        // `U1_R1` is called `R1` in its circuit's code.
        let name = cw_thermal::reference_of(symbol);
        let written = text.get(source.start..source.end)?;
        let word = |c: char| !c.is_alphanumeric() && c != '_';
        let first = written.split(word).next()?;
        (name == first || name.ends_with(&format!("_{first}")))
            .then(|| lang::Span::new(source.start, source.end).in_file(source.file))
    }

    /// The 0-based line of the open file that places symbol `uuid`. `None`
    /// when it comes from another file or its line is gone.
    pub fn line_of_symbol(&self, uuid: &Uuid) -> Option<usize> {
        let symbol = self.symbols().find(|symbol| symbol.uuid == *uuid)?;
        let span = self.source_of(symbol).filter(|span| self.is_here(*span))?;
        self.line_map.line_col(span.start).0.checked_sub(1)
    }

    /// The diagnostic for a given byte offset, if any.
    pub fn diagnostic_at(&self, offset: usize) -> Option<&Diagnostic> {
        self.diagnostics
            .iter()
            .find(|d| offset >= d.span.start && offset < d.span.end)
    }

    /// All diagnostics, sorted by byte offset.
    pub fn sorted_diagnostics(&self) -> Vec<&Diagnostic> {
        let mut diags: Vec<_> = self.diagnostics.iter().collect();
        diags.sort_by_key(|d| d.span.start);
        diags
    }

    /// The connections of the board that have no track, once it is routed:
    /// how many, and the names of their nets.
    pub fn without_track(&self) -> (usize, Vec<String>) {
        let Some(board) = self.pcb.board.as_ref().filter(|_| !self.routing()) else { return (0, Vec::new()) };
        let mut nets: Vec<String> = Vec::new();
        for rat in &self.pcb.rats {
            let name = board.net_name(rat.net).to_string();
            if !nets.contains(&name) {
                nets.push(name);
            }
        }
        (self.pcb.rats.len(), nets)
    }

    /// Has KiCad check the design on show, or as soon as it is routed.
    /// `wake` is called when it is done.
    pub fn check_with_kicad(&mut self, wake: impl FnOnce() + Send + 'static) {
        if self.kicad.running().is_some() {
            return;
        }
        self.kicad.waiting = self.routing();
        if self.kicad.waiting {
            return;
        }
        match (self.design(), self.first_file().map(Path::to_path_buf)) {
            (Ok(lowered), Some(entry)) => self.kicad.start(lowered, &entry, &self.sources, wake),
            (Err(why), _) => self.kicad.refuse(why, &self.sources),
            (_, None) => self.kicad.refuse("There is no code to check", &self.sources),
        }
    }

    /// The design on show, with the board's tracks, or why there is none.
    pub fn design(&self) -> Result<cw_doc::Lowered, &'static str> {
        let Some(document) = &self.document else { return Err("There is no code to build") };
        if self.outdated() {
            return Err("Fix the problems in the code first");
        }
        if self.routing() {
            return Err("The board is still being routed");
        }
        let lowered = cw_doc::lower_unrouted(document);
        let mut lowered = lowered.map_err(|_| "Fix the problems in the code first")?;
        // One opened from a file is not the code's.
        if self.pcb.file.is_none() && self.pcb.board.is_some() {
            lowered.board.clone_from(&self.pcb.board);
        }
        Ok(lowered)
    }

    /// Whether something in the code runs: firmware, or an FPGA's design.
    pub fn has_programs(&self) -> bool {
        let items = self.document.iter().flat_map(|document| &document.items);
        items.into_iter().any(|item| matches!(item, lang::ast::Item::Firmware(_) | lang::ast::Item::Fpga(_)))
    }

    /// Whether the code has a design for an FPGA.
    pub fn has_designs(&self) -> bool {
        let items = self.document.iter().flat_map(|document| &document.items);
        items.into_iter().any(|item| matches!(item, lang::ast::Item::Fpga(_)))
    }

    /// Gives a chip a program: the file `have`, or files to start from. The
    /// project then has both, electronics and firmware.
    pub fn add_program(&mut self, chip: &cw_build::program::Chip, have: Option<&Path>) {
        let lowered = match &self.document {
            Some(document) if !self.outdated() => cw_doc::lower_unrouted(document).ok(),
            _ => None,
        };
        let root = self.first_file().and_then(Path::parent).map(Path::to_path_buf);
        let (Some(lowered), Some(root)) = (lowered, root) else {
            self.message = Some("Fix the problems in the code first".into());
            return;
        };
        let added = match cw_build::program::add(&lowered, chip, &root, have) {
            Ok(added) => added,
            Err(why) => {
                self.message = Some(why);
                return;
            }
        };
        if !self.edit_code(|editor| editor.append(added.code)) {
            return;
        }
        self.message = match cw_build::program::write(&root, &added.files) {
            Ok(_) => Some(added.told),
            Err(why) => Some(why),
        };
        self.rescan();
        // Its files are there now.
        self.refresh();
    }

    /// Takes the program of a chip out of the code. Its files stay.
    pub fn remove_program(&mut self, chip: &cw_build::program::Chip) {
        let Some(document) = self.document.clone() else { return };
        let mut tests = 0;
        if self.edit_code(|editor| tests = cw_build::program::remove(editor, &document, chip)) {
            let left = match tests {
                0 => String::new(),
                1 => "; one test still needs it".into(),
                tests => format!("; {tests} tests still need it"),
            };
            self.message = Some(format!("{} has no program in the code now. Its files stay{left}", chip.name));
        }
    }

    /// Finds on a thread how fast the designs of the FPGAs are. Returns
    /// whether it does.
    pub fn check_timing(&mut self, ctx: &eframe::egui::Context) -> bool {
        if self.live.timing.runs() {
            return true;
        }
        let lowered = match &self.document {
            Some(document) if !self.outdated() => cw_doc::lower_unrouted(document).ok(),
            _ => None,
        };
        let Some(lowered) = lowered else {
            self.message = Some("Fix the problems in the code before checking the timing".into());
            return false;
        };
        if !lowered.fpgas.iter().any(|fpga| !fpga.sources.is_empty()) {
            self.message = Some("No timing to check: the code has no fpga block with a `source`".into());
            return false;
        }
        self.message = None;
        self.timed_with = self.sources.clone();
        let texts = self.sources.iter().map(|source| source.text.clone()).collect();
        self.live.timing.start(ctx, lowered, texts);
        true
    }

    /// Takes in what the check of the timing found. Problems of code that has
    /// changed since would be at wrong places.
    pub fn poll_timing(&mut self) {
        let found = self.live.timing.poll();
        if self.timed_with == self.sources && !self.outdated() {
            self.diagnostics.extend(found);
        }
    }

    /// Runs the firmware of the design on show, from its beginning.
    pub fn run_live(&mut self) {
        let lowered = match &self.document {
            Some(document) if !self.outdated() => cw_doc::lower_unrouted(document).ok(),
            _ => None,
        };
        let Some(lowered) = lowered else {
            self.message = Some("Fix the problems in the code before running its firmware".into());
            return;
        };
        if cw_build::firmware::chips(&lowered).is_empty() {
            self.message = Some("The code names no program that runs: write  firmware U1 \"build/app.elf\", or an fpga block with a design in Verilog or VHDL".into());
            return;
        }
        self.message = None;
        self.live.start(lowered);
        self.live_with = self.sources.clone();
    }

    /// Simulates the design on show, by the settings.
    pub fn simulate(&mut self, settings: cw_build::Settings) {
        let lowered = match &self.document {
            Some(document) if !self.outdated() => cw_doc::lower_unrouted(document).ok(),
            _ => None,
        };
        let (Some(lowered), Some(document)) = (lowered, &self.document) else {
            self.message = Some("Fix the problems in the code before simulating".into());
            return;
        };
        self.message = None;
        self.sim.start(lowered, crate::sim::analyses_of(document), settings);
        self.simulated = self.sources.clone();
    }
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension().is_some_and(|e| e == extension)
}

/// The last part of a path, for messages.
pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

fn cannot(what: &str, path: &Path, error: &std::io::Error) -> String {
    format!("cannot {what} {}: {error}", file_name(path))
}

/// Writes a file, and makes its folder if that is new as well.
fn write_file(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)?;
    }
    std::fs::write(path, text)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
}

/// Whether two paths are of one file, however they are written.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}

/// Whether two boards are the same but for the UUIDs, which lowering makes
/// up anew every time.
pub(crate) fn same_board(a: &cw_pcb::Board, b: &cw_pcb::Board) -> bool {
    let plain = |board: &cw_pcb::Board| {
        let mut board = board.clone();
        for footprint in &mut board.footprints {
            footprint.uuid.clear();
            for pad in &mut footprint.pads {
                pad.footprint.clear();
            }
        }
        board
    };
    plain(a) == plain(b)
}

/// Whether two boards look the same, whatever their nets are called: one
/// without a name has another at each lowering.
pub(crate) fn same_look(a: &cw_pcb::Board, b: &cw_pcb::Board) -> bool {
    let bare = |board: &cw_pcb::Board| {
        let mut board = board.clone();
        board.nets.clear();
        let pads = board.footprints.iter_mut().flat_map(|part| &mut part.pads).map(|pad| &mut pad.net);
        let copper = board.segments.iter_mut().map(|track| &mut track.net);
        let copper = copper.chain(board.vias.iter_mut().map(|via| &mut via.net));
        let copper = copper.chain(board.zones.iter_mut().map(|zone| &mut zone.net));
        pads.chain(copper).for_each(|net| *net = 0);
        board
    };
    same_board(&bare(a), &bare(b))
}

/// Scans a directory recursively, up to `depth` levels.
fn scan_dir(path: &Path, depth: usize) -> Vec<FileEntry> {
    let mut entries = Vec::new();
    if depth > 3 {
        return entries;
    }
    let Ok(rd) = std::fs::read_dir(path) else {
        return entries;
    };
    let mut paths: Vec<_> = rd.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Skip hidden files and common non-project dirs.
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        let is_dir = p.is_dir();
        let children = if is_dir { scan_dir(&p, depth + 1) } else { Vec::new() };
        entries.push(FileEntry { path: p, is_dir, children });
    }
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOARD: &str = r#"
project "sketch" {
    simulate {
        analysis dc
    }
}

VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402

VCC -- R1.pin1
R1.pin2 -- R2.pin1
R2.pin2 -- GND

net n1 { R1.pin2  R2.pin1 }

board "demo" {
    stackup 2 {
        layer F.Cu { thickness = 35um }
        layer B.Cu { thickness = 35um }
    }
    rules { clearance 199um  track_width 250um }
    place R1 at (10, 10) on F.Cu rot = 90
    place R2 at (30, 10) on F.Cu rot = 90
    route {
        n1 width = 250um
    }
}
"#;

    /// A project directory holding `main.ecl` with `text`, opened.
    fn open_project(text: &str) -> (PathBuf, Workbench) {
        let dir = std::env::temp_dir().join(format!("wb-live-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ecl"), text).unwrap();
        let workbench = Workbench::open(dir.clone());
        (dir, workbench)
    }

    fn references(workbench: &Workbench) -> Vec<String> {
        workbench.symbols().map(cw_thermal::reference_of).collect()
    }

    /// Writes `text` as another program would, later than the last look.
    fn write_later(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(SystemTime::now() + std::time::Duration::from_secs(5)).unwrap();
    }

    fn scratch() -> Workbench {
        Workbench::empty(std::env::temp_dir())
    }

    #[test]
    fn a_sound_buffer_produces_a_schematic() {
        let mut workbench = scratch();
        workbench.set_buffer("R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\nR1.pin1 -- R2.pin1\n".into());
        assert!(workbench.diagnostics.is_empty(), "{:?}", workbench.diagnostics);
        assert_eq!(references(&workbench), ["R1", "R2"]);
        assert!(workbench.drawing.is_some());
    }

    #[test]
    fn a_broken_buffer_produces_a_diagnostic() {
        let mut workbench = scratch();
        workbench.set_buffer("R1 = = =\n".into());
        assert!(workbench.outdated());
        assert!(workbench.schematic.is_none());
    }

    /// `BOARD` with so many parts that routing them takes a while.
    fn large() -> String {
        let mut code = String::from("VCC = 5V\n");
        let mut board = String::from("board {\n");
        for i in 1..60 {
            code += &format!("R{i} = 1k\nn{} -- R{i} -- n{}\n", i * 7 % 23, i * 5 % 19);
            board += &format!("place R{i} at {}, {}\n", i % 10 * 6, i / 10 * 14);
        }
        format!("{code}{board}route all 0.25mm\n}}\n")
    }

    fn settle(workbench: &mut Workbench) {
        while workbench.poll_routing() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_large_board_is_routed_while_the_user_goes_on() {
        let mut workbench = scratch();
        let begun = std::time::Instant::now();
        workbench.set_buffer(large());
        assert!(!workbench.outdated(), "{:?}", workbench.diagnostics);
        assert!(workbench.routing(), "it was done in {:?}", begun.elapsed());
        assert!(!workbench.pcb.rats.is_empty() && workbench.pcb.violations.is_empty());
        settle(&mut workbench);
        let tracks = |w: &Workbench| w.pcb.board.as_ref().unwrap().segments.clone();
        let routed = tracks(&workbench);
        assert!(!routed.is_empty());

        // An edit that leaves the board as it is leaves its tracks too.
        workbench.set_buffer(large() + "# a word\n");
        assert!(!workbench.routing());
        assert_eq!(tracks(&workbench), routed);

        // One that does not gets new ones, not those of the last board.
        workbench.set_buffer(large());
        workbench.set_buffer(large().replace("place R1 at 6, 0", "place R1 at 7, -8"));
        workbench.set_buffer(BOARD.into());
        settle(&mut workbench);
        assert_eq!(workbench.pcb.board.as_ref().unwrap().footprints.len(), 2);
    }

    #[test]
    fn a_part_is_added_among_the_others_and_shown() {
        let (dir, mut workbench) = open_project("VCC = 5V\nR1 = 1k\n\nVCC -- R1 -- GND\n");
        assert_eq!(workbench.add_part("R", "resistor 10k").unwrap(), "R2");
        assert_eq!(workbench.buffer, "VCC = 5V\nR1 = 1k\nR2 = resistor 10k\n\nVCC -- R1 -- GND\n");
        assert!(workbench.dirty() && !workbench.outdated(), "{:?}", workbench.diagnostics);
        assert!(references(&workbench).contains(&"R2".to_string()));
        assert_eq!(workbench.selected.as_deref(), Some("R2"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_new_kind_goes_to_the_file_of_parts_which_is_imported_once() {
        let (dir, mut workbench) = open_project("# Mine\nVCC = 5V\nR1 = 1k\nVCC -- R1 -- GND\n");
        workbench.add_kind("chip", "part chip {\n    pins 1 A, 2 B\n}\n").unwrap();
        assert!(workbench.buffer.starts_with("# Mine\n\nimport \"parts.ecl\"\n\nVCC"), "{}", workbench.buffer);
        workbench.add_kind("other", "part other {\n    pins 1 A\n}\n").unwrap();
        assert_eq!(workbench.buffer.matches("import").count(), 1);
        assert_eq!(workbench.add_part("U", "chip").unwrap(), "U1");
        assert!(!workbench.outdated(), "{:?}", workbench.diagnostics);
        assert!(references(&workbench).contains(&"U1".to_string()));
        // Nothing is on the disk until the user saves.
        assert!(!dir.join(PARTS_FILE).exists());
        workbench.save_all().unwrap();
        let text = std::fs::read_to_string(dir.join(PARTS_FILE)).unwrap();
        assert_eq!(text.matches("part ").count(), 2);
        let again = workbench.add_kind("chip", "part chip {\n    pins 1 A\n}\n");
        assert!(again.unwrap_err().contains("already"));
        assert!(workbench.add_kind("bad", "part bad {\n    nonsense\n}\n").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_import_joins_the_others() {
        assert_eq!(with_import("", "p.ecl"), "import \"p.ecl\"\n");
        assert_eq!(with_import("R1 = 1k\n", "p.ecl"), "import \"p.ecl\"\n\nR1 = 1k\n");
        assert_eq!(with_import("import \"a.ecl\"\nR1 = 1k", "p.ecl"), "import \"a.ecl\"\nimport \"p.ecl\"\nR1 = 1k");
        assert_eq!(way_to(Path::new("/x/lib/a.ecl"), Path::new("/x")), "../parts.ecl");
    }

    #[test]
    fn a_half_typed_line_keeps_the_last_good_views() {
        let mut workbench = scratch();
        workbench.set_buffer(BOARD.into());
        workbench.set_buffer(format!("{BOARD}\nR3 = "));
        assert!(workbench.outdated());
        assert_eq!(references(&workbench).iter().filter(|r| r.starts_with('R')).count(), 2);
        assert!(workbench.pcb.board.is_some());
    }

    #[test]
    fn another_file_with_problems_does_not_show_the_last_one() {
        let (dir, mut workbench) = open_project(BOARD);
        std::fs::write(dir.join("bad.ecl"), "R1 = = =\n").unwrap();
        workbench.open_path(dir.join("bad.ecl"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(workbench.schematic.is_none());
        assert!(workbench.pcb.board.is_none());
    }

    #[test]
    fn a_short_on_a_board_file_is_reported() {
        let dir = std::env::temp_dir().join(format!("short-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let pad = |net| cw_pcb::Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
            number: "1".into(),
            smd: true,
            shape: cw_pcb::PadShape::Rect,
            at: [0.0, 0.0],
            rotation: 0.0,
            size: [2.0, 2.0],
            layers: vec![cw_pcb::Layer::Fcu],
            drill: None,
            net,
            footprint: String::new(),
        };
        let part = |reference: &str, x: f64, net| cw_pcb::Footprint {
            windows: Vec::new(),
            library_id: "R".into(),
            reference: reference.into(),
            uuid: reference.into(),
            at: [x, 0.0],
            rotation: 0.0,
            layer: cw_pcb::Layer::Fcu,
            pads: vec![pad(net)],
            models: Vec::new(),
            keepouts: Vec::new(),
        };
        let net = |index: usize, name: &str| cw_pcb::Net { index, name: name.into() };
        let board = cw_pcb::Board {
            nets: vec![net(0, ""), net(1, "A"), net(2, "B")],
            footprints: vec![part("R1", 0.0, 1), part("R2", 1.0, 2)],
            thickness: 1.6,
            ..Default::default()
        };
        let path = dir.join("b.kicad_pcb");
        std::fs::write(&path, cw_pcb::write_board(&board)).unwrap();
        let mut workbench = Workbench::empty(dir.clone());
        workbench.open_path(path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(workbench.pcb.violations.len(), 1, "{:?}", workbench.message);
        assert!(workbench.pcb.violations[0].contains("R1"));
    }

    /// A project of a main file that uses a circuit of `filters.ecl`.
    fn two_files() -> (PathBuf, Workbench) {
        let dir = std::env::temp_dir().join(format!("files-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let main = "import \"filters.ecl\" as f\nVCC = 5V\nU1 = f.low { in = VCC }\n";
        std::fs::write(dir.join("main.ecl"), main).unwrap();
        std::fs::write(
            dir.join("filters.ecl"),
            "circuit low {\n input in\n R1 = 1k\n in -- R1 -- GND\n}\nR9 = 9k\n",
        )
        .unwrap();
        let workbench = Workbench::open(dir.clone());
        assert!(workbench.diagnostics.is_empty(), "{:?}", workbench.diagnostics);
        (dir, workbench)
    }

    #[test]
    fn a_module_is_edited_with_the_whole_circuit_in_view() {
        let (dir, mut workbench) = two_files();
        let references = |workbench: &Workbench| {
            let parts = workbench.symbols().map(cw_thermal::reference_of);
            parts.filter(|name| name.len() < 9).collect::<Vec<_>>()
        };
        assert_eq!(references(&workbench), ["U1_R1"]);
        assert_eq!(workbench.entry(), None);

        workbench.open_path(dir.join("filters.ecl"));
        assert_eq!(references(&workbench), ["U1_R1"], "not the module by itself");
        assert_eq!(workbench.entry().map(file_name).as_deref(), Some("main.ecl"));
        // An edit shows at once, saved or not, also from the main file.
        workbench.set_buffer(workbench.buffer.replace("R1 = 1k", "R1 = 2k\n R2 = 3k\n in -- R2 -- GND"));
        assert_eq!(references(&workbench), ["U1_R1", "U1_R2"]);
        workbench.open_path(dir.join("main.ecl"));
        assert_eq!(references(&workbench), ["U1_R1", "U1_R2"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_nothing_imports_is_a_circuit_of_its_own() {
        let (dir, mut workbench) = two_files();
        std::fs::write(dir.join("other.ecl"), "R5 = 1k\n").unwrap();
        workbench.open_path(dir.join("other.ecl"));
        assert_eq!(workbench.symbols().map(cw_thermal::reference_of).collect::<Vec<_>>(), ["R5"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_part_and_a_problem_of_another_file_lead_there() {
        let (dir, mut workbench) = two_files();
        workbench.select(Some("U1_R1".into()));
        assert_eq!(workbench.open_file, Some(dir.join("filters.ecl")));
        let shown = workbench.pending_show.take().unwrap();
        assert!(workbench.buffer[shown..].starts_with("R1 = 1k"));

        workbench.set_buffer(workbench.buffer.replace("1k", "red"));
        workbench.open_path(dir.join("main.ecl"));
        let span = workbench.diagnostics[0].span;
        assert!(workbench.outdated() && !workbench.is_here(span));
        assert_eq!(workbench.place(span), ("filters.ecl".into(), 3, 7));
        workbench.go_to(span);
        assert_eq!(workbench.open_file, Some(dir.join("filters.ecl")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_warning_does_not_hold_the_views_back() {
        let mut workbench = Workbench::empty(std::env::temp_dir());
        workbench.set_buffer("VCC = 5V\nR1 = 1k\nVCC -- R1\n".into());
        assert_eq!(workbench.diagnostics.len(), 1);
        assert!(!workbench.outdated() && workbench.schematic.is_some());
    }

    #[test]
    fn a_suggested_rule_shows_up_and_waits_for_the_user() {
        let dir = std::env::temp_dir().join(format!("cw-rules-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let entry = dir.join("main.ecl");
        let code = "part chip { left 1 A, 2 B\n top 8 VCC\n bottom 4 GND }\nVCC = 5V\nU1 = chip\n\
                    C1 = 100nF\nVCC -- U1.VCC\nU1.GND -- GND\nVCC -- C1 -- GND\nU1.A -- U1.B\n";
        std::fs::write(&entry, code).unwrap();
        let mut workbench = Workbench::empty(dir.clone());
        workbench.open_path(entry.clone());
        assert_eq!((workbench.diagnostics.len(), workbench.suggested.len()), (0, 0));
        // Another program suggests it while the project is open.
        let rule = "about = \"a chip without a bead\"\nmessage = \"no bead at {pins}\"\n\
                    [[pin]]\nrole = \"supply\"\n[needs]\npart = \"inductor\"\n";
        rules::propose(&entry, "bead", rule).unwrap();
        rules::propose(&entry, "other", rule).unwrap();
        assert!(workbench.check_disk());
        assert!(workbench.diagnostics.is_empty());
        assert_eq!(workbench.suggested.len(), 2);
        assert_eq!(workbench.suggested[0].1.len(), 1, "what it would say");
        workbench.decide("bead", true);
        workbench.decide("other", false);
        assert!(workbench.suggested.is_empty() && workbench.message.is_none());
        assert_eq!(workbench.diagnostics[0].rule.as_deref(), Some("bead"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_suggested_model_is_used_once_it_is_approved() {
        let dir = std::env::temp_dir().join(format!("cw-models-{}", Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let entry = dir.join("main.ecl");
        std::fs::write(&entry, "part TMP102 { left 1 SDA, 2 SCL\n right 3 VDD, 4 GND }\nU2 = TMP102\nU2.GND -- GND\n").unwrap();
        let mut workbench = Workbench::empty(dir.clone());
        workbench.open_path(entry.clone());
        let model = "[i2c]\n# Check: the address\naddress = 0x48\n[register.0]\nstart = 1\n";
        behaviours::propose(&entry, "tmp102", model).unwrap();
        behaviours::propose(&entry, "other", model).unwrap();
        assert!(workbench.check_disk() && workbench.models.len() == 2);
        assert_eq!(workbench.models[1].checks(), ["the address"]);
        workbench.decide_model("other", false);
        workbench.decide_model("tmp102", true);
        assert!(workbench.models.is_empty() && workbench.message.is_none(), "{:?}", workbench.message);
        assert!(workbench.buffer.contains("behaviour U2 \"models/tmp102.toml\""), "{}", workbench.buffer);
        assert!(dir.join("models/tmp102.toml").exists() && !dir.join("models/other.toml").exists());
        assert!(workbench.diagnostics.iter().all(|problem| !problem.message.contains("toml")), "{:?}", workbench.diagnostics);
        // One that has changed since is not taken.
        behaviours::propose(&entry, "tmp102", model).unwrap();
        workbench.check_disk();
        behaviours::propose(&entry, "tmp102", &model.replace("0x48", "0x49")).unwrap();
        workbench.decide_model("tmp102", true);
        assert!(workbench.message.as_ref().unwrap().contains("has changed"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unknown_name_is_reported_where_it_is_used() {
        let mut workbench = Workbench::empty(std::env::temp_dir());
        workbench.open_file = Some(std::env::temp_dir().join("x.ecl"));
        workbench.set_buffer("Rzz = res \"1k\"\nRzz.pin1 -- zz.pin1\n".into());
        let [problem] = workbench.diagnostics.as_slice() else {
            panic!("{:?}", workbench.diagnostics);
        };
        assert_eq!(&workbench.buffer[problem.span.start..problem.span.end], "zz");
        assert_eq!(workbench.line_map.line_col(problem.span.start), (2, 13));
    }

    #[test]
    fn deleting_the_board_block_clears_the_board() {
        let mut workbench = scratch();
        workbench.set_buffer(BOARD.into());
        workbench.set_buffer("R1 = res \"10k\" ref=R1\n".into());
        assert!(workbench.pcb.board.is_none());
    }

    #[test]
    fn an_edit_that_leaves_the_board_alone_does_not_ask_for_a_new_model() {
        let mut workbench = scratch();
        workbench.set_buffer(BOARD.into());
        assert!(workbench.view3d.wanted());
        // On a busy computer the tracks come later than the board.
        let routed = |workbench: &mut Workbench| {
            while workbench.poll_routing() {
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        routed(&mut workbench);
        workbench.view3d.settle();
        workbench.set_buffer(format!("{BOARD}\n# a comment\n"));
        routed(&mut workbench);
        assert!(!workbench.view3d.wanted());
        workbench.set_buffer(BOARD.replace("(30, 10)", "(40, 10)"));
        assert!(workbench.view3d.wanted());
    }

    #[test]
    fn a_symbol_maps_to_its_line() {
        let (dir, workbench) =
            open_project("# header\n\nR1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\n");
        let lines: Vec<_> =
            workbench.symbols().map(|s| workbench.line_of_symbol(&s.uuid)).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(lines, [Some(2), Some(3)]);
    }

    #[test]
    fn an_imported_symbol_has_no_line_in_the_open_file() {
        let (dir, mut workbench) = open_project("");
        std::fs::write(dir.join("r.ecl"), "R1 = res \"10k\" ref=R1\n").unwrap();
        workbench.set_buffer("import \"r.ecl\"\nR2 = res \"20k\" ref=R2\n".into());
        let lines: Vec<_> =
            workbench.symbols().map(|s| workbench.line_of_symbol(&s.uuid)).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(lines, [None, Some(1)]);
    }

    #[test]
    fn picking_a_part_takes_the_editor_to_it() {
        let mut workbench = scratch();
        workbench.set_buffer("R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\n".into());
        workbench.select(Some("R2".into()));
        assert_eq!(workbench.selected.as_deref(), Some("R2"));
        assert_eq!(workbench.pending_show.take(), workbench.buffer.find("R2"));
        workbench.select(None);
        assert_eq!(workbench.pending_show.take(), None);
    }

    #[test]
    fn a_part_made_with_others_is_shown_at_its_own_name() {
        let mut workbench = scratch();
        workbench.set_buffer("VCC = 5V\n  R1, R2, R3 = 1k\nVCC -- (R1, R2, R3) -- GND\n".into());
        for name in ["R1", "R2", "R3"] {
            workbench.select(Some(name.into()));
            assert_eq!(workbench.pending_show.take(), workbench.buffer.find(name), "{name}");
        }
        // To write there, which only a part of the code can be asked for.
        assert!(workbench.edit("R2"));
        assert_eq!(workbench.pending_cursor.take(), workbench.buffer.find("R2"));
        assert!(!workbench.edit("R9"));
        assert_eq!((workbench.pending_cursor, workbench.pending_show), (None, None));
    }

    #[test]
    fn unsaved_text_survives_a_look_at_another_file() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        let (main, other) = (dir.join("main.ecl"), dir.join("other.ecl"));
        std::fs::write(&other, "").unwrap();
        workbench.set_buffer("R9 = res \"9k\" ref=R9\n".into());
        workbench.open_path(other.clone());
        assert!(!workbench.dirty());
        assert_eq!(workbench.unsaved(), std::slice::from_ref(&main));
        workbench.open_path(main.clone());
        assert_eq!(references(&workbench), ["R9"]);
        assert!(workbench.dirty());

        workbench.open_path(other);
        workbench.save_all().unwrap();
        let on_disk = std::fs::read_to_string(&main).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(on_disk.contains("R9"));
        assert!(workbench.unsaved().is_empty());
    }

    #[test]
    fn a_change_on_disk_is_taken_in() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        assert!(!workbench.check_disk());
        write_later(&dir.join("main.ecl"), "R7 = res \"1k\" ref=R7\n");
        assert!(workbench.check_disk());
        assert!(!workbench.check_disk(), "once");
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(references(&workbench), ["R7"]);
    }

    #[test]
    fn a_change_on_disk_never_replaces_unsaved_text() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        workbench.set_buffer("R2 = res \"1k\" ref=R2\n".into());
        write_later(&dir.join("main.ecl"), "R7 = res \"1k\" ref=R7\n");
        workbench.check_disk();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(references(&workbench), ["R2"]);
        assert!(workbench.message.unwrap().contains("changed on disk"));
    }

    #[test]
    fn a_changed_import_updates_the_schematic() {
        let (dir, mut workbench) = open_project("");
        std::fs::write(dir.join("r.ecl"), "R1 = res \"10k\" ref=R1\n").unwrap();
        workbench.set_buffer("import \"r.ecl\"\n".into());
        write_later(&dir.join("r.ecl"), "R5 = res \"10k\" ref=R5\n");
        workbench.check_disk();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(references(&workbench), ["R5"]);
    }

    #[test]
    fn a_board_file_saved_by_kicad_is_loaded_again() {
        let demo = include_str!("../../cw-kicad/fixtures/demo_board.kicad_pcb");
        let (dir, mut workbench) = open_project("");
        let pcb = dir.join("demo.kicad_pcb");
        std::fs::write(&pcb, demo).unwrap();
        workbench.open_path(pcb.clone());
        workbench.view3d.settle();
        write_later(&pcb, &demo.replace("(at 110.0 100.0 90)", "(at 120.0 100.0 90)"));
        workbench.check_disk();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(workbench.pcb.board.as_ref().unwrap().footprints[1].at, [120.0, 100.0]);
        assert!(workbench.view3d.wanted());
    }

    #[test]
    fn a_binary_file_is_refused() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        std::fs::write(dir.join("logo.png"), [0x89, 0x50, 0xff, 0x00]).unwrap();
        workbench.open_path(dir.join("logo.png"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(workbench.open_file, Some(dir.join("main.ecl")));
        assert!(workbench.message.unwrap().contains("not a text file"));
    }

    #[test]
    fn a_text_file_opens_without_disturbing_the_views() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        std::fs::write(dir.join("notes.md"), "# = = =\n").unwrap();
        workbench.open_path(dir.join("notes.md"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(workbench.buffer, "# = = =\n");
        assert!(workbench.diagnostics.is_empty());
        assert_eq!(references(&workbench), ["R1"]);
    }

    #[test]
    fn a_new_file_is_created_and_opened_but_never_over_another() {
        let (dir, mut workbench) = open_project("R1 = res \"1k\" ref=R1\n");
        workbench.create_file("power");
        assert_eq!(workbench.open_file, Some(dir.join("power.ecl")));
        workbench.create_file("main.ecl");
        assert!(workbench.message.take().unwrap().contains("cannot create"));
        workbench.create_file("../outside");
        assert!(workbench.message.take().is_some());
        let kept = std::fs::read_to_string(dir.join("main.ecl")).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(kept.contains("R1"));
    }

    #[test]
    fn scan_dir_finds_ecl_files() {
        let dir = std::env::temp_dir().join(format!("wb-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/util.ecl"), "R2 = res \"2k\"").unwrap();
        let found = cw_build::find::entry(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, Some(dir.join("src/util.ecl")));
    }

    #[test]
    fn ecl_board_block_loads_into_the_pcb_view() {
        let mut workbench = scratch();
        workbench.set_buffer(BOARD.into());
        let board = workbench.pcb.board.as_ref().expect("board loaded");
        assert_eq!(board.footprints.len(), 2);
        assert!(!board.segments.is_empty(), "route stub produced");
        assert!(workbench.pcb.load_error.is_none());
    }

    #[test]
    fn a_missing_import_reports_an_error() {
        let (dir, workbench) = open_project("import \"nope.ecl\"\n");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(workbench.outdated());
        assert!(workbench.schematic.is_none(), "no schematic on a broken import");
    }

    #[test]
    fn opening_a_project_resolves_imports_and_loads_its_board() {
        let dir = std::env::temp_dir().join(format!("wb-open-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("parts")).unwrap();
        std::fs::write(dir.join("parts/r.ecl"), "R1 = res \"10k\" ref=R1\n").unwrap();
        std::fs::write(
            dir.join("main.ecl"),
            "import \"parts/r.ecl\"\nboard \"b\" {\n    place R1 at (10, 10) on F.Cu\n}\n",
        )
        .unwrap();
        let workbench = Workbench::open(dir.clone());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(workbench.diagnostics.is_empty(), "{:?}", workbench.diagnostics);
        let board = workbench.pcb.board.as_ref().expect("the board block loads");
        assert_eq!(board.footprints.len(), 1);
    }

    #[test]
    fn a_board_file_is_built_in_3d_from_the_file_itself() {
        let (dir, mut workbench) = open_project("");
        let pcb = dir.join("demo.kicad_pcb");
        std::fs::write(&pcb, include_str!("../../cw-kicad/fixtures/demo_board.kicad_pcb"))
            .unwrap();
        workbench.open_path(pcb.clone());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(workbench.board_source(), Some(crate::view3d::Source::File(pcb)));
    }

    #[test]
    fn opening_a_glb_leaves_the_editor_alone() {
        let (dir, mut workbench) = open_project("R1 = res \"10k\" ref=R1\n");
        let glb = dir.join("board.glb");
        std::fs::write(&glb, b"not a glb").unwrap();
        workbench.open_path(glb.clone());
        workbench.save().unwrap();
        let on_disk = std::fs::read(&glb).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(workbench.view3d.error().unwrap().contains("invalid glb"));
        assert_eq!(workbench.open_file, Some(dir.join("main.ecl")));
        assert_eq!(on_disk, b"not a glb");
    }

    #[test]
    fn simulating_runs_in_the_background_and_fills_every_result() {
        let mut workbench = scratch();
        workbench.set_buffer(
            "VCC = rail(\"VCC\", 5V)\nGND = gnd()\nR1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\n\
             VCC -- R1.pin1\nR1.pin2 -- R2.pin1\nR2.pin2 -- GND\n\
             project \"p\" {\n    simulate {\n        analysis op\n    }\n}\n"
                .into(),
        );
        assert!(!workbench.outdated(), "{:?}", workbench.diagnostics);
        workbench.simulate(Default::default());
        assert!(workbench.sim.running());
        let start = std::time::Instant::now();
        while workbench.sim.poll() {
            assert!(start.elapsed().as_secs() < 40);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!workbench.sim.outdated);
        assert!(workbench.sim.thermal.is_some(), "{:?}", workbench.sim.error);
        assert!(!workbench.sim.plot.as_ref().unwrap().series.is_empty());
        workbench.set_buffer(workbench.buffer.replace("10k", "11k"));
        assert!(workbench.sim.outdated, "an edit makes the results old");
    }
}
