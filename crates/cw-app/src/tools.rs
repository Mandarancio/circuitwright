//! What the assistant's model can have done for it: a search of the web, a
//! page or a data sheet read, parts looked up, the circuit simulated, and
//! rules suggested. It asks in its answer, by
//! a block for each, and gets what came of it as the next question.
//!
//! What a page says may be meant to lead a model astray. So it can only have
//! fetched what the user, the project or an earlier result has the address
//! of, for one that it makes up could carry the project away. It changes
//! nothing but the folder of data sheets and the rules that wait for the
//! user.

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use cw_ai::Provider;
use cw_ai::answer::Call;
use cw_build::{behaviours, Settings, datasheet, rules};
use cw_lang::project::ProjectFiles;
use cw_parts::web::{self, Reach};
use cw_parts::{Catalogue, Filter, online};

use crate::assistant::run_lines;

/// Something that was used, and what came of it.
#[derive(Debug, Clone, PartialEq)]
pub struct Used {
    /// For the user, in a few words.
    pub what: String,
    /// As the model gets it.
    pub result: String,
}

/// What the tools work on.
pub struct Bench {
    /// The first file of the project.
    pub entry: Option<PathBuf>,
    pub provider: Provider,
    /// All that was said by others than the model: the addresses in it may
    /// be fetched.
    pub seen: String,
    /// How many bytes a result may have.
    pub room: usize,
    pub reach: Reach,
    /// The files of the project by name, as they are in the editor.
    pub files: Vec<(String, String)>,
    /// The project as it would be with the change that is open, and whether
    /// there is one.
    pub project: Option<(ProjectFiles, bool)>,
}

/// Up to `room` bytes of a text.
fn cut(text: &str, room: usize) -> String {
    match text.char_indices().map(|(at, _)| at).find(|at| *at > room) {
        Some(end) => format!("{}\n… (cut here)", &text[..end]),
        None => text.to_string(),
    }
}

impl Bench {
    /// Does what a model asks for. `tell` hears what it is at.
    pub fn run(&self, call: &Call, stop: &AtomicBool, tell: &dyn Fn(String)) -> Used {
        let mut lines = call.text.lines().map(str::trim).filter(|line| !line.is_empty());
        let named = [&call.name].into_iter().filter(|name| !name.is_empty()).map(String::as_str);
        // The first may be behind the name, or in the block.
        let mut words = named.chain(&mut lines);
        let first = words.next().unwrap_or_default().trim_matches(['<', '>', '"', '`']).to_string();
        let second = words.next().map(|word| word.trim_matches(['<', '>', '"', '`']).to_string());
        let short = cut(&first, 80);
        let (what, result) = match call.tool.as_str() {
            "search" => {
                let words = format!("{} {}", call.name, call.text);
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                tell(format!("Searching the web for {words}"));
                (format!("Searched the web for {}", cut(&words, 80)), self.search(&words))
            }
            "find_datasheet" => {
                tell(format!("Looking for the data sheet of {short}"));
                (format!("Looked for the data sheet of {short}"), self.find(&first))
            }
            "read" => {
                tell(format!("Reading {short}"));
                (format!("Read {short}"), self.read(&first, second.as_deref()))
            }
            "learn_rules" => {
                tell(format!("Reading {short} for rules, which takes minutes"));
                (format!("Looked for rules in {short}"), self.learn(&first, second.as_deref(), stop))
            }
            "learn_model" => {
                tell(format!("Reading {short} for a model, which takes minutes"));
                (format!("Drafted a model from {short}"), self.draft(&first, second.as_deref(), stop))
            }
            "model_guide" => ("Read how models are written".into(), Ok(behaviours::GUIDE.to_string())),
            "propose_model" => (format!("Suggested the model {}", call.name), self.propose_model(&call.name, &call.text)),
            "guide" => {
                let words = format!("{} {}", call.name, call.text);
                let heading = words.split_whitespace().collect::<Vec<_>>().join(" ");
                (format!("Read the guide: {}", cut(&heading, 80)), cw_ai::prompt::section(&heading))
            }
            "rule_guide" => {
                let guide = rules::GUIDE.split("## Suggested rules").next().unwrap_or_default();
                ("Read how rules are written".into(), Ok(guide.to_string()))
            }
            "find_parts" => {
                let words = format!("{} {}", call.name, call.text);
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                (format!("Looked in the libraries for {}", cut(&words, 80)), parts(&words))
            }
            "show_part" => (format!("Looked at the part {short}"), part(&first)),
            "offers" => {
                tell(format!("Asking the shop for {short}"));
                (format!("Asked the shop for {short}"), self.offers(&first))
            }
            "read_file" => (format!("Read {short}"), self.file(&first)),
            "simulate" => {
                tell("Simulating".into());
                ("Simulated the circuit".into(), self.simulate())
            }
            "rules" => ("Looked at the linter's rules".into(), self.rules(&first)),
            "propose_rule" => (format!("Suggested the rule {}", call.name), self.propose(&call.name, &call.text)),
            other => (
                format!("Asked for {}, which there is not", cut(other, 40)),
                Err("there is no such tool".into()),
            ),
        };
        match result {
            Ok(result) => Used { what, result: cut(&result, self.room) },
            Err(error) => Used { what: format!("{what}: {error}"), result: format!("Failed: {error}") },
        }
    }

