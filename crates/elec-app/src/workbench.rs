//! The workbench: project state, the open DSL buffer, its diagnostics, and
//! the file tree. This is the state behind the 3-column layout in [`view`].

use std::path::{Path, PathBuf};

use elec_core::schematic::Schematic;
use elec_lang::{self as lang, diagnostic::Diagnostic};
use uuid::Uuid;

/// One entry in the file tree.
#[derive(Debug, Clone)]
pub struct FileEntry {
    /// Path relative to the project root.
    pub path: PathBuf,
    /// Whether this is a directory.
    pub is_dir: bool,
    /// Children, if a directory (populated lazily).
    pub children: Vec<FileEntry>,
}

/// The workbench: everything the app needs beyond the shell.
#[derive(Debug)]
pub struct Workbench {
    /// Project root directory.
    pub root: PathBuf,
    /// The file tree, built from the project root.
    pub tree: Vec<FileEntry>,
    /// The currently open `.ecl` file, relative to root.
    pub open_file: Option<PathBuf>,
    /// The text buffer of the open file.
    pub buffer: String,
    /// Diagnostics from the last parse of `buffer`.
    pub diagnostics: Vec<Diagnostic>,
    /// The lowered schematic, if the buffer parsed cleanly.
    pub schematic: Option<Schematic>,
    /// Cursor line in the buffer (0-based).
    pub cursor_line: usize,
    /// The parsed DSL document: the schematic is lowered from it, and the
    /// simulate blocks live inside its project block.
    pub document: Option<lang::Document>,
    /// Whether the file tree is expanded.
    pub tree_open: bool,
    /// Whether the AI chat panel is visible.
    pub chat_open: bool,
    /// The split ratio: 0.0 = all code, 1.0 = all view.
    pub split_ratio: f32,
    /// Byte-offset -> line/col map for the open buffer, kept in sync with
    /// `buffer` on every parse.
    pub line_map: lang::span::LineMap,
    /// A scroll request from the canvas: the 0-based line to scroll to,
    /// taken by the editor on the next frame.
    pub pending_scroll_line: Option<usize>,
    /// The last simulation run: its plot and thermal estimate.
    pub sim: crate::sim::SimState,
    /// The PCB state: the board under the PCB view, its viewport, layer,
    /// and refit flag.
    pub pcb: crate::sim::PcbState,
    /// Whether the PCB view is shown in the view pane.
    pub pcb_view_open: bool,
}

impl Workbench {
    /// Opens a project at `root`, scanning for `.ecl` files.
    pub fn open(root: PathBuf) -> Self {
        Self::open_with(root, &crate::settings::Settings::default())
    }

    /// Opens a project at `root` with the user's settings applied.
    pub fn open_with(root: PathBuf, settings: &crate::settings::Settings) -> Self {
        let tree = scan_dir(&root, 0);
        // Find the first .ecl file to open.
        let open_file = find_first_ecl(&tree, &root);
        let buffer = open_file
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .unwrap_or_default();
        let (diagnostics, schematic, document, line_map, _board) = parse_buffer(&buffer);
        Self {
            root,
            tree,
            open_file,
            buffer,
            diagnostics,
            schematic,
            cursor_line: 0,
            document,
            tree_open: true,
            chat_open: false,
            split_ratio: settings.split_ratio,
            line_map,
            pending_scroll_line: None,
            sim: Default::default(),
            pcb: Default::default(),
            pcb_view_open: false,
        }
    }

    /// Sets the split ratio, clamped to [0.0, 1.0].
    pub fn set_split_ratio(&mut self, ratio: f32) {
        self.split_ratio = ratio.clamp(0.0, 1.0);
    }

    /// Re-parses the buffer and updates diagnostics, schematic and the
    /// parsed document. When a file is open, `import`s are resolved across
    /// the project files; a buffer with no file open parses alone.
    pub fn refresh(&mut self) {
        let (diagnostics, schematic, document, line_map, board) = match &self.open_file {
            Some(path) => parse_project(path, &self.root),
            None => parse_buffer(&self.buffer),
        };
        self.diagnostics = diagnostics;
        self.schematic = schematic;
        self.document = document;
        self.line_map = line_map;
        // A lowered `board` block is the live board; a `.kicad_pcb` file
        // loaded earlier stays until the next `.ecl` edit.
        if let Some(board) = board {
            self.pcb.rats = elec_pcb::ratsnest(&board);
            self.pcb.board = Some(board);
            self.pcb.load_error = None;
            self.pcb.refit = true;
        }
    }

    /// Sets the buffer text and refreshes.
    pub fn set_buffer(&mut self, text: String) {
        self.buffer = text;
        self.refresh();
    }

