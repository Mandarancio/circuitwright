//! The commands on projects of circuit code: `new`, `check`, `sim`, `test`
//! and `build`. What they do is in `cw_build`, which the application uses
//! as well; this shapes the JSON.

use std::path::{Path, PathBuf};

use cw_build::export::{self, Extras};
use cw_build::program::{self, Kind};
use cw_build::sim::{Run, analyses_of, run_all};
use cw_build::{Design, Settings, find};
use cw_doc::{Lowered, Outcome, TestResult};
use cw_lang::Severity;
use cw_sim::series::Series;
use serde_json::{Map, Value, json};

use crate::error::CliError;

/// `circuitwright-cli new <name>`: a folder with a project to start from.
pub fn new(cwd: &Path, name: &str, kind: Kind) -> Result<Value, CliError> {
    let folder = cwd.join(name);
    let taken = std::fs::read_dir(&folder).is_ok_and(|mut files| files.next().is_some());
    let code = if taken { "exists" } else { "io_error" };
    let entry = find::create(&folder, kind).map_err(|error| CliError::new(code, error))?;
    Ok(json!({ "entry": entry, "kind": kind.name() }))
}

/// The chips that take a program, for people and assistants.
fn chips(lowered: &Lowered) -> Vec<Value> {
    let chip = |chip: &program::Chip| {
        json!({
            "part": chip.name,
            "family": chip.family(),
            "takes": if matches!(chip.takes, program::Takes::Firmware(_) | program::Takes::Micro(_)) { "firmware" } else { "fpga" },
            "supported": chip.is_supported(),
            "programmed": chip.programmed,
        })
    };
    program::chips(lowered).iter().map(chip).collect()
}

/// `circuitwright-cli program`: what kind of project it is and which of its
/// chips take a program; or gives one a program, or takes it away.
pub fn program(cwd: &Path, project: Option<&Path>, change: &ProgramChange) -> Result<Value, CliError> {
    let entry = entry(cwd, project)?;
    let design = Design::open_unrouted(&entry);
    let lowered = sound(&entry, &design)?;
    let (part, have) = match change {
        ProgramChange::None => {
            return Ok(json!({ "entry": entry, "kind": program::kind(lowered).name(), "chips": chips(lowered) }));
        }
        ProgramChange::Add { part, file } => (part, file.as_deref()),
        ProgramChange::Remove { part } => (part, None),
    };
    let failed = |message: String| CliError::new("program_failed", message);
    let all = program::chips(lowered);
    let chip = all.iter().find(|chip| chip.name == *part || chip.reference == *part).ok_or_else(|| {
        let names: Vec<&str> = all.iter().map(|chip| chip.name.as_str()).collect();
        let known = if names.is_empty() { "no part does".to_string() } else { format!("those that do: {}", names.join(", ")) };
        failed(format!("`{part}` is no chip that takes a program; {known}"))
    })?;
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let mut editor = cw_build::edit::Editor::new(&design.files.document, &texts);
    let root = std::path::absolute(entry.parent().unwrap_or(cwd)).map_err(|error| failed(error.to_string()))?;
    let (files, told) = if matches!(change, ProgramChange::Add { .. }) {
        let have = have.map(|file| cwd.join(file));
        let added = program::add(lowered, chip, &root, have.as_deref()).map_err(failed)?;
        editor.append(added.code);
        (added.files, added.told)
    } else {
        if !chip.programmed {
            return Err(failed(format!("`{part}` has no program in the code")));
        }
        let told = match program::remove(&mut editor, &design.files.document, chip) {
            0 => "Its files stay".to_string(),
            tests => format!("Its files stay. Tests that need the program, and fail now: {tests}"),
        };
        (Vec::new(), told)
    };
    let changed = editor.finish();
    let mut written = program::write(&root, &files).map_err(failed)?;
    for (file, text) in changed {
        let path = &design.files.files[file];
        std::fs::write(path, text).map_err(|error| failed(format!("Cannot write {}: {error}", path.display())))?;
        written.push(path.clone());
    }
    let design = Design::open_unrouted(&entry);
    let lowered = sound(&entry, &design)?;
    Ok(json!({
        "entry": entry,
        "kind": program::kind(lowered).name(),
        "chips": chips(lowered),
        "files": written,
        "next": told,
        "problems": problems(&design),
    }))
}

