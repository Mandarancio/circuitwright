//! `circuitwright-cli model`: the models of chips on a bus that wait for the
//! user's approval, and new ones.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use cw_build::behaviours::{self, Draft};
use cw_build::{Design, Settings, draft, model};
use serde_json::{Value, json};

use crate::code;
use crate::error::CliError;
use crate::rule::{options_of, sheet};

#[derive(Debug, PartialEq)]
pub enum ModelCommand {
    List,
    Guide,
    /// `None` reads the model from standard input.
    Propose { name: String, file: Option<PathBuf> },
    /// From a data sheet, which the user's language model reads.
    Extract { from: PathBuf, part: Option<String>, pages: Option<Vec<usize>> },
    Approve { name: String },
    Reject { name: String },
}

impl ModelCommand {
    pub fn parse(words: &[&str]) -> Result<Self, String> {
        match words {
            ["list"] => Ok(Self::List),
            ["guide"] => Ok(Self::Guide),
            ["propose", name, file] => {
                let file = (*file != "-").then(|| PathBuf::from(file));
                Ok(Self::Propose { name: name.to_string(), file })
            }
            ["propose", ..] => Err("model propose needs a name and a file, or - for stdin".into()),
            ["extract", from, options @ ..] if !from.starts_with('-') => {
                let (part, pages) = options_of(options)?;
                Ok(Self::Extract { from: PathBuf::from(from), part, pages })
            }
            ["extract", ..] => Err("model extract needs a file".into()),
            ["approve", name] => Ok(Self::Approve { name: name.to_string() }),
            ["reject", name] => Ok(Self::Reject { name: name.to_string() }),
            ["approve" | "reject", ..] => Err(format!("model {} needs one name", words[0])),
            _ => Err("model needs list, guide, propose, extract, approve or reject".into()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::List => "model list",
            Self::Guide => "model guide",
            Self::Propose { .. } => "model propose",
            Self::Extract { .. } => "model extract",
            Self::Approve { .. } => "model approve",
            Self::Reject { .. } => "model reject",
        }
    }
}

fn told(draft: &Draft) -> Value {
    let model = draft.model.as_ref();
    json!({
        "name": draft.name,
        "about": model.ok().map(|model| &model.about),
        "error": model.err(),
        "replaces": draft.replaces,
        "check": draft.checks(),
        "text": draft.text,
    })
}

pub fn run(cwd: &Path, project: Option<&Path>, command: &ModelCommand, stdin: &str) -> Result<Value, CliError> {
    let refused = |message: String| CliError::new("bad_model", message);
    if *command == ModelCommand::Guide {
        return Ok(json!({ "guide": behaviours::GUIDE }));
    }
    let entry = code::entry(cwd, project)?;
    let lines = |name: &str| {
        let lowered = Design::open_unrouted(&entry).lowered;
        lowered.map(|lowered| behaviours::lines(&lowered, name)).unwrap_or_default()
    };
    match command {
        ModelCommand::Guide => unreachable!("answered above"),
        ModelCommand::List => {
            let lowered = Design::open_unrouted(&entry).lowered;
            let used = lowered.iter().flat_map(|lowered| &lowered.behaviours);
            let used = used.map(|one| json!({ "part": one.reference, "file": one.file }));
            Ok(json!({
                "models": used.collect::<Vec<_>>(),
                "proposed": behaviours::drafts(&entry).iter().map(told).collect::<Vec<_>>(),
            }))
        }
        ModelCommand::Propose { name, file } => {
            let text = match file {
                Some(file) => std::fs::read_to_string(cwd.join(file)).map_err(|error| {
                    CliError::new("io_error", format!("cannot read {}: {error}", file.display()))
                })?,
                None => stdin.to_string(),
            };
            let mut document = told(&behaviours::propose(&entry, name, &text).map_err(refused)?);
            document["waits"] = json!("The model does nothing until the user approves it.");
            Ok(document)
        }
        ModelCommand::Extract { from, part, pages } => {
            let file = sheet(cwd, from, || Ok(entry.clone()))?;
            let provider = model::load(&Settings::default_path().with_file_name(model::FILE))
                .map_err(|message| CliError::new("no_model", message))?;
            let never = AtomicBool::new(false);
            let done = draft::extract(&entry, &provider, &file, part.as_deref(), pages.as_deref(), &never)
                .map_err(|message| CliError::new("not_read", message))?;
            Ok(json!({
                "file": file,
                "chip": done.chip.symbol,
                "model": provider.model,
                "sent_to": provider.host(),
                "pages": done.pages,
                "skipped": done.skipped,
                "proposed": told(&done.draft),
                "left_out": done.left_out,
            }))
        }
        ModelCommand::Approve { name } => {
            behaviours::approve(&entry, name, None).map_err(refused)?;
            Ok(json!({ "approved": name, "add_to_code": lines(name) }))
        }
        ModelCommand::Reject { name } => {
            behaviours::reject(&entry, name).map_err(refused)?;
            Ok(json!({ "rejected": name }))
        }
    }
}
