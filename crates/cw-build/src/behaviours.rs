//! Models of chips that someone suggests for a project, such as a language
//! model that has read a data sheet. They wait in `models/proposed` until the
//! user approves them; no line `behaviour` leads there before.

use std::path::{Path, PathBuf};

use cw_cosim::Model;
use cw_doc::{Lowered, rules};

use crate::rules::leads_out;

/// The folder of the project with the models of its chips.
pub const FOLDER: &str = "models";
/// Where suggestions wait in it.
const PROPOSED: &str = "proposed";

/// How a model is written, in Markdown.
pub const GUIDE: &str = include_str!("../../../docs/models.md");

/// The longest suggestion that is taken, in bytes.
const MOST: usize = 40_000;

/// How a line begins that names something to compare with the data sheet.
pub const CHECK: &str = "# Check: ";

/// A model that waits for the user's approval.
#[derive(Debug, Clone)]
pub struct Draft {
    pub name: String,
    pub text: String,
    /// The model, or why it cannot be read.
    pub model: Result<Model, String>,
    /// Whether there is one of that name, which it would replace.
    pub replaces: bool,
}

impl Draft {
    fn new(entry: &Path, name: String, text: String) -> Self {
        let replaces = in_force(entry, &name).exists();
        Self { model: Model::parse(&text), name, text, replaces }
    }

    /// What the data sheet does not bear out, for the user to look at.
    pub fn checks(&self) -> Vec<&str> {
        self.text.lines().filter_map(|line| line.trim().strip_prefix(CHECK)).collect()
    }
}

fn folder(entry: &Path) -> PathBuf {
    entry.parent().unwrap_or(Path::new(".")).join(FOLDER)
}

fn in_force(entry: &Path, name: &str) -> PathBuf {
    folder(entry).join(format!("{name}.toml"))
}

fn waiting(entry: &Path, name: &str) -> PathBuf {
    folder(entry).join(PROPOSED).join(format!("{name}.toml"))
}

/// The files and folders to watch.
pub fn watched(entry: &Path) -> Vec<PathBuf> {
    let own = folder(entry);
    let mut all = Vec::new();
    for folder in [own.join(PROPOSED), own] {
        all.extend(rules::files(&folder).iter().map(|(name, _)| folder.join(format!("{name}.toml"))));
        all.push(folder);
    }
    all
}

/// What waits for approval.
pub fn drafts(entry: &Path) -> Vec<Draft> {
    let files = rules::files(&folder(entry).join(PROPOSED)).into_iter();
    files.filter_map(|(name, text)| Some(Draft::new(entry, name, text.ok()?))).collect()
}

/// Puts a model where it waits for approval. The error is for who suggests.
pub fn propose(entry: &Path, name: &str, text: &str) -> Result<Draft, String> {
    if !rules::is_name(name) {
        return Err("the name of a model has small letters, digits and `-`, at most 40".into());
    }
    if text.len() > MOST {
        return Err(format!("the model is longer than {MOST} bytes"));
    }
    let draft = Draft::new(entry, name.into(), text.into());
    if let Err(why) = &draft.model {
        return Err(why.clone());
    }
    let path = waiting(entry, name);
    if leads_out(entry, &path) {
        return Err(format!("{} leads out of the project's folder", path.display()));
    }
    let failed = |error: std::io::Error| format!("cannot write {}: {error}", path.display());
    path.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(failed)?;
    std::fs::write(&path, text).map_err(failed)?;
    Ok(draft)
}

/// Takes a model that waits into use. This is for the user to say, never for
/// who suggested it. `seen` is the text that the user was shown: when the file
/// has another by now, it stays where it is.
pub fn approve(entry: &Path, name: &str, seen: Option<&str>) -> Result<(), String> {
    let path = known(entry, name)?;
    let to = in_force(entry, name);
    if leads_out(entry, &to) {
        return Err(format!("{} leads out of the project's folder", to.display()));
    }
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(failed)?;
    if seen.is_some_and(|seen| seen != text) {
        return Err(format!("the model `{name}` has changed: look at it again"));
    }
    Model::parse(&text)?;
    std::fs::write(to, text).map_err(failed)?;
    std::fs::remove_file(&path).map_err(failed)
}

/// Deletes a model that waits.
pub fn reject(entry: &Path, name: &str) -> Result<(), String> {
    let path = known(entry, name)?;
    std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn known(entry: &Path, name: &str) -> Result<PathBuf, String> {
    let path = waiting(entry, name);
    match rules::is_name(name) && path.is_file() {
        true => Ok(path),
        false => Err(format!("no model `{name}` waits for approval")),
    }
}

/// The name that the model of a chip gets, by its symbol.
pub fn name_of(symbol: &str) -> String {
    let name: String = cw_doc::learn::slug(symbol).chars().take(40).collect();
    let name = name.trim_matches('-');
    if name.is_empty() { "chip".into() } else { name.into() }
}

/// The lines that use the model of that name, for each chip of the kind that
/// has neither a program nor a model yet.
pub fn lines(lowered: &Lowered, name: &str) -> Vec<String> {
    let chips = cw_doc::learn::chips(lowered).into_iter();
    let fits = chips.filter(|chip| name_of(&chip.symbol) == name).map(|chip| chip.reference);
    let has = |reference: &String| lowered.firmware.iter().chain(&lowered.behaviours).any(|other| other.reference == *reference);
    let free = fits.filter(|reference| !has(reference));
    let called = |reference: String| lowered.paths.get(&reference).cloned().unwrap_or(reference);
    free.map(|reference| format!("behaviour {} \"{FOLDER}/{name}.toml\"", called(reference))).collect()
}
