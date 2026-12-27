//! `circuitwright-cli part`: the catalogue of the libraries, parts on sale
//! and importing.

use std::path::{Path, PathBuf};

use cw_build::Settings;
use cw_kicad::installed::{self, Origin};
use cw_parts::{Catalogue, Entry, Filter, Sort, easyeda, import, online, sites};
use serde_json::{Value, json};

use crate::error::CliError;

#[derive(Debug, PartialEq)]
pub enum PartCommand {
    Search { text: String, footprints: bool },
    Show { id: String },
    Online { text: String },
    Import { from: String, mine: bool },
    /// Where else to look for a part.
    Sites { text: String },
    /// The drawings of EasyEDA for a part by its number at LCSC.
    Fetch { lcsc: u64, mine: bool },
}

impl PartCommand {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Search { .. } => "part search",
            Self::Show { .. } => "part show",
            Self::Online { .. } => "part online",
            Self::Import { .. } => "part import",
            Self::Fetch { .. } => "part fetch",
            Self::Sites { .. } => "part sites",
        }
    }

    /// Reads the words after `part`.
    pub fn parse(words: &[&str]) -> Result<Self, String> {
        let [command, rest @ ..] = words else {
            return Err("part needs search, show, online, sites, import or fetch".to_string());
        };
        let flag = match *command {
            "search" => "--footprints",
            "import" | "fetch" => "--mine",
            _ => "",
        };
        let set = rest.contains(&flag);
        let rest: Vec<&str> = rest.iter().copied().filter(|word| *word != flag).collect();
        if let Some(option) = rest.iter().find(|word| word.starts_with("--")) {
            return Err(format!("unknown option `{option}`"));
        }
        let text = rest.join(" ");
        match (*command, rest.len()) {
            ("search" | "online" | "sites" | "show" | "import" | "fetch", 0) => Err(format!("part {command} needs to know what")),
            ("search", _) => Ok(Self::Search { text, footprints: set }),
            ("sites", _) => Ok(Self::Sites { text }),
            ("online", _) => Ok(Self::Online { text }),
            ("show", 1) => Ok(Self::Show { id: text }),
            ("import", 1) => Ok(Self::Import { from: text, mine: set }),
            ("fetch", 1) => {
                let lcsc = text.trim_start_matches(['C', 'c']).parse();
                let lcsc = lcsc.map_err(|_| format!("`{text}` is no number of LCSC, such as C7593"))?;
                Ok(Self::Fetch { lcsc, mine: set })
            }
            ("show" | "import" | "fetch", _) => Err(format!("part {command} takes one at a time")),
            _ => Err(format!("unknown command `part {command}`")),
        }
    }
}

/// The most that a search prints.
const MOST: usize = 50;

fn origin(entry: &Entry) -> &'static str {
    match entry.origin {
        Origin::Project => "project",
        Origin::User => "user",
        Origin::KiCad => "kicad",
    }
}

fn told(entry: &Entry) -> Value {
    let mut told = json!({
        "id": entry.id,
        "category": entry.group,
        "description": entry.description,
        "library": origin(entry),
    });
    match entry.sort {
        Sort::Part => {
            told["pins"] = json!(entry.pins);
            told["footprint"] = json!(entry.footprint);
            told["datasheet"] = json!(entry.datasheet);
        }
        Sort::Footprint => {
            told["pads"] = json!(entry.pins);
            told["model"] = json!(entry.model);
            if let Some(stand_in) = cw_pcb::library::stand_in(&entry.id) {
                told["model"] = json!(true);
                told["model_of"] = json!(stand_in.of);
            }
        }
    }
    told
}

/// The folder of the project, which may be named by its file.
fn root(cwd: &Path, project: Option<&Path>) -> PathBuf {
    let path = project.map_or(cwd.to_path_buf(), |project| cwd.join(project));
    if path.is_file() { path.parent().unwrap_or(cwd).to_path_buf() } else { path }
}

