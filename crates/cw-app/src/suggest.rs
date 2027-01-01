//! Rules for the linter out of a file that the user picks, on a thread of
//! its own: a language model may take minutes for a data sheet.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use cw_ai::Provider;
use cw_build::{Design, datasheet, draft, reference};
use cw_parts::online::{self, Offer};
use cw_parts::web::Reach;

fn rules(count: usize) -> String {
    match count {
        0 => "No new rules".into(),
        1 => "1 rule to approve in Problems".into(),
        _ => format!("{count} rules to approve in Problems"),
    }
}

/// Where the data sheet of a part in the catalogue is.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Address(String),
    /// The shop knows.
    Offer(Offer),
}

/// Fetches the data sheet of `part`, which is an id in the libraries, into
/// the project, and has rules made of it as [`rules_from`] does.
pub fn rules_of(
    entry: &Path,
    part: &str,
    source: &Source,
    provider: &Provider,
    stop: &AtomicBool,
    tell: &dyn Fn(String),
) -> String {
    let name = part.rsplit(':').next().unwrap_or(part);
    if provider.model.is_empty() {
        return NO_MODEL.into();
    }
    tell(format!("Fetching the data sheet of {name}…"));
    let address = match source {
        Source::Address(address) => Some(address.clone()),
        Source::Offer(offer) => online::datasheet(offer),
    };
    let Some(address) = address else { return "There is no data sheet for this one".into() };
    let file = match datasheet::fetch(entry, &address, Some(name), Reach::Internet) {
        Ok(file) => file,
        Err(error) => {
            return format!(
                "The data sheet of {name}: {error}. If your browser gets it, use Parts > Rules from a data sheet"
            );
        }
    };
    if stop.load(Ordering::Relaxed) {
        return "Stopped".into();
    }
    read_sheet(entry, &file, Some(part), provider, stop, tell)
}

/// Puts what `file` tells where it waits for approval, and says in a word
/// what came of it. `picked` is the part that is picked; only a chip
/// matters. `tell` hears what it is at.
pub fn rules_from(
    entry: &Path,
    file: &Path,
    picked: Option<String>,
    provider: &Provider,
    stop: &AtomicBool,
    tell: &dyn Fn(String),
) -> String {
    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let picked = picked.and_then(|picked| chip(entry, &picked));
    let pdf = file.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("pdf"));
    if !pdf {
        // The design calls it otherwise, but has the same symbol.
        return match reference::learn(file, picked.as_ref().map(|chip| chip.symbol.as_str())) {
            Err(error) => format!("{name}: {error}"),
            Ok(learnt) => {
                let (proposed, _) = datasheet::propose(entry, &learnt.findings);
                let unread = match learnt.unread.len() {
                    0 => String::new(),
                    count => format!("; {count} sheets could not be read"),
                };
                format!("{name}: {}{unread}", rules(proposed.len()))
            }
        };
    }
    let part = picked.as_ref().map(|chip| chip.reference.as_str());
    read_sheet(entry, file, part, provider, stop, tell)
}

const NO_MODEL: &str = "A language model has to read a data sheet: choose one in the Assistant";

fn read_sheet(
    entry: &Path,
    file: &Path,
    part: Option<&str>,
    provider: &Provider,
    stop: &AtomicBool,
    tell: &dyn Fn(String),
) -> String {
    if provider.model.is_empty() {
        return NO_MODEL.into();
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let at = if provider.is_local() { "on this computer".into() } else { format!("at {}", provider.host()) };
    tell(format!("{} {at} is reading {name}…", provider.model));
    match datasheet::extract(entry, provider, file, part, None, stop) {
        Err(error) => format!("{name}: {error}"),
        Ok(done) => {
            let left_out = match done.read.left_out.len() {
                0 => String::new(),
                count => format!("; {count} left out that the text does not bear out"),
            };
            format!("{name}, for {}: {}{left_out}", done.chip.symbol, rules(done.proposed.len()))
        }
    }
}

/// The chip of the project that is picked, if it is one.
fn chip(entry: &Path, picked: &str) -> Option<cw_doc::learn::Chip> {
    let lowered = Design::open_unrouted(entry).lowered?;
    cw_doc::learn::chips(&lowered).into_iter().find(|chip| chip.reference == picked)
}

/// Has the model of a chip on a bus drafted from its data sheet, and says in
/// a word what came of it.
pub fn model_from(
    entry: &Path,
    file: &Path,
    picked: Option<String>,
    provider: &Provider,
    stop: &AtomicBool,
    tell: &dyn Fn(String),
) -> String {
    if provider.model.is_empty() {
        return NO_MODEL.into();
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let at = if provider.is_local() { "on this computer".into() } else { format!("at {}", provider.host()) };
    tell(format!("{} {at} is reading {name}…", provider.model));
    let picked = picked.and_then(|picked| chip(entry, &picked));
    let part = picked.as_ref().map(|chip| chip.reference.as_str());
    match draft::extract(entry, provider, file, part, None, stop) {
        Err(error) => format!("{name}: {error}"),
        Ok(done) => {
            let left_out = match done.left_out.len() {
                0 => String::new(),
                count => format!("; {count} left out that the text does not bear out"),
            };
            format!("{name}: a model of {} to compare and approve in Problems{left_out}", done.chip.symbol)
        }
    }
}
