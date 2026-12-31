//! KiCad's own checks of a design, its electrical rules and those of the
//! board, with the places in the code that they are about.
//!
//! KiCad checks a copy: the project that [`crate::kicad`] would write, in a
//! folder of its own. Each thing in that copy has an id, by which what KiCad
//! says about it is led back to the code.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use cw_doc::Lowered;
use cw_kicad::sexpr::{self, Sexp};
use cw_lang::{Severity, Span};
use serde_json::Value;

use crate::carried::Carried;
use crate::import::{lists, string};
use crate::kicad;

/// The connections that have no track, which our own check counts too.
pub const UNCONNECTED: &str = "unconnected_items";

/// Which of KiCad's checks found something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Check {
    /// The electrical rules of the schematic.
    Schematic,
    /// The design rules of the board.
    Board,
    /// Whether the board has what the schematic has.
    Parity,
}

impl Check {
    pub fn word(self) -> &'static str {
        match self {
            Self::Schematic => "schematic",
            Self::Board => "board",
            Self::Parity => "parity",
        }
    }
}

/// Something that KiCad found.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub check: Check,
    /// KiCad's name of the rule, such as `silk_overlap`.
    pub kind: String,
    pub severity: Severity,
    pub message: String,
    /// What it is about, in KiCad's words.
    pub items: Vec<String>,
    /// The parts and nets it is about, as KiCad calls them.
    pub about: Vec<String>,
    /// Where these are in the code, each place once.
    pub places: Vec<Span>,
    /// Where on the board or the sheet, in millimetres.
    pub at: Option<[f64; 2]>,
}

impl Finding {
    /// The message with what it is about.
    pub fn told(&self) -> String {
        match self.items.is_empty() {
            true => self.message.clone(),
            false => format!("{}: {}", self.message, self.items.join("; ")),
        }
    }
}

/// What KiCad found, and how much of it is meant to be so.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Report {
    pub findings: Vec<Finding>,
    /// Those that the project excludes, or a comment in the code allows.
    pub excluded: usize,
    /// Pins on nothing. In a drawing that may be a wire that ends too early;
    /// in code there is none, and the linter tells of the pins that need one.
    pub open_pins: usize,
}

/// A thing in the copy.
#[derive(Debug, Clone, Default)]
struct Origin {
    about: String,
    place: Option<Span>,
}

/// Has KiCad check a design. `carried` is what the project brings along for
/// KiCad, and `texts` are its files.
pub fn run(lowered: &Lowered, texts: &[&str], name: &str, carried: &Carried) -> Result<Report, String> {
    let dir = std::env::temp_dir().join(format!("cw-checks-{}", uuid::Uuid::new_v4()));
    let done = in_folder(lowered, texts, name, carried, &dir);
    let _ = std::fs::remove_dir_all(&dir);
    done
}

fn in_folder(lowered: &Lowered, texts: &[&str], name: &str, carried: &Carried, dir: &Path) -> Result<Report, String> {
    kicad::write(lowered, dir, name, carried, true)?;
    let places = Places::of(lowered);
    let mut origins = HashMap::new();
    let sheet = dir.join(format!("{name}.kicad_sch"));
    marked(&sheet, |items| places.sheet(items, &mut origins))?;
    let said = report(&sheet, ["sch", "erc"], &[], dir)?;
    let mut raw: Vec<(Check, Value)> = Vec::new();
    for sheet in said["sheets"].as_array().into_iter().flatten() {
        raw.extend(array(&sheet["violations"]).map(|one| (Check::Schematic, one)));
    }
    if lowered.board.is_some() {
        let board = dir.join(format!("{name}.kicad_pcb"));
        marked(&board, |items| places.board(items, &mut origins))?;
        let said = report(&board, ["pcb", "drc"], &["--schematic-parity"], dir)?;
        let lists = [("violations", Check::Board), ("unconnected_items", Check::Board), ("schematic_parity", Check::Parity)];
        for (list, check) in lists {
            raw.extend(array(&said[list]).map(|one| (check, one)));
        }
    }
    let mut report = Report::default();
    for (check, one) in &raw {
        let finding = places.finding(*check, one, &origins);
        // Until KiCad has been set up it knows no library by its name, which
        // says nothing of the design.
        let of_libraries = ["lib_symbol_issues", "lib_footprint_issues", "footprint_link_issues"].contains(&finding.kind.as_str());
        if of_libraries && finding.message.contains("configuration does not include") {
            continue;
        }
        let allowed = |rule: &str| finding.places.iter().any(|place| cw_doc::silenced(texts, *place, rule));
        // An input on nothing is not driven either.
        let open = finding.kind == "pin_not_driven" && allowed("unconnected");
        match finding.kind.as_str() {
            "pin_not_connected" => report.open_pins += 1,
            kind if open || allowed(kind) || carried.excludes(kind, &finding.about) => report.excluded += 1,
            _ => report.findings.push(finding),
        }
    }
    // What is wrong before what may be; else as KiCad has them.
    report.findings.sort_by_key(|finding| finding.severity != Severity::Error);
    Ok(report)
}