/// `circuitwright-cli program build`: builds the firmware of the project, by
/// the `CMakeLists.txt` beside it.
pub fn build_programs(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let entry = entry(cwd, project)?;
    let entry = std::path::absolute(&entry).unwrap_or(entry);
    let design = Design::open_unrouted(&entry);
    let lowered = sound(&entry, &design)?;
    let failed = |message: String| CliError::new("program_failed", message);
    let settings = cw_build::Settings::load().unwrap_or_default();
    let recipes = cw_build::toolchain::recipes(lowered, entry.parent().unwrap_or(Path::new(".")), &settings.builds);
    let (mut built, mut warnings) = (Vec::new(), Vec::new());
    for recipe in recipes {
        let done = cw_build::toolchain::build(&recipe);
        done.told.map_err(failed)?;
        warnings.extend(done.problems.iter().map(|problem| {
            json!({ "file": problem.path, "line": problem.line, "column": problem.column, "message": problem.message })
        }));
        built.push(recipe.program);
    }
    if built.is_empty() {
        return Err(failed("no firmware in the code has a CMakeLists.txt or a Cargo.toml beside it".into()));
    }
    Ok(json!({ "entry": entry, "built": built, "warnings": warnings }))
}

/// `circuitwright-cli program timing`: the fastest clocks of the designs, by
/// Yosys and nextpnr.
pub fn timing(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let entry = entry(cwd, project)?;
    let entry = std::path::absolute(&entry).unwrap_or(entry);
    let design = Design::open_unrouted(&entry);
    let lowered = sound(&entry, &design)?;
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let (timings, found) =
        cw_build::timing::all(lowered, &texts).map_err(|message| CliError::new("timing_failed", message))?;
    let fpgas: Vec<Value> = timings
        .iter()
        .map(|timing| {
            let clocks = timing.clocks.iter().map(|clock| {
                json!({ "name": clock.name, "reached_hz": clock.reached, "asked_hz": clock.asked, "met": clock.is_met() })
            });
            json!({ "part": timing.part, "summary": timing.told(), "clocks": clocks.collect::<Vec<_>>(), "used": timing.used, "partial": timing.partial })
        })
        .collect();
    Ok(json!({ "entry": entry, "fpgas": fpgas, "problems": self::told(&design, &found) }))
}

/// `circuitwright-cli tools`: the other programs, by what they are for.
pub fn tools() -> Value {
    use cw_core::tools::{GOALS, Standing, TOOLS, install, look};
    let tool = |tool: &cw_core::tools::Tool| {
        let mut told = json!({ "id": tool.id, "name": tool.name, "purpose": tool.purpose });
        let goals = GOALS.iter().filter(|goal| goal.tools.contains(&tool.id));
        told["for"] = json!(goals.map(|goal| goal.name).collect::<Vec<_>>());
        let standing = look(tool);
        told["found"] = json!(standing.is_there());
        match &standing {
            Standing::There { place, version } => {
                told["place"] = json!(place);
                told["version"] = json!(version);
            }
            Standing::Unfit { place, why } => {
                told["place"] = json!(place);
                told["problem"] = json!(why);
            }
            Standing::Astray(place) => told["problem"] = json!(format!("the settings say {place}, where it is not")),
            Standing::Missing => {}
        }
        if !standing.is_there() {
            told["install"] = json!(install(tool));
            told["page"] = json!(tool.site);
        }
        told
    };
    json!({ "tools": TOOLS.iter().map(tool).collect::<Vec<_>>() })
}

/// `circuitwright-cli tools try`: whether they do what they are for.
pub fn try_tools(goal: &str) -> Result<Value, CliError> {
    let failed = |message: String| CliError::new("trial_failed", message);
    let settings = cw_build::Settings::load().map_err(|error| failed(error.to_string()))?;
    let told = cw_build::trial::run(goal, &settings).map_err(failed)?;
    Ok(json!({ "purpose": goal, "works": told }))
}

#[derive(Debug, Clone, PartialEq)]
pub enum ProgramChange {
    /// Only tell.
    None,
    Add { part: String, file: Option<std::path::PathBuf> },
    Remove { part: String },
}

/// `circuitwright-cli import <KiCad project> <folder>`: a project of code
/// made from one of KiCad.
pub fn import(cwd: &Path, from: &Path, folder: &Path) -> Result<Value, CliError> {
    let folder = cwd.join(folder);
    let made = cw_build::import::import(&cwd.join(from), &folder)
        .map_err(|error| CliError::new("import_failed", error))?;
    Ok(json!({
        "entry": made.entry,
        "parts": made.parts,
        "nets": made.nets,
        "board": made.board,
        "differences": made.notes,
    }))
}