    fn on_the_web(&self) -> Result<(), String> {
        match self.provider.web {
            true => Ok(()),
            false => Err("the user has not allowed the web, in the settings of the assistant".into()),
        }
    }

    fn entry(&self) -> Result<&Path, String> {
        self.entry.as_deref().ok_or("this is no project of code".into())
    }

    fn search(&self, words: &str) -> Result<String, String> {
        self.on_the_web()?;
        let found = web::search(words)?;
        if found.is_empty() {
            return Ok("Nothing was found.".into());
        }
        let lines = found.iter().map(|one| format!("{}\n{}\n{}\n", one.title, one.address, cut(&one.about, 300)));
        Ok(lines.collect::<Vec<_>>().join("\n"))
    }

    fn find(&self, part: &str) -> Result<String, String> {
        if part.is_empty() || part.len() > 60 {
            return Err("name one part".into());
        }
        let name = part.rsplit(':').next().unwrap_or(part);
        let catalogue = Catalogue::current();
        let found = catalogue.find(&Filter { text: name.into(), ..Filter::default() });
        let entries = found.iter().map(|index| &catalogue.entries[*index]);
        let entries = entries.filter(|entry| entry.datasheet.starts_with("http"));
        let mut lines: Vec<String> =
            entries.take(4).map(|entry| format!("{} in KiCad's libraries: {}", entry.id, entry.datasheet)).collect();
        if self.provider.web
            && lines.is_empty()
            && let Ok(offers) = online::search(name)
        {
            let sheets = offers.iter().take(2);
            lines.extend(sheets.filter_map(|offer| Some(format!("{} at LCSC: {}", offer.name, online::datasheet(offer)?))));
        }
        match lines.is_empty() {
            true => Ok("Neither the libraries nor the shop have one: use search.".into()),
            false => Ok(lines.join("\n")),
        }
    }

    /// The PDF or page meant by `from`: an address, or a file in the
    /// project's folder of data sheets.
    fn sheet(&self, from: &str) -> Result<PathBuf, String> {
        let entry = self.entry()?;
        if datasheet::is_address(from) {
            self.may_fetch(from)?;
            return datasheet::fetch(entry, from, None, self.reach);
        }
        let name = from.rsplit('/').next().unwrap_or_default();
        let folder = entry.parent().unwrap_or(Path::new(".")).join(datasheet::FOLDER);
        let file = folder.join(name);
        let inside = |file: &Path| Some(file.canonicalize().ok()?.starts_with(folder.canonicalize().ok()?));
        match name.to_lowercase().ends_with(".pdf") && inside(&file) == Some(true) {
            true => Ok(file),
            false => Err(format!("`{from}` is neither an address nor a file in {}", datasheet::FOLDER)),
        }
    }

    fn may_fetch(&self, address: &str) -> Result<(), String> {
        self.on_the_web()?;
        let ends = |c: char| c.is_whitespace() || "<>\"'`()[]".contains(c);
        let known = |word: &str| word == address || word.trim_end_matches(['.', ',', ';', ':']) == address;
        match self.seen.split(ends).any(known) {
            true => Ok(()),
            false => Err("neither the user nor a result named this address: find it with search or find_datasheet, and copy it as it is".into()),
        }
    }