fn array(value: &Value) -> impl Iterator<Item = Value> {
    value.as_array().cloned().unwrap_or_default().into_iter()
}

/// The report of one of KiCad's checks.
fn report(file: &Path, kind: [&str; 2], more: &[&str], dir: &Path) -> Result<Value, String> {
    let out = dir.join(format!("{}.json", kind[1]));
    let mut said = String::new();
    // Several that start at once may be in each other's way.
    for _ in 0..3 {
        let run = Command::new("kicad-cli")
            .args(kind)
            .args(["--format", "json", "--severity-error", "--severity-warning", "--units", "mm"])
            .args(more)
            .arg("--output")
            .arg(&out)
            .arg(file)
            .output()
            .map_err(|_| "KiCad's checks need kicad-cli, from KiCad 10".to_string())?;
        let text = std::fs::read_to_string(&out).ok();
        if let Some(report) = text.and_then(|text| serde_json::from_str(&text).ok()) {
            return Ok(report);
        }
        said = String::from_utf8_lossy(&run.stderr).trim().to_string();
    }
    let said = said.lines().last().unwrap_or("no reason given");
    Err(format!("KiCad could not check the {}: {said}", if kind[0] == "sch" { "schematic" } else { "board" }))
}

/// Changes what is in a file of the copy.
fn marked(path: &Path, change: impl FnOnce(&mut Vec<Sexp>)) -> Result<(), String> {
    let failed = |error: &dyn std::fmt::Display| format!("Cannot use {}: {error}", path.display());
    let text = std::fs::read_to_string(path).map_err(|error| failed(&error))?;
    let mut parsed = sexpr::parse(&text).map_err(|error| failed(&error))?;
    if let Some(Sexp::List(items)) = parsed.first_mut() {
        change(items);
    }
    std::fs::write(path, sexpr::write(&parsed)).map_err(|error| failed(&error))
}

/// The id of a thing, which it gets if it has none.
fn id(node: &mut Vec<Sexp>) -> String {
    if let Some(id) = lists(node, "uuid").next().and_then(|id| string(id, 1)) {
        return id.to_string();
    }
    let id = uuid::Uuid::new_v4().to_string();
    node.push(Sexp::List(vec![Sexp::Symbol("uuid".into()), Sexp::String(id.clone())]));
    id
}

/// Where the parts and the nets are in the code.
struct Places<'a> {
    lowered: &'a Lowered,
    parts: HashMap<String, Span>,
    nets: HashMap<String, Span>,
}

impl<'a> Places<'a> {
    fn of(lowered: &'a Lowered) -> Self {
        let mut parts = HashMap::new();
        for item in &lowered.schematic.items {
            let cw_core::schematic::Item::Symbol(symbol) = item else { continue };
            let reference = crate::export::property(symbol, "Reference");
            if let (Some(reference), Some(source)) = (reference, symbol.source) {
                parts.insert(reference.to_string(), Span::new(source.start, source.end).in_file(source.file));
            }
        }
        let mut nets = HashMap::new();
        for (name, span) in lowered.meanings.wires() {
            nets.entry(name.to_string()).or_insert(span);
        }
        Self { lowered, parts, nets }
    }

    fn part(&self, reference: &str) -> Origin {
        Origin { about: reference.into(), place: self.parts.get(reference).copied() }
    }

    /// KiCad's name of a net has the path of its sheet before it.
    fn net(&self, name: &str) -> Origin {
        let name = name.trim_start_matches('/');
        Origin { about: name.into(), place: self.nets.get(name).copied() }
    }