/// `circuitwright-cli export`: a KiCad project in `out`, or else in `kicad`
/// beside the code.
pub fn export_kicad(cwd: &Path, project: Option<&Path>, out: Option<&Path>, force: bool) -> Result<Value, CliError> {
    let (entry, design) = open(cwd, project)?;
    let lowered = sound(&entry, &design)?;
    let dir = match out {
        Some(out) => cwd.join(out),
        None => entry.parent().unwrap_or(cwd).join(cw_build::kicad::FOLDER),
    };
    let carried = carried(&entry)?;
    let files = cw_build::kicad::write(lowered, &dir, &find::name(&entry), &carried, force)
        .map_err(|error| CliError::new("export_failed", error))?;
    Ok(json!({ "entry": entry, "project": files.first(), "files": files, "problems": problems(&design) }))
}

/// What the project has for KiCad alone.
fn carried(entry: &Path) -> Result<cw_build::Carried, CliError> {
    cw_build::Carried::of(entry.parent().unwrap_or(Path::new("."))).map_err(|error| CliError::new("bad_settings", error))
}

/// The file the project `--project` names begins with: the file itself, or
/// the one of the folder.
pub fn entry(cwd: &Path, project: Option<&Path>) -> Result<PathBuf, CliError> {
    let target = project.map_or_else(|| cwd.to_path_buf(), |project| cwd.join(project));
    let has = |extension: &str| target.extension().is_some_and(|e| e == extension);
    if has("ecl") && target.is_file() {
        return Ok(target);
    }
    let folder = if has("kicad_pro") { target.parent().unwrap_or(cwd) } else { &target };
    let none = || CliError::new("no_project", format!("no .ecl file in {}", folder.display()));
    find::entry(folder).ok_or_else(none)
}

/// The project `--project` names, read and routed.
fn open(cwd: &Path, project: Option<&Path>) -> Result<(PathBuf, Design), CliError> {
    let entry = entry(cwd, project)?;
    let design = Design::open(&entry);
    Ok((entry, design))
}

/// What a sound design makes, or the error with all that is wrong with it.
fn sound<'a>(entry: &Path, design: &'a Design) -> Result<&'a Lowered, CliError> {
    let count =
        design.problems.iter().filter(|problem| problem.severity == Severity::Error).count();
    design.lowered.as_ref().filter(|_| count == 0).ok_or_else(|| {
        let message = match count {
            1 => "the code has an error".to_string(),
            _ => format!("the code has {count} errors"),
        };
        CliError::new("problems", message)
            .with(json!({ "entry": entry, "problems": problems(design) }))
    })
}

fn problems(design: &Design) -> Vec<Value> {
    told(design, &design.problems)
}

/// Problems with their places in the code.
pub fn told(design: &Design, problems: &[cw_lang::Diagnostic]) -> Vec<Value> {
    let problem = |problem: &cw_lang::Diagnostic| {
        let (file, line, column) = design.place(problem.span);
        let severity = match problem.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        };
        json!({
            "severity": severity,
            "file": file,
            "line": line,
            "column": column,
            "message": problem.message,
            "rule": problem.rule,
        })
    };
    problems.iter().map(problem).collect()
}

/// What a check is to look at besides the code and our own rules.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Checks {
    /// KiCad's electrical and design rules.
    pub kicad: bool,
    /// Whether a connection without a track is an error.
    pub strict: bool,
}

/// What KiCad's checks find, with the places in the code, and how many of
/// it are errors. What has no track is counted by our own check.
fn kicads(entry: &Path, design: &Design, lowered: &Lowered) -> Result<(Value, usize), CliError> {
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let report = cw_build::checks::run(lowered, &texts, &find::name(entry), &carried(entry)?)
        .map_err(|error| CliError::new("kicad_failed", error))?;
    let missing = |finding: &&cw_build::checks::Finding| finding.kind == cw_build::checks::UNCONNECTED;
    let errors = report.findings.iter().filter(|finding| finding.severity == Severity::Error && !missing(finding));
    let errors = errors.count();
    let findings = report.findings.iter().map(|finding| {
        let places = finding.places.iter().map(|span| {
            let (file, line, column) = design.place(*span);
            json!({ "file": file, "line": line, "column": column })
        });
        json!({
            "check": finding.check.word(),
            "rule": finding.kind,
            "severity": if finding.severity == Severity::Error { "error" } else { "warning" },
            "message": finding.message,
            "items": finding.items,
            "about": finding.about,
            "places": places.collect::<Vec<_>>(),
            "at_mm": finding.at,
        })
    });
    let findings: Vec<Value> = findings.collect();
    Ok((json!({ "errors": errors, "excluded": report.excluded, "open_pins": report.open_pins, "findings": findings }), errors))
}

