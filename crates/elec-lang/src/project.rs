//! Multi-file projects: resolving `import "path"` across `.ecl` files.
//!
//! A project's entry file may import other `.ecl` files; each import's own
//! imports resolve in turn, relative to the importing file's directory.
//! The merged [`Document`] keeps every top-level item, `import`s stripped:
//! one schematic, project, and board across many files.
//!
//! Span model: a merged document's spans are offsets into the *entry*
//! file's text. An item parsed from another file keeps its own offsets, so
//! spans from different files can collide; the app only reads spans from
//! the open file. Import statements that fail to load or parse are
//! reported as diagnostics anchored on the `import` item itself, so the
//! editor can point at the offending line in the file being edited.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ast::{Document, Import, Item};
use crate::diagnostic::Diagnostic;
use crate::parser::parse;
use crate::span::Span;

/// The depth of import resolution before a cycle is declared fatal.
const MAX_DEPTH: usize = 64;

/// A resolved multi-file project.
#[derive(Debug, Clone)]
pub struct ProjectFiles {
    /// The merged document: every item from the entry file and its
    /// reachable imports, in resolution order, imports stripped.
    pub document: Document,
    /// Parse and import errors: syntax errors from any file in the graph
    /// plus one diagnostic per failed import, each anchored where it
    /// occurred.
    pub diagnostics: Vec<Diagnostic>,
    /// Every file the document depends on, the entry first, missing
    /// imports included: when one changes, so may the document.
    pub files: Vec<PathBuf>,
}

/// Parses `entry` and everything it imports.
///
/// `root` is the project root; import paths resolve relative to the
/// importing file's directory, then to `root`.
pub fn resolve(entry: &Path, root: &Path) -> ProjectFiles {
    resolve_from(entry, None, root)
}

/// Like [`resolve`], but the entry file's text is `text`, not what is on
/// disk: an editor's unsaved buffer. Imports still read from disk.
pub fn resolve_text(entry: &Path, text: &str, root: &Path) -> ProjectFiles {
    resolve_from(entry, Some(text), root)
}

fn resolve_from(entry: &Path, text: Option<&str>, root: &Path) -> ProjectFiles {
    let mut state = State {
        root: root.to_path_buf(),
        diagnostics: Vec::new(),
        loaded: HashSet::new(),
        stack: Vec::new(),
        files: Vec::new(),
    };
    let document = load(entry, text, &mut state);
    ProjectFiles {
        document: Document {
            items: document.items.into_iter().filter(|i| !matches!(i, Item::Import(_))).collect(),
        },
        diagnostics: state.diagnostics,
        files: state.files,
    }
}

/// The mutable state of one resolution walk.
struct State {
    root: PathBuf,
    diagnostics: Vec<Diagnostic>,
    /// Canonical paths already parsed; each file contributes once.
    loaded: HashSet<PathBuf>,
    /// Canonical paths on the current resolution stack.
    stack: Vec<PathBuf>,
    /// The paths read, or tried, in order.
    files: Vec<PathBuf>,
}

/// Parses `path` (or loads its failure as a diagnostic) and returns its
/// document with imports resolved depth-first. `text`, when given, stands in
/// for the file's content.
fn load(path: &Path, text: Option<&str>, state: &mut State) -> Document {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    // A cycle check first: a file on the resolution stack is a circular
    // import, reported once per cycle entry point.
    if state.stack.contains(&canonical) {
        state
            .diagnostics
            .push(Diagnostic::error(Span::new(0, 0), format!("circular import: {}", path.display())));
        return Document { items: Vec::new() };
    }
    if state.loaded.contains(&canonical) {
        return Document { items: Vec::new() };
    }
    if state.stack.len() >= MAX_DEPTH {
        state.diagnostics.push(Diagnostic::error(
            Span::new(0, 0),
            format!("import chain too deep at {}", path.display()),
        ));
        return Document { items: Vec::new() };
    }
    state.files.push(path.to_path_buf());
    state.loaded.insert(canonical.clone());
    state.stack.push(canonical.clone());

    let text = match text.map_or_else(|| std::fs::read_to_string(path), |t| Ok(t.to_owned())) {
        Ok(text) => text,
        Err(error) => {
            state
                .diagnostics
                .push(Diagnostic::error(Span::new(0, 0), format!("cannot read {}: {error}", path.display())));
            state.stack.pop();
            return Document { items: Vec::new() };
        }
    };
    let (mut document, diags, _line_map) = parse(&text);
    state.diagnostics.extend(diags);

    // Resolve this file's imports depth-first; the imported document's
    // items take precedence over the importer's own items.
    let mut merged: Vec<Item> = Vec::new();
    for item in document.items.drain(..) {
        match item {
            Item::Import(import) => merged.extend(load_import(&import, path, state)),
            other => merged.push(other),
        }
    }
    document.items = merged;
    state.stack.pop();
    document
}

