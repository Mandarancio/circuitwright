//! `circuitwright-cli rule`: the linter's rules, and those that wait for the
//! user's approval.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use cw_build::rules::{self, Suggestion};
use cw_build::{Design, Settings, datasheet, model, reference};
use cw_parts::web::Reach;
use serde_json::{Value, json};

use crate::code;
use crate::error::CliError;

#[derive(Debug, PartialEq)]
pub enum RuleCommand {
    List,
    Guide,
    Show { name: String },
    /// `None` reads the rule from standard input.
    Propose { name: String, file: Option<PathBuf> },
    /// From a design that is known to be good.
    Learn { from: PathBuf, part: Option<String> },
    /// From a data sheet, which the user's language model reads.
    Extract { from: PathBuf, part: Option<String>, pages: Option<Vec<usize>> },
    Approve { name: String },
    Reject { name: String },
}

impl RuleCommand {
    pub fn parse(words: &[&str]) -> Result<Self, String> {
        let name = |name: &str| name.to_string();
        match words {
            ["list"] => Ok(Self::List),
            ["guide"] => Ok(Self::Guide),
            ["show", rule] => Ok(Self::Show { name: name(rule) }),
            ["propose", rule, "-"] => Ok(Self::Propose { name: name(rule), file: None }),
            ["propose", rule, file] => {
                Ok(Self::Propose { name: name(rule), file: Some(PathBuf::from(file)) })
            }
            ["propose", ..] => Err("rule propose needs a name and a file, or - for stdin".into()),
            ["learn", from, options @ ..] if !from.starts_with('-') => {
                let (part, None) = options_of(options)? else {
                    return Err("rule learn takes only --part <name>".into());
                };
                Ok(Self::Learn { from: PathBuf::from(from), part })
            }
            ["extract", from, options @ ..] if !from.starts_with('-') => {
                let (part, pages) = options_of(options)?;
                Ok(Self::Extract { from: PathBuf::from(from), part, pages })
            }
            ["learn" | "extract", ..] => Err(format!("rule {} needs a file", words[0])),
            ["approve", rule] => Ok(Self::Approve { name: name(rule) }),
            ["reject", rule] => Ok(Self::Reject { name: name(rule) }),
            ["show" | "approve" | "reject", ..] => Err(format!("rule {} needs one name", words[0])),
            _ => Err("rule needs list, show, guide, propose, learn, extract, approve or reject".into()),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::List => "rule list",
            Self::Guide => "rule guide",
            Self::Show { .. } => "rule show",
            Self::Propose { .. } => "rule propose",
            Self::Learn { .. } => "rule learn",
            Self::Extract { .. } => "rule extract",
            Self::Approve { .. } => "rule approve",
            Self::Reject { .. } => "rule reject",
        }
    }
}

/// `--part <name>` and `--pages 3-5,9`.
pub fn options_of(options: &[&str]) -> Result<(Option<String>, Option<Vec<usize>>), String> {
    let (mut part, mut pages) = (None, None);
    for pair in options.chunks(2) {
        match pair {
            ["--part", name] if !name.is_empty() => part = Some(name.to_string()),
            ["--pages", numbers] => pages = Some(datasheet::page_numbers(numbers)?),
            [option, ..] => return Err(format!("`{option}` is no option with a value here")),
            [] => {}
        }
    }
    Ok((part, pages))
}

/// The rules just proposed, as `rule list` shows them.
fn proposed(entry: &Path, names: &[String]) -> Vec<Value> {
    let design = Design::open_unrouted(entry);
    let waiting = rules::suggestions(entry, &rules::of(entry));
    let new = waiting.iter().filter(|one| names.contains(&one.name));
    new.map(|one| told(&design, entry, one)).collect()
}

/// The PDF meant by `from`: a file, or an address, whose PDF then is in the
/// project.
pub fn sheet(cwd: &Path, from: &Path, entry: impl Fn() -> Result<PathBuf, CliError>) -> Result<PathBuf, CliError> {
    let address = from.to_string_lossy();
    if !datasheet::is_address(&address) {
        return Ok(cwd.join(from));
    }
    datasheet::fetch(&entry()?, &address, None, Reach::Internet)
        .map_err(|message| CliError::new("not_fetched", message))
}

/// `circuitwright-cli datasheet`: the pages of a PDF that say what goes around
/// a chip, for an assistant to read, with pictures of those with a drawing.
pub fn datasheet(
    cwd: &Path,
    project: Option<&Path>,
    from: &Path,
    part: Option<&str>,
    only: Option<&[usize]>,
) -> Result<Value, CliError> {
    /// About what an assistant takes in at once, in bytes.
    const MOST: usize = 60_000;
    let refused = |message: String| CliError::new("bad_datasheet", message);
    let file = sheet(cwd, from, || code::entry(cwd, project))?;
    let pages = datasheet::pages(&file).map_err(refused)?;
    let design = code::entry(cwd, project).ok().map(|entry| Design::open_unrouted(&entry));
    let lowered = design.as_ref().and_then(|design| design.lowered.as_ref());
    // Without a chip there still are the pages.
    let (chip, unknown) = match (part, datasheet::chip(lowered, part, &pages)) {
        (Some(_), Err(error)) => return Err(refused(error)),
        (_, Ok(chip)) => (Some(chip), None),
        (_, Err(error)) => (None, Some(error)),
    };
    let pins = chip.as_ref().map_or(&[][..], |chip| &chip.pins);
    let wanted = only.map_or_else(|| datasheet::best_pages(&pages, pins), <[usize]>::to_vec);
    let (mut told, mut skipped, mut size) = (Vec::new(), Vec::new(), 0);
    for page in wanted.into_iter().filter(|page| (1..=pages.len()).contains(page)) {
        let text = &pages[page - 1];
        if size > 0 && size + text.len() > MOST {
            skipped.push(page);
            continue;
        }
        size += text.len();
        told.push((page, text));
    }
    told.sort_unstable();
    let drawn: Vec<usize> = told.iter().map(|page| page.0).collect();
    let pictures = datasheet::pictures(&file, &pages, &drawn, only.is_some());
    Ok(json!({
        "file": file,
        "page_count": pages.len(),
        "chip_unknown": unknown,
        "chip": chip.map(|chip| json!({ "symbol": chip.symbol, "pins": chip.pins })),
        "pages": told.iter().map(|(page, text)| json!({ "page": page, "text": text })).collect::<Vec<_>>(),
        "skipped": skipped,
        "pictures": pictures
            .iter()
            .map(|(page, png)| json!({ "page": page, "png": cw_ai::base64(png) }))
            .collect::<Vec<_>>(),
    }))
}

