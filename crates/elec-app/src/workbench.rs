//! The workbench: project state, the open DSL buffer, its diagnostics, and
//! the file tree. This is the state behind the 3-column layout in [`view`].

use std::path::{Path, PathBuf};

use elec_core::schematic::Schematic;
use elec_lang::{self as lang, diagnostic::Diagnostic};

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
    /// Whether the file tree is expanded.
    pub tree_open: bool,
    /// Whether the AI chat panel is visible.
    pub chat_open: bool,
    /// The split ratio: 0.0 = all code, 1.0 = all view.
    pub split_ratio: f32,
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
        let (diagnostics, schematic) = parse_buffer(&buffer);
        Self {
            root,
            tree,
            open_file,
            buffer,
            diagnostics,
            schematic,
            cursor_line: 0,
            tree_open: true,
            chat_open: false,
            split_ratio: settings.split_ratio,
        }
    }

    /// Sets the split ratio, clamped to [0.0, 1.0].
    pub fn set_split_ratio(&mut self, ratio: f32) {
        self.split_ratio = ratio.clamp(0.0, 1.0);
    }

    /// Re-parses the buffer and updates diagnostics + schematic.
    pub fn refresh(&mut self) {
        let (diagnostics, schematic) = parse_buffer(&self.buffer);
        self.diagnostics = diagnostics;
        self.schematic = schematic;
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
    }

    /// Saves the buffer to the open file.
    pub fn save(&mut self) -> std::io::Result<()> {
        if let Some(path) = &self.open_file {
            std::fs::write(path, &self.buffer)?;
        }
        Ok(())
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
}

/// Parses `text` and returns diagnostics + the lowered schematic (if clean).
fn parse_buffer(text: &str) -> (Vec<Diagnostic>, Option<Schematic>) {
    let (doc, diags, _lm) = lang::parse(text);
    if !diags.is_empty() {
        return (diags, None);
    }
    match elec_doc::lower(&doc) {
        Ok(lowered) => (diags, Some(lowered.schematic)),
        Err(e) => (
            vec![Diagnostic::error(
                elec_lang::span::Span::new(0, 0),
                format!("lowering error: {e}"),
            )],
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
        let (diags, sch) = parse_buffer(text);
        assert!(diags.is_empty(), "diags: {diags:?}");
        assert!(sch.is_some(), "schematic produced");
    }

    #[test]
    fn parse_buffer_bad_produces_diagnostic() {
        let text = "R1 = = =\n";
        let (diags, sch) = parse_buffer(text);
        assert!(!diags.is_empty(), "diagnostic produced");
        assert!(sch.is_none(), "no schematic on error");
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
        let settings = crate::settings::Settings { split_ratio: 0.25 };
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
}