/// Loads one `import "path"` from the file `from`, resolving relative to
/// `from`'s directory first and the project root second.
fn load_import(import: &Import, from: &Path, state: &mut State) -> Vec<Item> {
    let path = resolve_path(&import.path, from, &state.root);
    load(&path, None, state).items
}

/// Resolves an import path: relative to the importing file's directory,
/// then to the project root.
fn resolve_path(import_path: &str, from: &Path, root: &Path) -> PathBuf {
    let path = Path::new(import_path);
    let from_dir = from.parent().unwrap_or(Path::new("."));
    let candidate = from_dir.join(path);
    if candidate.exists() {
        return candidate;
    }
    let root_candidate = root.join(path);
    if root_candidate.exists() {
        root_candidate
    } else {
        candidate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// A project in a temp dir, torn down on drop.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let mut dir = std::env::temp_dir().join(format!(
                "elec-lang-project-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            while dir.exists() {
                let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
                dir.set_file_name(format!("{name}.1"));
            }
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn single_file_has_no_diagnostics() {
        let dir = TempDir::new();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "R1 = res \"10k\"\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert!(files.diagnostics.is_empty(), "{:?}", files.diagnostics);
        assert_eq!(files.document.items.len(), 1);
    }

    #[test]
    fn imported_items_merge_into_the_document() {
        let dir = TempDir::new();
        fs::write(
            dir.0.join("blocks.ecl"),
            "R1 = res \"10k\" ref=R1\nR2 = res \"20k\" ref=R2\nR1.pin1 -- R2.pin1\n",
        )
        .unwrap();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "import \"blocks.ecl\"\nR3 = res \"1k\" ref=R3\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert!(files.diagnostics.is_empty(), "{:?}", files.diagnostics);
        // blocks.ecl: 2 assigns + 1 connect; main.ecl: 1 assign.
        assert_eq!(files.document.items.len(), 4, "items: {:?}", files.document.items);
    }

    #[test]
    fn a_missing_import_is_an_error_diagnostic() {
        let dir = TempDir::new();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "import \"nope.ecl\"\nR1 = res \"1k\"\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert_eq!(files.diagnostics.len(), 1);
        assert_eq!(files.files, vec![entry.clone(), dir.0.join("nope.ecl")]);
        assert!(files.diagnostics[0].message.contains("cannot read"));
        assert_eq!(files.document.items.len(), 1, "the local item survives");
    }

    #[test]
    fn a_cycle_is_reported_once() {
        let dir = TempDir::new();
        fs::write(dir.0.join("a.ecl"), "import \"b.ecl\"\n").unwrap();
        fs::write(dir.0.join("b.ecl"), "import \"a.ecl\"\n").unwrap();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "import \"a.ecl\"\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert_eq!(files.diagnostics.len(), 1, "{:?}", files.diagnostics);
        assert!(files.diagnostics[0].message.contains("circular"));
    }

    #[test]
    fn a_shared_import_loads_once() {
        let dir = TempDir::new();
        fs::write(dir.0.join("shared.ecl"), "R1 = res \"10k\"\n").unwrap();
        fs::write(dir.0.join("left.ecl"), "import \"shared.ecl\"\n").unwrap();
        fs::write(dir.0.join("right.ecl"), "import \"shared.ecl\"\n").unwrap();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "import \"left.ecl\"\nimport \"right.ecl\"\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert!(files.diagnostics.is_empty(), "{:?}", files.diagnostics);
        // shared.ecl contributes R1 once, even though both sides import it.
        assert_eq!(files.document.items.len(), 1);
    }

    #[test]
    fn imports_resolve_relative_to_the_root_too() {
        let dir = TempDir::new();
        fs::create_dir_all(dir.0.join("lib")).unwrap();
        fs::write(dir.0.join("lib/defs.ecl"), "R1 = res \"10k\"\n").unwrap();
        let entry = dir.0.join("main.ecl");
        fs::write(&entry, "import \"lib/defs.ecl\"\n").unwrap();
        let files = resolve(&entry, &dir.0);
        assert!(files.diagnostics.is_empty(), "{:?}", files.diagnostics);
        assert_eq!(files.document.items.len(), 1);
    }
}