    fn sheet(&self, items: &mut [Sexp], origins: &mut HashMap<String, Origin>) {
        for item in items {
            let Sexp::List(node) = item else { continue };
            let origin = match string(node, 0) {
                Some("symbol") => {
                    let field = |name: &str| {
                        lists(node, "property").find(|field| string(field, 1) == Some(name)).and_then(|field| string(field, 2))
                    };
                    let reference = field("Reference").unwrap_or_default();
                    // A supply and its flag stand for the net.
                    let feeds = field("Supply").or(field("Value").filter(|_| reference.starts_with("#PWR")));
                    feeds.map_or_else(|| self.part(reference), |net| self.net(net))
                }
                Some("label" | "global_label") => self.net(string(node, 1).unwrap_or_default()),
                _ => continue,
            };
            for inner in node.iter_mut() {
                if let Sexp::List(pin) = inner
                    && string(pin, 0) == Some("pin")
                {
                    origins.insert(id(pin), origin.clone());
                }
            }
            origins.insert(id(node), origin);
        }
    }

    fn board(&self, items: &mut [Sexp], origins: &mut HashMap<String, Origin>) {
        let hand = &self.lowered.hand;
        let zones = self.lowered.board.as_ref().map_or(0, |board| board.zones.len());
        // Things of one kind are in the order of the board.
        let mut seen: HashMap<String, usize> = HashMap::new();
        for item in items {
            let Sexp::List(node) = item else { continue };
            let head = string(node, 0).unwrap_or_default().to_string();
            let count = seen.entry(head.clone()).or_default();
            let index = *count;
            *count += 1;
            let net = lists(node, "net").next().and_then(|net| string(net, 2).or(string(net, 1))).map(str::to_string);
            let by_hand = match head.as_str() {
                "segment" => hand.segments.get(index),
                "via" => hand.vias.get(index),
                "zone" if index < zones => hand.zones.get(index),
                "zone" => hand.keepouts.get(index - zones),
                "gr_text" => hand.texts.get(index),
                _ => None,
            };
            let mut origin = match head.as_str() {
                "footprint" => {
                    let field = lists(node, "property").find(|field| string(field, 1) == Some("Reference"));
                    self.part(field.and_then(|field| string(field, 2)).unwrap_or_default())
                }
                "segment" | "via" | "zone" => net.map(|net| self.net(&net)).unwrap_or_default(),
                "gr_text" => Origin { about: string(node, 1).unwrap_or_default().into(), place: None },
                _ => continue,
            };
            origin.place = by_hand.copied().or(origin.place);
            if head == "footprint" {
                for inner in node.iter_mut() {
                    let Sexp::List(inner) = inner else { continue };
                    let head = string(inner, 0).unwrap_or_default();
                    if head == "pad" || head == "property" || head == "zone" || head.starts_with("fp_") {
                        origins.insert(id(inner), origin.clone());
                    }
                }
            }
            origins.insert(id(node), origin);
        }
    }

    fn finding(&self, check: Check, said: &Value, origins: &HashMap<String, Origin>) -> Finding {
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let items: Vec<&Value> = said["items"].as_array().into_iter().flatten().collect();
        let mut found = Finding {
            check,
            kind: text(&said["type"]),
            severity: if said["severity"] == "error" { Severity::Error } else { Severity::Warning },
            message: text(&said["description"]),
            items: items.iter().map(|item| text(&item["description"])).collect(),
            about: Vec::new(),
            places: Vec::new(),
            at: items.first().and_then(|item| Some([item["pos"]["x"].as_f64()?, item["pos"]["y"].as_f64()?])),
        };
        for item in &items {
            let known = item["uuid"].as_str().and_then(|id| origins.get(id)).cloned();
            let Some(origin) = known.or_else(|| self.named(item["description"].as_str()?)) else { continue };
            if !origin.about.is_empty() && !found.about.contains(&origin.about) {
                found.about.push(origin.about);
            }
            found.places.extend(origin.place.filter(|place| !found.places.contains(place)));
        }
        found
    }

    /// The part that a description names, for what has no id of ours: `Symbol
    /// R1 Pin 2 [Passive, Line]`.
    fn named(&self, description: &str) -> Option<Origin> {
        let mut words = description.split([' ', ',']);
        words.find(|word| self.parts.contains_key(*word)).map(|word| self.part(word))
    }
}
