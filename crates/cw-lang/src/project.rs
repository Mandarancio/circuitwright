//! Multi-file projects: resolving `import "path"` across `.ecl` files.
//!
//! A project's entry file may import other `.ecl` files, and they others.
//! A path is relative to the importing file, then to the project's root;
//! `.ecl` may be left out.
//!
//! A plain import puts the file's items in the place of the `import`, each
//! file once however often it is imported: one sheet written in several
//! files. An import by name (`as filters`, `lowpass from …`) becomes an
//! [`Item::Module`] with the file's items in a scope of their own.
//!
//! A file of SPICE models becomes an [`Item::Models`] with its text.
//!
//! A `stackup` that the user has a file for gets it, see [`stackups`].
//!
//! Spans tell the file they are in, as an index into
//! [`ProjectFiles::files`].

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::ast::{
    ActionKind, BoardItem, Document, Import, ImportNames, Item, ModelFile, Module, SheetBlock, SheetOf, Step, Wave,
    is_model_file,
};
use crate::diagnostic::Diagnostic;
use crate::parser::parse_file;
use crate::span::{Span, span_text};
use crate::stackups;

/// A resolved multi-file project.
#[derive(Debug, Clone, Default)]
pub struct ProjectFiles {
    /// The items of the entry file and of what it imports; no `Import` is
    /// left in it.
    pub document: Document,
    /// Syntax errors from every file, and imports that failed.
    pub diagnostics: Vec<Diagnostic>,
    /// Every file the document depends on, the entry first, missing
    /// imports included: when one changes, so may the document.
    pub files: Vec<PathBuf>,
    /// The text of each of `files`.
    pub texts: Vec<String>,
}

/// Parses `entry` and everything it imports. `root` is the project's.
pub fn resolve(entry: &Path, root: &Path) -> ProjectFiles {
    resolve_with(entry, root, &|_| None)
}

/// Like [`resolve`], but the entry file's text is `text`, not what is on
/// disk: an editor's unsaved buffer. Imports still read from disk.
pub fn resolve_text(entry: &Path, text: &str, root: &Path) -> ProjectFiles {
    resolve_with(entry, root, &|path| (path == entry).then(|| text.to_string()))
}

/// Like [`resolve`], with the text of a file from `unsaved` where that has
/// one: what an editor has not written yet.
pub fn resolve_with(
    entry: &Path,
    root: &Path,
    unsaved: &dyn Fn(&Path) -> Option<String>,
) -> ProjectFiles {
    let mut state = State {
        root,
        unsaved,
        project: ProjectFiles::default(),
        parsed: HashMap::new(),
        models: HashMap::new(),
        stack: Vec::new(),
    };
    let items = match state.read(entry) {
        Ok(file) => state.sheet(file, entry, &mut HashSet::new()),
        Err(message) => {
            state.error(Span::new(0, 0), message);
            Vec::new()
        }
    };
    let mut project = ProjectFiles { document: Document { items, kicad_rules: None }, ..state.project };
    let rules = entry.parent().unwrap_or(Path::new("")).join(crate::ast::KICAD_RULES);
    project.document.kicad_rules = std::fs::read_to_string(rules).ok();
    for item in &mut project.document.items {
        if let Item::Sheet(SheetBlock { of: SheetOf::File { name, number, .. }, .. }) = item {
            let named = |file: &PathBuf| file.ends_with(&*name) || file.with_extension("").ends_with(&*name);
            *number = project.files.iter().position(named).map(|at| at as u32);
        }
        if let Item::Board(board) = item {
            for item in &mut board.items {
                if let BoardItem::Stackup(said) = item
                    && let Some(name) = &said.name
                {
                    said.file = stackups::find(&name.name, root);
                }
            }
        }
    }
    project
}

/// The mutable state of one resolution walk.
struct State<'a> {
    root: &'a Path,
    unsaved: &'a dyn Fn(&Path) -> Option<String>,
    project: ProjectFiles,
    /// The files parsed, by canonical path: their number and their items.
    parsed: HashMap<PathBuf, (u32, Vec<Item>)>,
    /// The texts of the model files read, by canonical path.
    models: HashMap<PathBuf, Arc<str>>,
    /// The files being resolved, each imported by the one before.
    stack: Vec<u32>,
}

/// A file as it is parsed, its imports not yet resolved.
type File = (u32, Vec<Item>);

