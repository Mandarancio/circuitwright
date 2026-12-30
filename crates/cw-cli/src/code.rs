//! The commands on projects of circuit code: `new`, `check`, `sim`, `test`
//! and `build`. What they do is in `cw_build`, which the application uses
//! as well; this shapes the JSON.

use std::path::{Path, PathBuf};

use cw_build::export::{self, Extras};
use cw_build::sim::{Run, analyses_of, run_all};
use cw_build::{Design, Settings, find};
use cw_doc::{Lowered, Outcome, TestResult};
use cw_lang::Severity;
use cw_sim::series::Series;
use serde_json::{Map, Value, json};

use crate::error::CliError;

/// `circuitwright-cli new <name>`: a folder with a project to start from.
pub fn new(cwd: &Path, name: &str) -> Result<Value, CliError> {
    let folder = cwd.join(name);
    let taken = std::fs::read_dir(&folder).is_ok_and(|mut files| files.next().is_some());
    let code = if taken { "exists" } else { "io_error" };
    let entry = find::create(&folder).map_err(|error| CliError::new(code, error))?;
    Ok(json!({ "entry": entry }))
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
    let files = cw_build::kicad::write(lowered, &dir, &find::name(&entry), force)
        .map_err(|error| CliError::new("export_failed", error))?;
    Ok(json!({ "entry": entry, "project": files.first(), "files": files, "problems": problems(&design) }))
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

/// `circuitwright-cli check`: whether the code is sound and its board can be made.
pub fn check(cwd: &Path, project: Option<&Path>) -> Result<Value, CliError> {
    let (entry, design) = open(cwd, project)?;
    let lowered = sound(&entry, &design)?;
    let mut document = json!({ "entry": entry, "problems": problems(&design), "board": null });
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
            let message = format!("the board breaks {broken} design rules");
            return Err(CliError::new("design_rules", message).with(document));
        }
    }
    Ok(document)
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
            TestResult::Pass(value) => json!({ "result": "pass", "value": value }),
            TestResult::Fail { wanted, got } => {
                json!({ "result": "fail", "value": got, "wanted": wanted })
            }
            TestResult::Skipped(reason) => json!({ "result": "skipped", "reason": reason }),
        };
        if let Value::Object(details) = details {
            document.extend(details);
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
    let document = json!({
        "entry": entry,
        "passed": passed,
        "failed": failed,
        "skipped": skipped,
        "tests": outcomes(&run.outcomes),
    });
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
