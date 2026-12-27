//! Finding and renaming things in all the files of a project's folder.
//!
//! A new name can change what the code means: a net called like another is
//! joined to it, and `R1 = 10k` is a resistor for its name. So the edits are
//! tried first, and refused when anything but the name is different.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use elec_lang::lexer::{Token, lex};
use elec_lang::{Severity, Span};

use crate::index::{Kind, Target};
use crate::project::{Place, Project, clean, code_files, same_file};

/// What to put in place of parts of files, by file, the first first.
pub type Edits = BTreeMap<PathBuf, Vec<(usize, usize, String)>>;

/// A text with edits made to it.
pub fn apply(text: &str, edits: &[(usize, usize, String)]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (start, end, new) in edits {
        out.push_str(&text[at..*start]);
        out.push_str(new);
        at = *end;
    }
    out + &text[at..]
}

type Unsaved<'a> = &'a dyn Fn(&Path) -> Option<String>;

/// The designs in a folder: one for each file that is in no other.
fn projects(root: &Path, open: &Path, unsaved: Unsaved) -> Vec<Project> {
    let mut files = code_files(root);
    if !files.iter().any(|file| same_file(file, open)) {
        files.push(open.to_path_buf());
    }
    let mut projects: Vec<Project> = Vec::new();
    for file in &files {
        if !projects.iter().any(|project| project.file(file).is_some()) {
            let project = Project::open(file, root, unsaved);
            // One read before may be a part of this.
            projects.retain(|other| project.file(&other.files.files[0]).is_none());
            projects.push(project);
        }
    }
    projects
}

/// The targets in each project that are the same thing, with their places.
fn same(projects: &[Project], path: &Path, offset: usize) -> (Vec<Option<Target>>, Vec<Place>) {
    let mut targets: Vec<Option<Target>> = vec![None; projects.len()];
    let mut places: Vec<Place> = Vec::new();
    for (project, target) in projects.iter().zip(&mut targets) {
        let used = project.file(path).and_then(|file| project.index.at(file, offset));
        *target = used.map(|used| used.target.clone());
        // In a shared file they are the same; the rest is found from here.
        if target.is_some() {
            add(project, target, &mut places);
            break;
        }
    }
    // Any other design that has one of these places means the same by it.
    loop {
        let mut more = false;
        for (project, target) in projects.iter().zip(&mut targets) {
            if target.is_some() {
                continue;
            }
            *target = places.iter().find_map(|place| {
                let used = project.index.at(project.file(&place.path)?, place.start)?;
                (used.span.start == place.start).then(|| used.target.clone())
            });
            if target.is_some() {
                add(project, target, &mut places);
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    places.sort_by(|a, b| (&a.path, a.start).cmp(&(&b.path, b.start)));
    (targets, places)
}

fn add(project: &Project, target: &Option<Target>, places: &mut Vec<Place>) {
    let Some(target) = target else { return };
    for used in project.index.uses_of(target) {
        if let Some(place) = project.place(used.span)
            && !places.contains(&place)
        {
            places.push(place);
        }
    }
}

/// Every place in the project's folder where the thing at `offset` is
/// named, its definition included.
pub fn references(root: &Path, path: &Path, offset: usize, unsaved: Unsaved) -> Vec<Place> {
    same(&projects(root, path, unsaved), path, offset).1
}

/// The name at `offset` if it can be renamed, or why it cannot.
pub fn renamable(project: &Project, file: u32, offset: usize) -> Result<(String, Span), String> {
    let used = project.index.at(file, offset).ok_or("There is no name here")?;
    let text = project.slice(used.span).to_string();
    match &used.target {
        Target::Symbol(symbol) => {
            let symbol = &project.index.symbols[*symbol];
            if symbol.def.is_none() {
                return Err("GND is a name of the language".into());
            }
            if symbol.kind == Kind::Pin && symbol.name != text {
                return Err("This is a pin's number: rename the pin by its name".into());
            }
            if symbol.kind == Kind::Pin && text.starts_with(|c: char| c.is_ascii_digit()) {
                return Err("This pin has no name, only a number".into());
            }
            Ok((text, used.span))
        }
        _ => Err(format!("`{text}` is a name of the language")),
    }
}

/// The edits that call the thing at `offset` by another name, wherever it is
/// used.
pub fn rename(
    root: &Path,
    path: &Path,
    offset: usize,
    new: &str,
    unsaved: Unsaved,
) -> Result<Edits, String> {
    let new = new.trim();
    if !matches!(lex(new).0.as_slice(), [Token::Ident { .. }, Token::Eof]) {
        return Err(format!("`{new}` is not a name: use letters, digits and `_`"));
    }
    let before = projects(root, path, unsaved);
    let here = before.iter().find_map(|project| Some((project, project.file(path)?)));
    let (project, file) = here.ok_or("The file is not in the project")?;
    let (old, _) = renamable(project, file, offset)?;
    if old == new {
        return Ok(Edits::new());
    }
    let (targets, places) = same(&before, path, offset);
    let mut edits = Edits::new();
    for place in &places {
        // By another name, as the net of `V5 = rail("USB", 5V)`, or a pin by
        // its number, it stays as it is.
        let text = before.iter().find_map(|project| Some(project.text(project.file(&place.path)?)));
        if text.and_then(|text| text.get(place.start..place.end)) == Some(old.as_str()) {
            let edit = (place.start, place.end, new.to_string());
            edits.entry(place.path.clone()).or_default().push(edit);
        }
    }

    // Try it.
    let changed = |path: &Path| {
        let text = unsaved(path).or_else(|| std::fs::read_to_string(path).ok())?;
        match edits.iter().find(|(edited, _)| same_file(edited, path)) {
            Some((_, edits)) => Some(apply(&text, edits)),
            None => Some(text),
        }
    };
    for (project, target) in before.iter().zip(targets) {
        if target.is_none() {
            continue;
        }
        let after = Project::open(&project.files.files[0], root, &changed);
        // The same names have to mean the same things, one for one.
        let meanings = |project: &Project| -> Vec<Target> {
            project.index.uses.iter().map(|used| used.target.clone()).collect()
        };
        if meanings(project) != meanings(&after) {
            return Err(format!("`{new}` is already the name of something else"));
        }
        let errors = |project: &Project| -> Vec<String> {
            let problems = project.problems().into_iter();
            let errors = problems.filter(|problem| problem.severity == Severity::Error);
            errors.map(|error| error.message).collect()
        };
        let (old_errors, new_errors) = (errors(project), errors(&after));
        if new_errors.len() > old_errors.len() {
            let error = &new_errors[new_errors.len() - 1];
            return Err(format!("It cannot be called `{new}`: {error}"));
        }
    }
    Ok(edits.into_iter().map(|(path, edits)| (clean(&path), edits)).collect())
}