/// `circuitwright-cli check`: whether the code is sound and its board can be made.
pub fn check(cwd: &Path, project: Option<&Path>, checks: Checks) -> Result<Value, CliError> {
    let (entry, design) = open(cwd, project)?;
    let lowered = sound(&entry, &design)?;
    let mut document = json!({ "entry": entry, "problems": problems(&design), "board": null });
    document["kind"] = json!(program::kind(lowered).name());
    let chips = chips(lowered);
    if !chips.is_empty() {
        document["chips"] = json!(chips);
    }
    let mut wrong: Vec<(&str, String)> = Vec::new();
    if let Some(board) = &lowered.board {
        let violations = cw_build::violations(board);
        let broken = violations.len();
        let unrouted = cw_pcb::ratsnest(board).len();
        let impedances = lowered.routing.impedances.iter().map(|one| {
            let on = one.on.iter().map(|(layer, width, gap, ohms)| {
                json!({
                    "layer": cw_build::edit::layer(*layer),
                    "width_mm": width,
                    "gap_mm": gap,
                    "ohm": (ohms * 10.0).round() / 10.0,
                })
            });
            json!({ "nets": one.nets, "asked_ohm": one.ohms, "on": on.collect::<Vec<_>>() })
        });
        let impedances: Vec<Value> = impedances.collect();
        document["board"] = json!({
            "violations": violations,
            "unrouted": unrouted,
            "layers": board.copper().len(),
            "stackup": board.stackup.as_ref().map(|stackup| match stackup.name.as_str() {
                "" => "own",
                name => name,
            }),
            "thickness_mm": board.thickness,
            "impedances": impedances,
            "outline_in_code": board.outline.len() >= 3,
        });
        if broken > 0 {
            wrong.push(("design_rules", format!("the board breaks {broken} design rules")));
        }
        if checks.strict && unrouted > 0 {
            wrong.push(("unrouted", format!("{unrouted} connections have no track")));
        }
    }
    if checks.kicad {
        let (found, errors) = kicads(&entry, &design, lowered)?;
        document["kicad"] = found;
        if errors > 0 {
            wrong.push(("kicad_rules", format!("KiCad finds {errors} errors")));
        }
    }
    let Some((code, _)) = wrong.first() else { return Ok(document) };
    let message = wrong.iter().map(|wrong| wrong.1.as_str()).collect::<Vec<_>>().join(", and ");
    Err(CliError::new(code, message).with(document))
}

/// The project simulated, by the application's settings.
fn simulated(cwd: &Path, project: Option<&Path>) -> Result<(PathBuf, usize, Run), CliError> {
    let settings =
        Settings::load().map_err(|error| CliError::new("bad_settings", error.to_string()))?;
    let (entry, design) = open(cwd, project)?;
    let lowered = sound(&entry, &design)?;
    let analyses = analyses_of(&design.files.document);
    let run = run_all(lowered, &analyses, &settings);
    match &run.error {
        Some(error) => Err(CliError::new("simulation_failed", error.clone())
            .with(json!({ "entry": entry, "left_out": run.skipped }))),
        None => Ok((entry, analyses.len(), run)),
    }
}

/// `circuitwright-cli sim`: the analyses, the heat and the tests. With `csv` the curves
/// are written to that folder.
pub fn sim(cwd: &Path, project: Option<&Path>, csv: Option<&Path>) -> Result<Value, CliError> {
    let (entry, analyses, run) = simulated(cwd, project)?;
    let curves: Vec<&Series> = run
        .plot
        .iter()
        .flat_map(|plot| &plot.series)
        .filter(|series| series.len() > 1)
        .collect();
    let mut document = json!({
        "entry": entry,
        "analyses": analyses,
        "operating_point": run.voltages,
        "curves": curves.iter().map(|series| curve(series)).collect::<Vec<_>>(),
        "left_out": run.skipped,
        "tests": outcomes(&run.outcomes),
    });
    if let Some(report) = &run.thermal {
        let part = |part: &cw_thermal::PartThermal| {
            json!({ "reference": part.reference, "power_w": part.power_w, "junction_c": part.tj_c })
        };
        document["thermal"] = json!({
            "ambient_c": report.ambient_c,
            "hottest_c": report.max_tj_c,
            "parts": report.parts.iter().map(part).collect::<Vec<_>>(),
        });
    }
    if let Some(folder) = csv {
        document["csv"] = json!(tables(cwd, folder, &curves)?);
    }
    Ok(document)
}

