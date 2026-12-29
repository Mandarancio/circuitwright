//! The rules of the linter that someone suggests for a project, a language
//! model for instance. They wait in `rules/proposed`, where the linter does
//! not look, until the user approves them.

use std::path::{Path, PathBuf};

use cw_doc::rules::{self, FOLDER, Rule, Rules};
use cw_doc::Lowered;
use cw_lang::Diagnostic;

/// Where suggestions wait, in the folder of the project's rules.
const PROPOSED: &str = "proposed";

/// How a rule is written, in Markdown.
pub const GUIDE: &str = include_str!("../../../docs/rules.md");

/// The longest suggestion that is taken, in bytes.
const MOST: usize = 10_000;

/// A rule that waits for the user's approval.
#[derive(Debug, Clone)]
pub struct Suggestion {
    pub name: String,
    pub text: String,
    /// The rule, or why it cannot be read.
    pub rule: Result<Rule, String>,
    /// Whether there is one of that name, which it would replace.
    pub replaces: bool,
}

fn folder(entry: &Path) -> &Path {
    entry.parent().unwrap_or(Path::new("."))
}

fn in_force(entry: &Path, name: &str) -> PathBuf {
    folder(entry).join(FOLDER).join(format!("{name}.toml"))
}

fn waiting(entry: &Path, name: &str) -> PathBuf {
    folder(entry).join(FOLDER).join(PROPOSED).join(format!("{name}.toml"))
}

/// The rules of the project whose first file is `entry`.
pub fn of(entry: &Path) -> Rules {
    Rules::of(folder(entry))
}

/// The files and folders to watch: when one of them changes, so may what the
/// linter says and what waits.
pub fn watched(entry: &Path) -> Vec<PathBuf> {
    let own = folder(entry).join(FOLDER);
    let proposed = own.join(PROPOSED);
    let mut all = Vec::new();
    for folder in [own, proposed] {
        let files = rules::files(&folder);
        all.extend(files.iter().map(|(name, _)| folder.join(format!("{name}.toml"))));
        all.push(folder);
    }
    all
}

fn suggestion(rules: &Rules, name: String, text: String) -> Suggestion {
    let replaces = rules.knows(&name);
    Suggestion { rule: rules.read(&name, &text), name, text, replaces }
}

/// What waits for approval.
pub fn suggestions(entry: &Path, rules: &Rules) -> Vec<Suggestion> {
    let files = rules::files(&folder(entry).join(FOLDER).join(PROPOSED)).into_iter();
    files.filter_map(|(name, text)| Some(suggestion(rules, name, text.ok()?))).collect()
}

/// What a rule would warn of in a circuit whose files have the `texts`.
pub fn trial(lowered: &Lowered, texts: &[&str], rules: &Rules, rule: &Rule) -> Vec<Diagnostic> {
    let mut rules = rules.clone();
    rules.put(rule.clone());
    let mut found = cw_doc::lint(lowered, texts, &rules);
    found.retain(|problem| problem.rule.as_deref() == Some(&rule.name));
    found
}

/// Whether a way leads out of the project's folder, by a link in it: what is
/// suggested must not be written elsewhere.
pub(crate) fn leads_out(entry: &Path, path: &Path) -> bool {
    let Ok(root) = folder(entry).canonicalize() else { return true };
    let there = path.ancestors().find_map(|part| part.canonicalize().ok());
    path.is_symlink() || there.is_none_or(|there| !there.starts_with(&root))
}

/// Puts a rule where it waits for approval. The error is for who suggests.
pub fn propose(entry: &Path, name: &str, text: &str) -> Result<Suggestion, String> {
    if text.len() > MOST {
        return Err(format!("the rule is longer than {MOST} bytes"));
    }
    let suggestion = suggestion(&of(entry), name.to_string(), text.to_string());
    if let Err(error) = &suggestion.rule {
        return Err(error.clone());
    }
    let path = waiting(entry, name);
    if leads_out(entry, &path) {
        return Err(format!("{} leads out of the project's folder", path.display()));
    }
    let failed = |error: std::io::Error| format!("cannot write {}: {error}", path.display());
    path.parent().map_or(Ok(()), std::fs::create_dir_all).map_err(failed)?;
    std::fs::write(&path, text).map_err(failed)?;
    Ok(suggestion)
}

/// Puts a rule that waits in force. This is for the user to say, never for
/// who suggested it. `seen` is the text that the user was shown: when the
/// file has another by now, it stays where it is.
pub fn approve(entry: &Path, name: &str, seen: Option<&str>) -> Result<(), String> {
    let path = known(entry, name)?;
    let failed = |error: std::io::Error| format!("{}: {error}", path.display());
    let text = std::fs::read_to_string(&path).map_err(failed)?;
    if seen.is_some_and(|seen| seen != text) {
        return Err(format!("the rule `{name}` has changed: look at it again"));
    }
    of(entry).read(name, &text)?;
    // The text that was read, whatever the file has become since.
    std::fs::write(in_force(entry, name), text).map_err(failed)?;
    std::fs::remove_file(&path).map_err(failed)
}

/// Deletes a rule that waits.
pub fn reject(entry: &Path, name: &str) -> Result<(), String> {
    let path = known(entry, name)?;
    std::fs::remove_file(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn known(entry: &Path, name: &str) -> Result<PathBuf, String> {
    let path = waiting(entry, name);
    match rules::is_name(name) && path.is_file() {
        true => Ok(path),
        false => Err(format!("no rule `{name}` waits for approval")),
    }
}