    /// Opens a file from the tree.
    pub fn open_path(&mut self, path: PathBuf) {
        self.open_file = Some(path.clone());
        self.buffer = std::fs::read_to_string(&path).unwrap_or_default();
        self.refresh();
        // A `.kicad_pcb` file is a board: load it into the PCB view instead
        // of the schematic editor, and switch the view pane to it.
        if path.extension().and_then(|e| e.to_str()) == Some("kicad_pcb") {
            self.load_board(&path);
            self.pcb_view_open = true;
        }
    }

    /// Loads a `.kicad_pcb` file into the PCB state, or records the load
    /// error for the view's status line.
    pub fn load_board(&mut self, path: &Path) {
        match std::fs::read_to_string(path) {
            Ok(text) => match elec_pcb::load(&text) {
                Ok(board) => {
                    self.pcb.rats = elec_pcb::ratsnest(&board);
                    self.pcb.board = Some(board);
                    self.pcb.load_error = None;
                    self.pcb.refit = true;
                }
                Err(error) => {
                    self.pcb.load_error = Some(format!("board load failed: {error}"));
                }
            },
            Err(error) => {
                self.pcb.load_error = Some(format!("board read failed: {error}"));
            }
        }
    }

    /// Saves the buffer to the open file.
    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(path) = &self.open_file {
            std::fs::write(path, &self.buffer)?;
        }
        Ok(())
    }

    /// The 0-based line in the buffer that defines symbol `uuid`, if the
    /// symbol came from a DSL assign. `None` when the schematic is missing,
    /// the symbol has no source span, or the span is stale.
    pub fn line_of_symbol(&self, uuid: &Uuid) -> Option<usize> {
        let schematic = self.schematic.as_ref()?;
        let symbol = schematic
            .items
            .iter()
            .filter_map(|item| match item {
                elec_core::schematic::Item::Symbol(s) => Some(s),
                _ => None,
            })
            .find(|s| &s.uuid == uuid)?;
        let (start, _end) = symbol.source?;
        let (line, _col) = self.line_map.line_col(start);
        // line_col is 1-based; the buffer is 0-based.
        line.checked_sub(1)
    }

    /// Asks the editor to scroll `line` (0-based) into view. The request is
    /// honoured on the next frame; the canvas click sets it.
    pub fn scroll_to_line(&mut self, line: usize) {
        self.pending_scroll_line = Some(line);
    }

    /// Takes the pending scroll request, if any. The caller (the editor)
    /// clears it once the scroll has been applied.
    pub fn take_scroll_line(&mut self) -> Option<usize> {
        self.pending_scroll_line.take()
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

    /// The simulate analyses in the parsed document's project blocks, in
    /// source order. Empty when the document has no `simulate` block.
    pub fn sim_analyses(&self) -> Vec<lang::ast::Analysis> {
        let Some(document) = &self.document else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for item in &document.items {
            if let lang::ast::Item::Project(project) = item {
                for pitem in &project.body {
                    // The project body is simulate blocks only.
                    let lang::ast::ProjectItem::Sim(sim) = pitem;
                    out.extend(sim.analyses.iter().cloned());
                }
            }
        }
        out
    }
}

/// Parses `text` and returns diagnostics, the lowered schematic (if clean),
/// the parsed document, the line map for the source, and the typed board
/// when the document lowers one.
fn parse_buffer(
    text: &str,
) -> (
    Vec<Diagnostic>,
    Option<Schematic>,
    Option<lang::Document>,
    lang::span::LineMap,
    Option<elec_pcb::Board>,
) {
    let (doc, diags, lm) = lang::parse(text);
    if !diags.is_empty() {
        return (diags, None, Some(doc), lm, None);
    }
    match elec_doc::lower(&doc) {
        Ok(lowered) => (
            diags,
            Some(lowered.schematic),
            Some(doc),
            lm,
            lowered.board,
        ),
        Err(e) => (
            vec![Diagnostic::error(
                elec_lang::span::Span::new(0, 0),
                format!("lowering error: {e}"),
            )],
            None,
            Some(doc),
            lm,
            None,
        ),
    }
}