    fn read(&self, from: &str, about: Option<&str>) -> Result<String, String> {
        let web = datasheet::is_address(from);
        if web {
            self.may_fetch(from)?;
            let fetched = web::fetch(from, self.reach)?;
            if !fetched.is_pdf() {
                let links = web::pdfs(&fetched).into_iter().take(5).map(|to| format!("PDF: {to}\n"));
                let links: String = links.collect();
                let text = web::text_of(&String::from_utf8_lossy(&fetched.bytes));
                let room = self.room.saturating_sub(links.len() + 200);
                return Ok(format!("{links}{}", around(&text, about.unwrap_or_default(), room)));
            }
        }
        let file = self.sheet(from)?;
        let pages = datasheet::pages(&file)?;
        let words = about.unwrap_or_default().to_lowercase();
        let words: Vec<&str> = words.split(|c: char| !c.is_alphanumeric()).filter(|word| word.len() > 1).collect();
        let mut best: Vec<(usize, usize)> = pages
            .iter()
            .enumerate()
            .map(|(index, page)| {
                let page = page.to_lowercase();
                let has = words.iter().filter(|word| page.contains(**word)).count();
                let often: usize = words.iter().map(|word| page.matches(word).count().min(5)).sum();
                (has * 10 + often, index)
            })
            .filter(|page| page.0 > 0)
            .collect();
        best.sort_by_key(|(score, index)| (std::cmp::Reverse(*score), *index));
        let mut order: Vec<usize> = best.into_iter().map(|page| page.1).collect();
        if order.is_empty() {
            order = (0..pages.len()).collect();
        }
        let head = format!("{}, {} pages. Those that fit best:\n", file_name(&file), pages.len());
        let (mut told, mut size) = (Vec::new(), head.len());
        for index in order {
            let text = pages[index].lines().map(str::trim).filter(|line| !line.is_empty()).collect::<Vec<_>>().join("\n");
            if !told.is_empty() && size + text.len() + 30 > self.room {
                break;
            }
            size += text.len() + 30;
            told.push((index, text));
        }
        told.sort_unstable();
        let told = told.iter().map(|(index, text)| format!("=== page {} ===\n{text}\n", index + 1));
        Ok(head + told.collect::<String>().as_str())
    }

    fn learn(&self, from: &str, part: Option<&str>, stop: &AtomicBool) -> Result<String, String> {
        let entry = self.entry()?;
        let file = self.sheet(from)?;
        let done = datasheet::extract(entry, &self.provider, &file, part, None, stop)?;
        let mut told = format!("Read {} for {}.\n", file_name(&file), done.chip.symbol);
        let waiting = rules::suggestions(entry, &rules::of(entry));
        for name in &done.proposed {
            let rule = waiting.iter().find(|one| one.name == *name).and_then(|one| one.rule.as_ref().ok());
            told += &format!("Suggested {name}: {}\n", rule.map_or("", |rule| rule.about.as_str()));
        }
        match done.proposed.is_empty() {
            true => told += "No new rule came of it.\n",
            false => told += "They wait for the user in Problems, who approves or rejects each.\n",
        }
        for why in &done.read.left_out {
            told += &format!("Left out: {why}\n");
        }
        Ok(told)
    }

    fn draft(&self, from: &str, part: Option<&str>, stop: &AtomicBool) -> Result<String, String> {
        let entry = self.entry()?;
        let file = self.sheet(from)?;
        let done = cw_build::draft::extract(entry, &self.provider, &file, part, None, stop)?;
        let mut told = format!("The model {} waits for the user in Problems, who compares and approves it:\n{}\n", done.draft.name, done.draft.text);
        for why in &done.left_out {
            told += &format!("Left out: {why}\n");
        }
        Ok(told)
    }

    fn propose_model(&self, name: &str, text: &str) -> Result<String, String> {
        behaviours::propose(self.entry()?, name, text)?;
        Ok(format!("The model {name} waits for the user in Problems, who approves or rejects it."))
    }

    fn offers(&self, part: &str) -> Result<String, String> {
        self.on_the_web()?;
        if part.is_empty() || part.len() > 60 {
            return Err("name one part".into());
        }
        let offers = online::search(part)?;
        let lines = offers.iter().take(8).map(|offer| {
            let price = offer.price.map_or("no price".into(), |price| format!("{price} USD"));
            let basic = if offer.is_basic { ", basic part" } else { "" };
            format!(
                "C{} {} in {}: {price}, {} in stock{basic}. {}",
                offer.lcsc, offer.name, offer.package, offer.stock, offer.description
            )
        });
        let lines: Vec<String> = lines.collect();
        Ok(if lines.is_empty() { "The shop has none.".into() } else { lines.join("\n") })
    }

    fn file(&self, name: &str) -> Result<String, String> {
        let file = self.files.iter().find(|file| file.0 == name.trim_start_matches("./"));
        let names = || self.files.iter().map(|file| file.0.as_str()).collect::<Vec<_>>().join(", ");
        file.map(|file| file.1.clone()).ok_or_else(|| format!("there is no such file; there are {}", names()))
    }