impl State<'_> {
    fn error(&mut self, span: Span, message: String) {
        self.project.diagnostics.push(Diagnostic::error(span, message));
    }

    fn read(&mut self, path: &Path) -> Result<File, String> {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(file) = self.parsed.get(&canonical) {
            return Ok(file.clone());
        }
        let number = self.project.files.len() as u32;
        self.project.files.push(path.to_path_buf());
        let text = (self.unsaved)(path).map_or_else(|| std::fs::read_to_string(path), Ok);
        self.project.texts.push(text.as_ref().cloned().unwrap_or_default());
        let text = text.map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let (document, problems, _) = parse_file(&text, number);
        self.project.diagnostics.extend(problems);
        let file = (number, document.items);
        self.parsed.insert(canonical, file.clone());
        Ok(file)
    }

    /// The text of a file of models, which may be older than Unicode.
    fn read_models(&mut self, path: &Path) -> Result<Arc<str>, String> {
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if let Some(text) = self.models.get(&canonical) {
            return Ok(text.clone());
        }
        let decode = |bytes: Vec<u8>| {
            String::from_utf8(bytes)
                .unwrap_or_else(|error| error.as_bytes().iter().map(|b| char::from(*b)).collect())
        };
        let text = match (self.unsaved)(path) {
            Some(text) => Ok(text),
            None => std::fs::read(path).map(decode),
        };
        self.project.files.push(path.to_path_buf());
        self.project.texts.push(text.as_ref().cloned().unwrap_or_default());
        let text = text.map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        let text: Arc<str> = text.into();
        self.models.insert(canonical, text.clone());
        Ok(text)
    }

    /// The items of a file with its imports in their places. `seen` are
    /// the files that already are on the same sheet.
    fn sheet(&mut self, file: File, path: &Path, seen: &mut HashSet<u32>) -> Vec<Item> {
        let (number, items) = file;
        seen.insert(number);
        self.stack.push(number);
        let mut sheet = Vec::new();
        for item in items {
            match item {
                Item::Import(import) => sheet.extend(self.import(import, path, seen)),
                Item::Circuit(mut circuit) => {
                    let body = self.sheet((number, circuit.body), path, &mut HashSet::new());
                    circuit.body = body;
                    sheet.push(Item::Circuit(circuit));
                }
                Item::Test(mut test) => {
                    let actions = test.steps.iter_mut().flat_map(|step| match step {
                        Step::Act(action) => std::slice::from_mut(action),
                        Step::Await(event) => &mut event.actions,
                        Step::Check(_) => &mut [],
                    });
                    for action in actions {
                        let ActionKind::Drive { wave, .. } = &mut action.kind else { continue };
                        let Wave::File { path: file, text, span } = wave else { continue };
                        match self.read_models(&resolve_path(file, path, self.root)) {
                            Ok(read) => *text = Some(read),
                            Err(message) => self.error(*span, message),
                        }
                    }
                    sheet.push(Item::Test(test));
                }
                Item::Firmware(mut firmware) => {
                    firmware.file = resolve_path(&firmware.path, path, self.root);
                    sheet.push(Item::Firmware(firmware));
                }
                Item::Behaviour(mut behaviour) => {
                    behaviour.file = resolve_path(&behaviour.path, path, self.root);
                    sheet.push(Item::Behaviour(behaviour));
                }
                Item::Fpga(mut fpga) => {
                    for source in &mut fpga.sources {
                        source.file = resolve_path(&source.path, path, self.root);
                    }
                    sheet.push(Item::Fpga(fpga));
                }
                other => sheet.push(other),
            }
        }
        self.stack.pop();
        sheet
    }

    fn import(&mut self, import: Import, from: &Path, seen: &mut HashSet<u32>) -> Vec<Item> {
        let path = resolve_path(&import.path, from, self.root);
        let quoted = self.quoted(&import);
        if is_model_file(&import.path) {
            if import.names != ImportNames::All {
                let message = "a file of models is imported as it is: its parts are found by name";
                self.error(import.span, message.into());
                return Vec::new();
            }
            return match self.read_models(&path) {
                Ok(text) => {
                    vec![Item::Models(ModelFile { path: import.path, text, span: quoted })]
                }
                Err(message) => {
                    self.error(quoted, message);
                    Vec::new()
                }
            };
        }
        let file = match self.read(&path) {
            Ok(file) => file,
            Err(message) => {
                self.error(quoted, message);
                return Vec::new();
            }
        };
        if self.stack.contains(&file.0) {
            self.error(quoted, format!("circular import: {} is importing this", path.display()));
            return Vec::new();
        }
        if import.names == ImportNames::All {
            return match seen.contains(&file.0) {
                true => Vec::new(),
                false => self.sheet(file, &path, seen),
            };
        }
        let items = self.sheet(file, &path, &mut HashSet::new());
        vec![Item::Module(Module { names: import.names, items, span: import.span })]
    }

    /// Where an import has its path.
    fn quoted(&self, import: &Import) -> Span {
        let text = span_text(&self.project.texts[import.span.file as usize], import.span);
        let (Some(start), Some(end)) = (text.find('"'), text.rfind('"')) else {
            return import.span;
        };
        let at = import.span.start;
        Span { start: at + start, end: at + end + 1, ..import.span }
    }
}

/// Resolves an import path: relative to the importing file's directory,
/// then to the project root; as it is written, then with `.ecl`.
pub fn resolve_path(import: &str, from: &Path, root: &Path) -> PathBuf {
    let beside = from.parent().unwrap_or(Path::new(".")).join(import);
    let in_root = root.join(import);
    let with_extension = |path: &Path| PathBuf::from(format!("{}.ecl", path.display()));
    let candidates =
        [beside.clone(), with_extension(&beside), in_root.clone(), with_extension(&in_root)];
    candidates.into_iter().find(|path| path.is_file()).unwrap_or(beside)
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
                "cw-lang-project-{}-{}",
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