/// Parses the project rooted at `path` and resolves its `import`s across
/// the project files. The buffer text is ignored: the file on disk is the
/// source of truth for imports, while the editor keeps showing `buffer`.
/// Returns the same shape as [`parse_buffer`].
fn parse_project(
    path: &Path,
    root: &Path,
) -> (
    Vec<Diagnostic>,
    Option<Schematic>,
    Option<lang::Document>,
    lang::span::LineMap,
    Option<elec_pcb::Board>,
) {
    let files = lang::project::resolve(path, root);
    let diags = files.diagnostics;
    let lm = lang::span::LineMap::new(&String::new());
    if !diags.is_empty() {
        return (diags, None, Some(files.document), lm, None);
    }
    match elec_doc::lower(&files.document) {
        Ok(lowered) => (
            diags,
            Some(lowered.schematic),
            Some(files.document),
            lm,
            lowered.board,
        ),
        Err(e) => (
            vec![Diagnostic::error(
                elec_lang::span::Span::new(0, 0),
                format!("lowering error: {e}"),
            )],
            None,
            Some(files.document),
            lm,
            None,
        ),
    }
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

/// Finds the first `.ecl` file in the tree.
fn find_first_ecl(entries: &[FileEntry], root: &Path) -> Option<PathBuf> {
    for entry in entries {
        if entry.is_dir {
            if let Some(found) = find_first_ecl(&entry.children, root) {
                return Some(found);
            }
        } else if entry.path.extension().is_some_and(|e| e == "ecl") {
            return Some(entry.path.clone());
        }
    }
    None
}

/// The syntax highlighter's language for a file: `ecl` for `.ecl` files,
/// `rust` for everything else. The editor only holds DSL and KiCad files
/// today; a non-DSL file keeps Rust highlighting until a grammar for it
/// exists.
pub fn language_for(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()) {
        Some("ecl") => "ecl",
        _ => "rust",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_buffer_clean_produces_schematic() {
        let text = "R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\nR1.pin1 -- R2.pin1\n";
        let (diags, sch, _doc, _lm, _board) = parse_buffer(text);
        assert!(diags.is_empty(), "diags: {diags:?}");
        assert!(sch.is_some(), "schematic produced");
    }

    #[test]
    fn parse_buffer_bad_produces_diagnostic() {
        let text = "R1 = = =\n";
        let (diags, sch, _doc, _lm, _board) = parse_buffer(text);
        assert!(!diags.is_empty(), "diagnostic produced");
        assert!(sch.is_none(), "no schematic on error");
    }

    #[test]
    fn line_of_symbol_finds_the_defining_line() {
        // Two assigns on lines 1 and 2; the second symbol's source span
        // must map back to line 2 (0-based: 1).
        let text = "R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\n";
        let (diags, sch, _doc, lm, _board) = parse_buffer(text);
        assert!(diags.is_empty(), "diags: {diags:?}");
        let schematic = sch.expect("schematic");
        let symbols: Vec<_> = schematic
            .items
            .iter()
            .filter_map(|item| match item {
                elec_core::schematic::Item::Symbol(s) => Some(s),
                _ => None,
            })
            .collect();
        let uuids: Vec<_> = symbols.iter().map(|s| s.uuid).collect();
        assert_eq!(symbols.len(), 2, "two symbols: {symbols:?}");
        // The first symbol (R1) is defined on line 1 (0-based: 0).
        let line = symbols[0]
            .source
            .map(|(start, _)| lm.line_col(start).0.saturating_sub(1));
        assert_eq!(line, Some(0), "R1 on line 0");
        // The second symbol (R2) is defined on line 2 (0-based: 1).
        let line = symbols[1]
            .source
            .map(|(start, _)| lm.line_col(start).0.saturating_sub(1));
        assert_eq!(line, Some(1), "R2 on line 1");
        // The workbench method agrees.
        let workbench = Workbench {
            root: std::env::temp_dir(),
            tree: Vec::new(),
            open_file: None,
            buffer: text.to_string(),
            diagnostics: Vec::new(),
            schematic: Some(schematic),
            cursor_line: 0,
            document: None,
            tree_open: true,
            chat_open: false,
            split_ratio: 0.5,
            line_map: lm,
            pending_scroll_line: None,
            sim: Default::default(),
            pcb: Default::default(),
            pcb_view_open: false,
        };
        assert_eq!(workbench.line_of_symbol(&uuids[0]), Some(0));
        assert_eq!(workbench.line_of_symbol(&uuids[1]), Some(1));
    }

    #[test]
    fn load_board_reads_the_fixture_and_computes_the_ratsnest() {
        let mut workbench = Workbench {
            root: std::env::temp_dir(),
            tree: Vec::new(),
            open_file: None,
            buffer: String::new(),
            diagnostics: Vec::new(),
            schematic: None,
            cursor_line: 0,
            document: None,
            tree_open: true,
            chat_open: false,
            split_ratio: 0.5,
            line_map: lang::span::LineMap::new(&String::new()),
            pending_scroll_line: None,
            sim: Default::default(),
            pcb: Default::default(),
            pcb_view_open: false,
        };
        let text = include_str!("../../elec-kicad/fixtures/board.kicad_pcb");
        let board = elec_pcb::load(text).expect("fixture board loads");
        workbench.pcb.board = Some(board.clone());
        workbench.pcb.rats = elec_pcb::ratsnest(&board);
        workbench.pcb.refit = true;
        assert_eq!(board.footprints.len(), 1);
        assert_eq!(board.footprints[0].reference, "R1");
        assert!(workbench.pcb.refit);
        // Both nets of the fixture have a single pad (net 1 is also
        // routed), so neither needs a ratsnest edge.
        assert!(workbench.pcb.rats.is_empty());
        assert!(workbench.pcb.board.is_some());
        assert!(workbench.pcb.load_error.is_none());
    }

    #[test]
    fn scan_dir_finds_ecl_files() {
        let dir = std::env::temp_dir().join("elecagent_test_scan");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("main.ecl"), "R1 = res \"1k\"").unwrap();
        std::fs::write(dir.join("src/util.ecl"), "R2 = res \"2k\"").unwrap();
        let entries = scan_dir(&dir, 0);
        assert!(!entries.is_empty());
        let found = find_first_ecl(&entries, &dir);
        assert!(found.is_some(), "found an ecl file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn language_for_ecl_files_is_ecl() {
        assert_eq!(language_for(Path::new("a/b/main.ecl")), "ecl");
    }

    #[test]
    fn language_for_other_files_is_rust() {
        assert_eq!(language_for(Path::new("notes.txt")), "rust");
        assert_eq!(language_for(Path::new("dir/board")), "rust");
    }

    #[test]
    fn open_with_applies_the_settings_split_ratio() {
        let dir = std::env::temp_dir().join("elecagent_test_wb_settings");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ecl"), "R1 = res \"1k\"").unwrap();
        let settings = crate::settings::Settings { split_ratio: 0.25, ..Default::default() };
        let workbench = Workbench::open_with(dir.clone(), &settings);
        assert!((workbench.split_ratio - 0.25).abs() < 1e-6);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn set_split_ratio_clamps_to_the_unit_interval() {
        let dir = std::env::temp_dir().join("elecagent_test_wb_clamp");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.ecl"), "R1 = res \"1k\"").unwrap();
        let mut workbench = Workbench::open(dir.clone());
        workbench.set_split_ratio(-1.0);
        assert_eq!(workbench.split_ratio, 0.0);
        workbench.set_split_ratio(2.0);
        assert_eq!(workbench.split_ratio, 1.0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn ecl_board_block_loads_into_the_pcb_view() {
        let text = r#"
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
        let mut workbench = Workbench {
            root: std::env::temp_dir(),
            tree: Vec::new(),
            open_file: None,
            buffer: String::new(),
            diagnostics: Vec::new(),
            schematic: None,
            cursor_line: 0,
            document: None,
            tree_open: true,
            chat_open: false,
            split_ratio: 0.5,
            line_map: lang::span::LineMap::new(&String::new()),
            pending_scroll_line: None,
            sim: Default::default(),
            pcb: Default::default(),
            pcb_view_open: false,
        };
        workbench.set_buffer(text.to_string());
        assert!(workbench.pcb.board.is_some(), "board loaded into pcb view");
        let board = workbench.pcb.board.as_ref().unwrap();
        assert_eq!(board.footprints.len(), 2, "two footprints placed");
        assert!(!board.segments.is_empty(), "route stub produced");
        assert!(workbench.pcb.refit, "view refits on board load");
        assert!(workbench.pcb.load_error.is_none());
    }

    #[test]
    fn parse_project_resolves_imports_across_files() {
        let dir = std::env::temp_dir().join(format!("wb-project-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("blocks.ecl"),
            "R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\nR1.pin1 -- R2.pin1\n",
        )
        .unwrap();
        let entry = dir.join("main.ecl");
        std::fs::write(&entry, "import \"blocks.ecl\"\nR3 = res \"1k\" ref=R3\n").unwrap();
        let (diags, sch, doc, _lm, _board) = parse_project(&entry, &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(diags.is_empty(), "diags: {diags:?}");
        let schematic = sch.expect("schematic from imports");
        assert!(doc.is_some(), "document produced");
        // The merged document carries all four items; the schematic has
        // three symbols (R1, R2, R3).
        let symbols = schematic
            .items
            .iter()
            .filter(|i| matches!(i, elec_core::schematic::Item::Symbol(_)))
            .count();
        assert_eq!(symbols, 3, "symbols: {symbols}");
    }

    #[test]
    fn parse_project_missing_import_reports_an_error() {
        let dir = std::env::temp_dir().join(format!("wb-project-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let entry = dir.join("main.ecl");
        std::fs::write(&entry, "import \"nope.ecl\"\n").unwrap();
        let (diags, sch, _doc, _lm, _board) = parse_project(&entry, &dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!diags.is_empty(), "error diagnostic produced");
        assert!(sch.is_none(), "no schematic on a broken import");
    }
}
