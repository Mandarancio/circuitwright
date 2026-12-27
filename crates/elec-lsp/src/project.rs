//! A design's files with what their names mean.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;

use elec_lang::lexer::{Token, lex};
use elec_lang::project::{self, ProjectFiles};
use elec_lang::{Diagnostic, Span};

use crate::index::Index;

/// A place in a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub path: PathBuf,
    pub start: usize,
    pub end: usize,
}

/// The nets of a design by name, and each pin's net.
#[derive(Debug, Default)]
pub(crate) struct Nets {
    pub by_pin: HashMap<(String, String), String>,
    pub pins: HashMap<String, Vec<String>>,
}

#[derive(Debug)]
pub struct Project {
    pub files: ProjectFiles,
    pub index: Index,
    /// Made when first asked for: it takes longer than the rest.
    nets: OnceLock<Nets>,
}

impl Project {
    pub fn new(files: ProjectFiles) -> Self {
        let index = Index::new(&files);
        Self { files, index, nets: OnceLock::new() }
    }

    /// Reads the design that begins with `entry`; see
    /// [`project::resolve_with`].
    pub fn open(entry: &Path, root: &Path, unsaved: &dyn Fn(&Path) -> Option<String>) -> Self {
        Self::new(project::resolve_with(entry, root, unsaved))
    }

    /// The number of a file.
    pub fn file(&self, path: &Path) -> Option<u32> {
        let same = |other: &PathBuf| same_file(other, path);
        self.files.files.iter().position(same).map(|file| file as u32)
    }

    pub(crate) fn text(&self, file: u32) -> &str {
        self.files.texts.get(file as usize).map_or("", String::as_str)
    }

    pub(crate) fn slice(&self, span: Span) -> &str {
        self.text(span.file).get(span.start..span.end).unwrap_or_default()
    }

    pub fn place(&self, span: Span) -> Option<Place> {
        let path = clean(self.files.files.get(span.file as usize)?);
        Some(Place { path, start: span.start, end: span.end })
    }

    /// All that is wrong with the design, or looks it.
    pub fn problems(&self) -> Vec<Diagnostic> {
        let mut problems = self.files.diagnostics.clone();
        if problems.is_empty() {
            match elec_doc::lower_unrouted(&self.files.document) {
                Ok(lowered) => problems = lowered.warnings,
                Err(error) => problems.push(Diagnostic::error(error.span, error.message)),
            }
        }
        problems
    }

    pub(crate) fn nets(&self) -> &Nets {
        self.nets.get_or_init(|| {
            let mut nets = Nets::default();
            let sound = self.files.diagnostics.is_empty();
            let lowered = sound.then(|| elec_doc::lower_unrouted(&self.files.document).ok());
            let Some(lowered) = lowered.flatten() else { return nets };
            let netlist = elec_netlist::resolve(&lowered.schematic, &lowered.library);
            let references: HashMap<_, _> = netlist
                .symbols
                .iter()
                .map(|symbol| (symbol.uuid, elec_thermal::reference_of(symbol)))
                .collect();
            for net in netlist.nets {
                // One nobody named goes by an id.
                let named = uuid::Uuid::parse_str(&net.name).is_err();
                for pin in net.pins {
                    let Some(part) = references.get(&pin.symbol) else { continue };
                    if part.starts_with('#') {
                        continue;
                    }
                    if named {
                        let key = (part.clone(), pin.number.clone());
                        nets.by_pin.insert(key, net.name.clone());
                    }
                    let pins = nets.pins.entry(net.name.clone()).or_default();
                    pins.push(format!("{part}.{}", pin.number));
                }
            }
            nets
        })
    }

    /// Where what is at `offset` is defined: a name, or the file an import
    /// names.
    pub fn definition(&self, file: u32, offset: usize) -> Option<Place> {
        if let Some(used) = self.index.at(file, offset) {
            let symbol = match &used.target {
                crate::Target::Symbol(symbol) => *symbol,
                // Pins the language knows are defined with their part.
                crate::Target::Pin(part, _) => *part,
                crate::Target::Kind(_) => return None,
            };
            return self.place(self.index.symbols[symbol].def?);
        }
        let text = self.text(file);
        let start = text[..offset.min(text.len())].rfind('\n').map_or(0, |end| end + 1);
        let line = text[start..].lines().next()?;
        let (tokens, _) = lex(line);
        let import = matches!(tokens.first(), Some(Token::Ident { name, .. }) if name == "import");
        let quoted = tokens.iter().find_map(|token| match token {
            Token::Str { value, span } => Some((value, span)),
            _ => None,
        });
        let (path, span) = quoted.filter(|_| import)?;
        if !(start + span.start..=start + span.end).contains(&offset) {
            return None;
        }
        let from = self.files.files.get(file as usize)?;
        // The root is only for paths not found beside the file, and the
        // project has been read with it: the answer is among its files.
        let beside = project::resolve_path(path, from, from.parent()?);
        let name = Path::new(path);
        let known = self.files.files.iter().find(|file| {
            same_file(file, &beside) || file.ends_with(name) || file.with_extension("").ends_with(name)
        })?;
        Some(Place { path: clean(known), start: 0, end: 0 })
    }
}

/// A path without `.` and `..`, which files that are imported have.
pub(crate) fn clean(path: &Path) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(clean.components().next_back(), Some(Component::Normal(_))) => {
                clean.pop();
            }
            part => clean.push(part),
        }
    }
    clean
}

/// Whether two paths are of one file, however they are written.
pub fn same_file(a: &Path, b: &Path) -> bool {
    a == b
        || clean(a) == clean(b)
        || a.file_name() == b.file_name()
            && match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
                (Ok(a), Ok(b)) => a == b,
                _ => false,
            }
}

/// The folder of the project `file` is in: the nearest one up to `top` with
/// a `main.ecl`, or else `top`.
pub fn root_of(file: &Path, top: Option<&Path>) -> PathBuf {
    let beside = file.parent().unwrap_or(Path::new("."));
    let top = top.filter(|top| file.starts_with(top)).unwrap_or(beside);
    let within = |folder: &&Path| folder.starts_with(top);
    let mut folders = beside.ancestors().take_while(within);
    folders.find(|folder| folder.join("main.ecl").is_file()).unwrap_or(top).to_path_buf()
}

/// The code in a project's folder, `main.ecl` first. Not deeper than four
/// folders, nor without end: it may be someone's home.
pub fn code_files(root: &Path) -> Vec<PathBuf> {
    const DEPTH: usize = 4;
    const MOST: usize = 500;
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    for _ in 0..DEPTH {
        for folder in std::mem::take(&mut folders) {
            let entries = std::fs::read_dir(&folder).into_iter().flatten().flatten();
            let mut paths: Vec<PathBuf> = entries.map(|entry| entry.path()).collect();
            paths.sort();
            for path in paths {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if name.starts_with('.') || name == "target" || name == "node_modules" {
                    continue;
                }
                if path.is_dir() {
                    folders.push(path);
                } else if path.extension().is_some_and(|e| e == "ecl") && found.len() < MOST {
                    found.push(path);
                }
            }
        }
    }
    found.sort_by_key(|path| *path != root.join("main.ecl"));
    found
}