fn curve(series: &Series) -> Value {
    let real = || series.y.iter().copied().filter(|y| y.is_finite());
    json!({
        "name": series.name,
        "unit": series.unit.suffix(),
        "points": series.len(),
        "from": series.x.first(),
        "to": series.x.last(),
        "min": real().reduce(f64::min),
        "max": real().reduce(f64::max),
        "last": series.y.last(),
    })
}

/// Writes the curves as tables, one for each analysis: those over the same
/// points are columns of one.
fn tables(cwd: &Path, folder: &Path, curves: &[&Series]) -> Result<Vec<PathBuf>, CliError> {
    let failed = |path: &Path, error: std::io::Error| {
        CliError::new("io_error", format!("cannot write {}: {error}", path.display()))
    };
    std::fs::create_dir_all(cwd.join(folder)).map_err(|error| failed(folder, error))?;
    let mut files = Vec::new();
    for group in curves.chunk_by(|a, b| a.x == b.x) {
        let names = group.iter().map(|series| series.name.as_str());
        let mut text = std::iter::once("x").chain(names).collect::<Vec<_>>().join(",") + "\n";
        for (row, x) in group[0].x.iter().enumerate() {
            text += &x.to_string();
            for series in group {
                text += &format!(",{}", series.y[row]);
            }
            text.push('\n');
        }
        let path = folder.join(format!("curves-{}.csv", files.len() + 1));
        std::fs::write(cwd.join(&path), text).map_err(|error| failed(&path, error))?;
        files.push(path);
    }
    Ok(files)
}

fn outcomes(outcomes: &[Outcome]) -> Vec<Value> {
    let outcome = |outcome: &Outcome| {
        let mut document = Map::new();
        document.insert("name".into(), json!(outcome.name));
        let details = match &outcome.result {
            // What a console said is no number.
            TestResult::Pass(value) if value.is_nan() => json!({ "result": "pass" }),
            TestResult::Fail { wanted, got } if got.is_nan() => json!({ "result": "fail", "wanted": wanted }),
            TestResult::Pass(value) => json!({ "result": "pass", "value": value }),
            TestResult::Fail { wanted, got } => {
                json!({ "result": "fail", "value": got, "wanted": wanted })
            }
            TestResult::Skipped(reason) => json!({ "result": "skipped", "reason": reason }),
        };
        if let Value::Object(details) = details {
            document.extend(details);
        }
        if !outcome.unit.is_empty() && !matches!(outcome.result, TestResult::Skipped(_)) {
            document.insert("unit".into(), json!(outcome.unit));
        }
        if let Some(note) = &outcome.note {
            document.insert("note".into(), json!(note));
        }
        Value::Object(document)
    };
    outcomes.iter().map(outcome).collect()
}

/// `circuitwright-cli test`: the tests of the code. One that cannot be run has not
/// passed.
pub fn test(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let (entry, _, run) = simulated(cwd, project)?;
    let count = |wanted: fn(&TestResult) -> bool| {
        run.outcomes.iter().filter(|outcome| wanted(&outcome.result)).count()
    };
    let passed = count(|result| matches!(result, TestResult::Pass(_)));
    let failed = count(|result| matches!(result, TestResult::Fail { .. }));
    let skipped = run.outcomes.len() - passed - failed;
    let mut document = json!({
        "entry": entry,
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "tests": outcomes(&run.outcomes),
    });
    if !run.troubles.is_empty() {
        document["warnings"] = json!(run.troubles);
    }
    if failed + skipped > 0 {
        let message = format!("{failed} failed, {skipped} could not be run, {passed} passed");
        return Err(CliError::new("tests_failed", message).with(document));
    }
    Ok(document)
}