    fn simulate(&self) -> Result<String, String> {
        let (files, changed) = self.project.as_ref().ok_or("this is no project of code")?;
        let (lowered, problems) = cw_doc::lower_project(files);
        let Some(lowered) = lowered else {
            let errors = problems.iter().filter(|problem| problem.severity == cw_lang::Severity::Error);
            let errors: Vec<&str> = errors.map(|problem| problem.message.as_str()).take(8).collect();
            return Err(format!("the code has errors: {}", errors.join("; ")));
        };
        let settings = Settings::load().unwrap_or_default();
        let analyses = cw_build::sim::analyses_of(&files.document);
        let run = cw_build::sim::run_all(&lowered, &analyses, &settings);
        let head = if *changed { "With your last change, which the user has not taken yet:" } else { "The project as it is:" };
        let mut lines = vec![head.to_string()];
        let voltages = run.voltages.iter().map(|(net, volts)| (net.as_str(), *volts));
        lines.extend(run_lines(run.error.as_deref(), &run.outcomes, &run.skipped, voltages, run.thermal.as_ref()));
        for series in run.plot.iter().flat_map(|plot| &plot.series).filter(|series| series.len() > 1).take(20) {
            let real = || series.y.iter().copied().filter(|y| y.is_finite());
            let (Some(least), Some(most)) = (real().reduce(f64::min), real().reduce(f64::max)) else { continue };
            let unit = series.unit.suffix();
            lines.push(format!("curve {}: from {least:.4} to {most:.4} {unit}", series.name));
        }
        Ok(lines.join("\n"))
    }

    fn rules(&self, name: &str) -> Result<String, String> {
        let entry = self.entry()?;
        let rules = rules::of(entry);
        if !name.is_empty() {
            let rule = rules.all.iter().find(|rule| rule.name == name);
            return rule.map(|rule| rule.text.clone()).ok_or(format!("there is no rule {name} in force"));
        }
        let mut lines: Vec<String> = rules
            .all
            .iter()
            .map(|rule| format!("{}{}: {}", rule.name, if rule.off { " (off)" } else { "" }, rule.about))
            .collect();
        for one in rules::suggestions(entry, &rules) {
            lines.push(format!("{} (waits for approval)", one.name));
        }
        Ok(lines.join("\n"))
    }

    fn propose(&self, name: &str, text: &str) -> Result<String, String> {
        let entry = self.entry()?;
        rules::propose(entry, name, text)?;
        Ok(format!("The rule {name} waits for the user in Problems, who approves or rejects it."))
    }
}

/// The parts of the libraries that fit some words.
fn parts(words: &str) -> Result<String, String> {
    if words.is_empty() {
        return Err("say what to look for".into());
    }
    let catalogue = Catalogue::current();
    let found = catalogue.find(&Filter { text: words.into(), ..Filter::default() });
    let lines = found.iter().take(15).map(|index| {
        let entry = &catalogue.entries[*index];
        format!("\"{}\", {} pins: {}", entry.id, entry.pins, entry.description)
    });
    let lines: Vec<String> = lines.collect();
    match lines.is_empty() {
        true => Ok("The libraries have none: try fewer or other words.".into()),
        false => Ok(format!("{} fit; the first:\n{}", found.len(), lines.join("\n"))),
    }
}

/// What the libraries know of a part: its pins by name, to connect them.
fn part(id: &str) -> Result<String, String> {
    let found = cw_kicad::installed::symbol(id)
        .map_err(|_| format!("the libraries have no {id}: find its id with find_parts"))?;
    let mut told = format!("{id}\nPins, as number and name:\n");
    for pin in &found.symbol.pins {
        told += &format!("{} {} ({:?})\n", pin.number, pin.name, pin.pin_type);
    }
    let catalogue = Catalogue::current();
    if let Some(entry) = catalogue.entries.iter().find(|entry| entry.sort == cw_parts::Sort::Part && entry.id == id) {
        for (name, value) in [("Usual footprint", &entry.footprint), ("Data sheet", &entry.datasheet)] {
            if !value.is_empty() {
                told += &format!("{name}: {value}\n");
            }
        }
    }
    Ok(told)
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// The lines of a text that have some of the words, with those around them,
/// or its beginning.
fn around(text: &str, words: &str, room: usize) -> String {
    if text.len() <= room {
        return text.to_string();
    }
    let words = words.to_lowercase();
    let words: Vec<&str> = words.split_whitespace().filter(|word| word.len() > 1).collect();
    let lines: Vec<&str> = text.lines().collect();
    let has = |line: &str| {
        let line = line.to_lowercase();
        words.iter().any(|word| line.contains(word))
    };
    let mut wanted = vec![false; lines.len()];
    for at in (0..lines.len()).filter(|at| has(lines[*at])) {
        let last = (at + 4).min(lines.len());
        wanted[at.saturating_sub(2)..last].fill(true);
    }
    if !wanted.contains(&true) {
        return cut(text, room);
    }
    let found: Vec<&str> = lines.iter().zip(&wanted).filter(|line| *line.1).map(|line| *line.0).collect();
    cut(&found.join("\n"), room)
}