pub fn run(cwd: &Path, project: Option<&Path>, command: &PartCommand) -> Result<Value, CliError> {
    let root = root(cwd, project);
    installed::use_project(&root);
    match command {
        PartCommand::Fetch { lcsc, mine } => {
            let settings = Settings::load().map_err(|error| CliError::new("bad_settings", error.to_string()))?;
            fetch(&root, settings.easyeda, *lcsc, *mine)
        }
        PartCommand::Search { text, footprints } => {
            let catalogue = Catalogue::current();
            let sort = if *footprints { Sort::Footprint } else { Sort::Part };
            let found = catalogue.search(&Filter { sort, text: text.clone(), ..Filter::default() });
            let shown: Vec<Value> = found.iter().take(MOST).map(|entry| told(entry)).collect();
            Ok(json!({ "count": found.len(), "found": shown }))
        }
        PartCommand::Show { id } => {
            let catalogue = Catalogue::current();
            let entry = catalogue.get(Sort::Part, id).or_else(|| catalogue.get(Sort::Footprint, id));
            let entry = entry.ok_or_else(|| CliError::new("not_found", format!("no library has `{id}`")))?;
            let mut shown = told(entry);
            if entry.sort == Sort::Part {
                let pins = cw_doc::kind_pins(id, None).unwrap_or_default();
                let pins = pins.into_iter().map(|(number, name)| json!({ "number": number, "name": name }));
                shown["pins"] = pins.collect();
                let fitting = catalogue.footprints_for(entry);
                shown["footprints"] = fitting.into_iter().map(|entry| json!(entry.id)).collect();
            }
            Ok(json!({ "part": shown }))
        }
        PartCommand::Sites { text } => {
            let sites = sites::SITES.iter().map(|site| json!({ "name": site.name, "about": site.about, "page": site.page(text) }));
            Ok(json!({ "sites": sites.collect::<Vec<_>>() }))
        }
        PartCommand::Online { text } => {
            let offers = online::search(text).map_err(|error| CliError::new("network", error))?;
            let catalogue = Catalogue::current();
            let told = offers.iter().map(|offer| {
                let draft = online::draft_of(&catalogue, offer);
                json!({
                    "lcsc": format!("C{}", offer.lcsc),
                    "name": offer.name,
                    "package": offer.package,
                    "description": offer.description,
                    "stock": offer.stock,
                    "price": offer.price,
                    "basic": offer.is_basic,
                    "symbol": draft.symbol,
                    "footprint": draft.footprint,
                })
            });
            Ok(json!({ "found": told.collect::<Vec<_>>() }))
        }
        PartCommand::Import { from, mine } => {
            let into = folder(&root, *mine);
            let failed = |error| CliError::new("import", error);
            let done = if from.starts_with("https://") || from.starts_with("http://") {
                let (name, bytes) = online::download(from).map_err(failed)?;
                import::import_bytes(&name, bytes, &into)
            } else {
                import::import(&[cwd.join(from)], &into)
            };
            let done = done.map_err(failed)?;
            Ok(json!({
                "into": into,
                "parts": done.parts,
                "footprints": done.footprints,
                "models": done.models,
            }))
        }
    }
}

/// Where parts are kept: for the project, or for all of the user's.
fn folder(root: &Path, mine: bool) -> PathBuf {
    if mine { installed::user_folder() } else { root.join(installed::PROJECT_FOLDER) }
}

fn fetch(root: &Path, accepted: bool, lcsc: u64, mine: bool) -> Result<Value, CliError> {
    if !accepted {
        let message = format!(
            "{}. To accept it, tick it in the application's settings, or write `easyeda = true` in {}",
            easyeda::NOT_ACCEPTED,
            Settings::default_path().display()
        );
        let details = json!({ "licence": easyeda::TERMS, "source": easyeda::HOMEPAGES });
        return Err(CliError::new("licence", message).with(details));
    }
    let into = folder(root, mine);
    let done = easyeda::fetch(accepted, lcsc, &into).map_err(|error| CliError::new("fetch", error))?;
    Ok(json!({
        "into": into,
        "part": done.symbol,
        "footprint": done.footprint,
        "model": done.model,
        "copyright": easyeda::CREDIT,
        "source": easyeda::HOMEPAGES,
        "licence": easyeda::TERMS,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_of_a_search_need_no_quotes() {
        assert_eq!(PartCommand::parse(&["sites", "lm358", "d"]).unwrap(), PartCommand::Sites { text: "lm358 d".into() });
        let search = PartCommand::parse(&["search", "dual", "opamp", "--footprints"]).unwrap();
        assert_eq!(search, PartCommand::Search { text: "dual opamp".into(), footprints: true });
        for bad in [&["search"][..], &["show", "a", "b"], &["buy", "x"], &["search", "--mine", "x"], &[]] {
            assert!(PartCommand::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn a_drawing_of_easyeda_needs_its_licence() {
        assert_eq!(PartCommand::parse(&["fetch", "C7593"]), Ok(PartCommand::Fetch { lcsc: 7593, mine: false }));
        assert!(PartCommand::parse(&["fetch", "NE555"]).is_err());
        let refused = fetch(Path::new("/nonexistent"), false, 7593, false).unwrap_err();
        assert_eq!(refused.code, "licence");
        assert!(refused.details.unwrap()["licence"].as_array().unwrap().len() > 2);
    }

    #[test]
    fn a_part_is_imported_into_the_project_and_shown() {
        let Some((_, folder)) = installed::symbol_folders().pop() else { return };
        let dir = std::env::temp_dir().join(format!("cw-part-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(folder.join("Timer.kicad_sym"), dir.join("Ours.kicad_sym")).unwrap();
        let import = PartCommand::Import { from: "Ours.kicad_sym".into(), mine: false };
        let done = run(&dir, None, &import).unwrap();
        assert!(done["parts"].as_array().unwrap().contains(&json!("Ours:NE555P")));
        let shown = run(&dir, None, &PartCommand::Show { id: "Ours:NE555P".into() }).unwrap();
        assert_eq!(shown["part"]["pins"][1]["name"], "TRIG");
        assert_eq!(shown["part"]["library"], "project");
        let found = run(&dir, None, &PartCommand::Search { text: "ne555p".into(), footprints: false }).unwrap();
        assert!(found["count"].as_u64().unwrap() >= 2);
        assert_eq!(run(&dir, None, &PartCommand::Show { id: "No:Such".into() }).unwrap_err().code, "not_found");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