/// `circuitwright-cli build`: the files other tools take, in `out`, or else in `build`
/// beside the code.
pub fn build(
    cwd: &Path,
    project: Option<&Path>,
    out: Option<&Path>,
    extras: Extras,
) -> Result<Value, CliError> {
    let (entry, design) = open(cwd, project)?;
    let lowered = sound(&entry, &design)?;
    let dir = match out {
        Some(out) => cwd.join(out),
        None => entry.parent().unwrap_or(cwd).join("build"),
    };
    let files = export::build(lowered, &dir, &find::name(&entry), extras)
        .map_err(|error| CliError::new("build_failed", error))?;
    let violations = lowered.board.as_ref().map(cw_build::violations).unwrap_or_default();
    Ok(json!({
        "entry": entry,
        "files": files,
        "problems": problems(&design),
        "violations": violations,
    }))
}

/// The schematic of the code, for the commands that read one.
pub fn sheet(entry: &Path) -> Result<cw_kicad::sch::SchematicFile, CliError> {
    let design = Design::open_unrouted(entry);
    Ok(export::sheet(sound(entry, &design)?, &find::name(entry)))
}

/// What boards can be made of, for `stackup` in the code.
pub fn stackups(cwd: &Path, project: Option<&Path>) -> Value {
    let entry = entry(cwd, project).ok();
    let own = cw_doc::stackups::all(entry.as_deref().and_then(Path::parent));
    let named = |name: &str| own.iter().any(|own| own.name == name);
    let mut all: Vec<Value> = own
        .iter()
        .map(|own| {
            let from = if own.project { "project" } else { "user" };
            let mut told = json!({ "name": own.name, "from": from, "file": own.path });
            match &own.read {
                Ok((title, stackup)) => {
                    told["title"] = json!(title);
                    told["layers"] = json!(stackup.copper.len());
                    told["thickness"] = json!(stackup.thickness());
                }
                Err(why) => told["error"] = json!(why),
            }
            told
        })
        .collect();
    // One of the user's goes before a maker's of that name.
    all.extend(cw_pcb::STACKUPS.iter().filter(|known| !named(known.name)).map(|known| {
        let thickness = known.stackup().thickness();
        json!({ "name": known.name, "from": "maker", "title": known.title, "layers": known.layers(), "thickness": thickness })
    }));
    json!({ "stackups": all, "user_folder": cw_lang::stackups::user_folder() })
}

/// The standard boards, for `format` in the code.
pub fn formats() -> Value {
    let formats = cw_pcb::FORMATS.iter().map(|format| {
        json!({
            "name": format.name,
            "title": format.title,
            "group": format.group.title(),
            "size": format.size,
            "any_length": format.any_length,
            "mount": format.mount,
        })
    });
    json!({ "formats": formats.collect::<Vec<_>>() })
}

/// `circuitwright-cli program debug`: runs the programs as the window's Live
/// view does, with a server for GDB at each chip. It goes on until it is
/// stopped, so its one document comes at the start; what the programs say
/// goes to stderr. Not for the MCP server, whose stdout is the protocol.
pub fn debug(cwd: &Path, project: Option<&Path>, port: u16) -> Result<Value, CliError> {
    let entry = entry(cwd, project)?;
    let entry = std::path::absolute(&entry).unwrap_or(entry);
    let design = Design::open_unrouted(&entry);
    let lowered = sound(&entry, &design)?;
    let failed = |message: String| CliError::new("debug_failed", message);
    if lowered.firmware.is_empty() {
        return Err(failed("no chip has a program that a debugger can look into; see `program add`".into()));
    }
    let live = cw_build::live::Live::start(lowered.clone());
    live.debug(Some(port));
    let mut told = false;
    let mut error = None;
    loop {
        for (chip, text) in live.take_said() {
            text.lines().for_each(|line| eprintln!("{chip}: {line}"));
        }
        let state = live.state().clone();
        if live.is_over() {
            return Err(failed(state.error.unwrap_or_else(|| "the run broke off".into())));
        }
        if state.error != error {
            error = state.error;
            error.iter().for_each(|error| eprintln!("{error}"));
        }
        if !told && !state.debug.is_empty() {
            told = true;
            let chips: Vec<Value> = state
                .debug
                .iter()
                .map(|(chip, debug)| {
                    let gdb = cw_build::debug::line(&debug.program, &debug.address);
                    json!({ "part": chip, "program": debug.program, "address": debug.address, "gdb": gdb })
                })
                .collect();
            let document = json!({ "status": "ok", "command": "program debug", "entry": entry, "chips": chips });
            println!("{}", crate::pretty(&document));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