/// A rule that waits, with what it would warn of in the project now; `null`
/// when that cannot be tried, for the code has errors.
fn told(design: &Design, entry: &Path, suggestion: &Suggestion) -> Value {
    let rule = suggestion.rule.as_ref();
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let would = rule.ok().zip(design.lowered.as_ref()).map(|(rule, lowered)| {
        code::told(design, &rules::trial(lowered, &texts, &rules::of(entry), rule))
    });
    json!({
        "name": suggestion.name,
        "about": rule.ok().map(|rule| &rule.about),
        "why": rule.ok().map(|rule| &rule.why),
        "error": rule.err(),
        "replaces": suggestion.replaces,
        "would_warn": would,
        "text": suggestion.text,
    })
}

pub fn run(
    cwd: &Path,
    project: Option<&Path>,
    command: &RuleCommand,
    stdin: &str,
) -> Result<Value, CliError> {
    let refused = |message: String| CliError::new("bad_rule", message);
    if *command == RuleCommand::Guide {
        return Ok(json!({ "guide": rules::GUIDE }));
    }
    let entry = code::entry(cwd, project)?;
    match command {
        RuleCommand::Guide => unreachable!("answered above"),
        RuleCommand::List => {
            let rules = rules::of(&entry);
            let design = Design::open_unrouted(&entry);
            let all = rules.all.iter().map(|rule| {
                json!({
                    "name": rule.name,
                    "about": rule.about,
                    "why": rule.why,
                    "built_in": rule.built_in,
                    "off": rule.off,
                })
            });
            let proposed = rules::suggestions(&entry, &rules);
            Ok(json!({
                "rules": all.collect::<Vec<_>>(),
                "interfaces": rules.interfaces().collect::<Vec<_>>(),
                "wrong": rules.wrong,
                "proposed": proposed.iter().map(|one| told(&design, &entry, one)).collect::<Vec<_>>(),
            }))
        }
        RuleCommand::Show { name } => {
            let rules = rules::of(&entry);
            if let Some(rule) = rules.all.iter().find(|rule| rule.name == *name) {
                return Ok(json!({ "name": name, "built_in": rule.built_in, "text": rule.text }));
            }
            match rules::suggestions(&entry, &rules).iter().find(|one| one.name == *name) {
                Some(one) => Ok(json!({ "name": name, "waits": true, "text": one.text })),
                None => Err(refused(format!("there is no rule `{name}`"))),
            }
        }
        RuleCommand::Propose { name, file } => {
            let text = match file {
                Some(file) => std::fs::read_to_string(cwd.join(file)).map_err(|error| {
                    CliError::new("io_error", format!("cannot read {}: {error}", file.display()))
                })?,
                None => stdin.to_string(),
            };
            let suggestion = rules::propose(&entry, name, &text).map_err(refused)?;
            let mut document = told(&Design::open_unrouted(&entry), &entry, &suggestion);
            document["waits"] = json!("The rule does nothing until the user approves it.");
            Ok(document)
        }
        RuleCommand::Learn { from, part } => {
            let file = cwd.join(from);
            let learnt = reference::learn(&file, part.as_deref()).map_err(refused)?;
            let (names, refused) = datasheet::propose(&entry, &learnt.findings);
            Ok(json!({
                "proposed": proposed(&entry, &names),
                "left_out": refused,
                "unread": learnt.unread,
            }))
        }
        RuleCommand::Extract { from, part, pages: only } => {
            let file = sheet(cwd, from, || Ok(entry.clone()))?;
            let provider = model::load(&Settings::default_path().with_file_name(model::FILE))
                .map_err(|message| CliError::new("no_model", message))?;
            let never = AtomicBool::new(false);
            let (part, only) = (part.as_deref(), only.as_deref());
            let done = datasheet::extract(&entry, &provider, &file, part, only, &never)
                .map_err(|message| CliError::new("not_read", message))?;
            let read = done.read;
            Ok(json!({
                "file": file,
                "chip": done.chip.symbol,
                "model": provider.model,
                "sent_to": provider.host(),
                "pages": read.pages,
                "pictures": read.pictures,
                "pictures_failed": read.unseen,
                "skipped": read.skipped,
                "proposed": proposed(&entry, &done.proposed),
                "left_out": read.left_out,
            }))
        }
        RuleCommand::Approve { name } => {
            rules::approve(&entry, name, None).map_err(refused)?;
            Ok(json!({ "approved": name }))
        }
        RuleCommand::Reject { name } => {
            rules::reject(&entry, name).map_err(refused)?;
            Ok(json!({ "rejected": name }))
        }
    }
}
