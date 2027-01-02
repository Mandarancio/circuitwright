//! The simulation: the code's analyses in, curves, the operating point, a
//! thermal estimate and the outcomes of the tests out.

use std::collections::BTreeMap;

use cw_lang::ast::{Analysis, AnalysisParam, ParamValue};
use cw_sim::series::{Series, Unit};
use cw_sim::{ngspice, raw, spice};
use cw_thermal::{self as thermal, OpPoint, ThermalReport};

use crate::Settings;

/// What a simulation run gives.
#[derive(Debug, Default)]
pub struct Run {
    /// The curves of the document's analyses; `None` when it has none.
    pub plot: Option<Plot>,
    /// The operating point by the names of the nets, without the ground.
    pub voltages: BTreeMap<String, f64>,
    /// The thermal estimate at the operating point.
    pub thermal: Option<ThermalReport>,
    /// The parts that were left out, for want of a model.
    pub skipped: Vec<String>,
    /// The outcomes of the document's `test` blocks.
    pub outcomes: Vec<cw_doc::Outcome>,
    /// What there is to see of each outcome; `None` for one at the resting
    /// point.
    pub test_plots: Vec<Option<crate::bench::CheckPlot>>,
    /// What the firmware and the board do not agree on, in the tests.
    pub troubles: Vec<String>,
    /// What went wrong.
    pub error: Option<String>,
}

/// The analyses, the thermal estimate and the tests of one document.
pub fn run_all(
    lowered: &cw_doc::Lowered,
    analyses: &[Analysis],
    settings: &Settings,
) -> Run {
    let ngspice_exe = settings.ngspice_path.as_str();
    let schematic = &lowered.schematic;
    let library = lowered.library.as_slice();
    let models = lowered.models.as_str();
    let mut reason = None;
    let plot = (!analyses.is_empty()).then(|| run(schematic, library, models, analyses, ngspice_exe));
    // An `op` among the analyses has printed the operating point already.
    let op = plot
        .as_ref()
        .map(|plot| plot.op.clone())
        .filter(|op| !op.voltages.is_empty())
        .or_else(|| {
            let (op, result) = run_op(schematic, library, models, ngspice_exe);
            reason = result.error;
            op
        });
    let error = match (&plot, &op) {
        (Some(plot), _) if plot.result.error.is_some() => plot.result.error.clone(),
        (_, None) => reason.or_else(|| Some(format!("{ngspice_exe} gave no operating point"))),
        _ => None,
    };
    let netlist = cw_netlist::resolve(schematic, library);
    let named = |op: &OpPoint| {
        let plain = |name: &String| -> String {
            name.strip_prefix("v(").and_then(|name| name.strip_suffix(')')).unwrap_or(name).into()
        };
        let nets = op.voltages.iter().map(|(name, value)| (plain(name), *value));
        let nets = nets.filter(|(net, _)| net != "GND");
        nets.map(|(net, value)| (net_label(&netlist, &net), value)).collect()
    };
    let heat = op.as_ref().map(|op| thermal::report(schematic, library, op, settings.ambient_c));
    let (outcomes, test_plots, troubles) = crate::bench::run(lowered, op.as_ref(), heat.as_ref(), settings);
    Run {
        voltages: op.as_ref().map(named).unwrap_or_default(),
        thermal: heat,
        skipped: left_out(lowered, &netlist),
        outcomes,
        test_plots,
        troubles,
        plot,
        error,
    }
}

/// The parts that a simulation leaves out. A chip with its firmware is in the
/// tests.
fn left_out(lowered: &cw_doc::Lowered, netlist: &cw_netlist::Netlist) -> Vec<String> {
    let mut skipped = spice::not_simulated_with(netlist, &lowered.models);
    let running = crate::firmware::chips(lowered);
    skipped.retain(|part| !running.contains(part));
    skipped
}

/// The curves of a run, and what ngspice said in it.
#[derive(Debug, Clone)]
pub struct Plot {
    /// The series to draw, one per traced variable.
    pub series: Vec<Series>,
    /// The operating point, when the analyses have an `op`.
    pub op: OpPoint,
    /// The raw ngspice run.
    pub result: ngspice::SimResult,
}

/// The analyses from the DSL, in source order.
pub fn analyses_of(document: &cw_lang::Document) -> Vec<Analysis> {
    let mut out = Vec::new();
    for item in &document.items {
        match item {
            cw_lang::ast::Item::Simulate(sim) => out.extend(sim.analyses.iter().cloned()),
            cw_lang::ast::Item::Project(project) => {
                for pitem in &project.body {
                    // The project body is simulate blocks only.
                    let cw_lang::ast::ProjectItem::Sim(sim) = pitem;
                    out.extend(sim.analyses.iter().cloned());
                }
            }
            _ => {}
        }
    }
    out
}

/// Map one DSL analysis to a SPICE spec: the kind lowercased, and each
/// parameter's values as ngspice reads them.
pub fn analysis_to_spec(analysis: &Analysis) -> spice::AnalysisSpec {
    let mut spec = spice::AnalysisSpec::new(analysis.kind.name.to_lowercase());
    for param in &analysis.params {
        let values = param_values(param);
        if !values.is_empty() {
            // Positional values carry no key of their own; `t` is the
            // conventional name for an analysis sweep position.
            let key = if param.key.name.is_empty() {
                "t".to_string()
            } else {
                param.key.name.clone()
            };
            spec = spec.param(key, values);
        }
    }
    spec
}

/// Every value of an analysis parameter as ngspice reads it, in order.
fn param_values(param: &AnalysisParam) -> Vec<String> {
    param
        .values
        .iter()
        .map(|v| match v {
            ParamValue::Num(value) => value.spice(),
            ParamValue::Str(text) => text.clone(),
            ParamValue::Word(word) => word.clone(),
        })
        .collect()
}

/// No run of ngspice takes longer, so that one which hangs comes to an end.
const LONGEST: std::time::Duration = std::time::Duration::from_secs(30 * 60);

/// Runs `specs` on `schematic` with ngspice. Returns the deck, what
/// ngspice said, and the curves of each analysis.
fn simulate(
    netlist: &cw_netlist::Netlist,
    models: &str,
    specs: &[spice::AnalysisSpec],
    ngspice_exe: &str,
) -> (spice::Emitted, ngspice::SimResult, Vec<Series>) {
    let emitted = spice::emit_with(netlist, models, specs);
    // A directory of its own: neither another window's run nor the files of
    // the last one may be taken for this one's.
    let workdir = std::env::temp_dir().join(format!("circuitwright-sim-{}", uuid::Uuid::new_v4()));
    let mut result = ngspice::run(&emitted.text, &workdir, ngspice_exe, LONGEST, !models.is_empty());
    let mut curves = Vec::new();
    for (index, spec) in specs.iter().enumerate() {
        let path = workdir.join(spice::raw_name(index));
        if spec.kind == "op" || !path.exists() {
            continue;
        }
        match raw::parse(&path) {
            Ok(series) => curves.extend(series),
            Err(error) => result.error = Some(error),
        }
    }
    let _ = std::fs::remove_dir_all(&workdir);
    // ngspice ends well even when an analysis failed.
    let wanted = specs.iter().any(|spec| spec.kind != "op");
    let nothing = match wanted {
        true => curves.is_empty(),
        false => emitted.op_point(&result.stdout).voltages.is_empty(),
    };
    // An exit code alone says little.
    let vague = result.error.is_none() || !result.ok;
    if nothing && vague {
        let said = result.stderr.lines().chain(result.stdout.lines());
        let lines: Vec<&str> = said.map(str::trim).filter(|line| !line.is_empty()).collect();
        result.error = Some(match (reason(&lines), result.error.take()) {
            (Some(reason), _) => format!("ngspice: {}", reason.join("\n")),
            (None, Some(error)) => error,
            (None, None) => "none of the analyses gave a result".into(),
        });
    }
    (emitted, result, curves)
}

/// Runs a deck whose analysis 0 is all there is, and reads its curves.
pub(crate) fn first_curves(
    emitted: &spice::Emitted,
    models: &str,
    ngspice_exe: &str,
) -> (ngspice::SimResult, Result<Vec<Series>, String>) {
    let workdir = std::env::temp_dir().join(format!("circuitwright-sim-{}", uuid::Uuid::new_v4()));
    let result = ngspice::run(&emitted.text, &workdir, ngspice_exe, LONGEST, !models.is_empty());
    let path = workdir.join(spice::raw_name(0));
    let curves = if path.exists() { raw::parse(&path) } else { Err("no curves".into()) };
    let _ = std::fs::remove_dir_all(&workdir);
    (result, curves)
}

/// Why a run gave less than was asked for, as well as ngspice says it.
pub(crate) fn failure(result: &ngspice::SimResult, else_: Option<String>) -> String {
    let said = result.stderr.lines().chain(result.stdout.lines());
    let lines: Vec<&str> = said.map(str::trim).filter(|line| !line.is_empty()).collect();
    match reason(&lines) {
        Some(reason) => format!("ngspice: {}", reason.join("\n")),
        None => result.error.clone().or(else_).unwrap_or_else(|| "the simulation gave no result".into()),
    }
}

/// The lines of what ngspice said that tell what is wrong.
fn reason<'a>(lines: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let at = lines.iter().position(|line| line.to_lowercase().contains("error"))?;
    // Up to version 42 or so the first such line may be that it gives up,
    // and what it is about comes before.
    if at > 0 && lines[at].contains("fatal error in ngspice") {
        return Some(&lines[at.saturating_sub(4)..at]);
    }
    // Else what it is about may be in the lines after it.
    Some(&lines[at..lines.len().min(at + 4)])
}

/// How a net is called to the user: by its name, or, having none, by a pin
/// on it.
pub(crate) fn net_label(netlist: &cw_netlist::Netlist, name: &str) -> String {
    let net = netlist.nets.iter().find(|net| net.name == name);
    // A net nobody named is called by a UUID.
    match net.and_then(|net| net.pins.first()) {
        Some(pin) if uuid::Uuid::try_parse(name).is_ok() => {
            let symbol = netlist.symbols.iter().find(|symbol| symbol.uuid == pin.symbol);
            let reference = symbol.map(cw_thermal::reference_of).unwrap_or_default();
            format!("{reference}.{}", pin.number)
        }
        _ => name.to_string(),
    }
}

/// Run the analyses against `schematic`: resolve the netlist, emit SPICE,
/// run ngspice, and take in its results under the schematic's names. What
/// went wrong is in the plot's result.
pub fn run(
    schematic: &cw_core::schematic::Schematic,
    library: &[cw_kicad::sch::LibSymbol],
    models: &str,
    analyses: &[Analysis],
    ngspice_exe: &str,
) -> Plot {
    let specs: Vec<spice::AnalysisSpec> = analyses.iter().map(analysis_to_spec).collect();
    let netlist = cw_netlist::resolve(schematic, library);
    let (emitted, result, curves) = simulate(&netlist, models, &specs, ngspice_exe);
    let op = emitted.op_point(&result.stdout);

    let mut series = Vec::new();
    for (name, value) in &op.voltages {
        let net = name.trim_start_matches("v(").trim_end_matches(')');
        if net == "GND" {
            continue;
        }
        let mut one = Series::new(format!("v({})", net_label(&netlist, net)), Unit::Volts);
        one.push(0.0, *value);
        series.push(one);
    }
    for mut curve in curves {
        let node = curve.name.strip_prefix("v(").and_then(|name| name.strip_suffix(')'));
        let source = curve.name.strip_prefix("i(").and_then(|name| name.strip_suffix(')'));
        if let Some(node) = node {
            let net = emitted.nodes.iter().find(|(_, n)| n.as_str() == node);
            let Some((net, _)) = net else { continue };
            curve.name = format!("v({})", net_label(&netlist, net));
        } else if let Some(source) = source {
            let supply = emitted.sources.iter().find(|(_, name)| name.eq_ignore_ascii_case(source));
            let Some((_, name)) = supply else { continue };
            curve.name = format!("i({})", name.trim_start_matches("V_"));
        }
        series.push(curve);
    }
    Plot { series, op, result }
}

/// The operating point of `schematic`, and the run it is from.
pub fn run_op(
    schematic: &cw_core::schematic::Schematic,
    library: &[cw_kicad::sch::LibSymbol],
    models: &str,
    ngspice_exe: &str,
) -> (Option<OpPoint>, ngspice::SimResult) {
    let netlist = cw_netlist::resolve(schematic, library);
    let specs = [spice::AnalysisSpec::new("op")];
    let (emitted, result, _) = simulate(&netlist, models, &specs, ngspice_exe);
    let point = emitted.op_point(&result.stdout);
    ((!point.voltages.is_empty()).then_some(point), result)
}

/// A value as engineers write it: `3.333 mV`.
pub fn quantity(value: f64, unit: &str) -> String {
    const PREFIXES: [(f64, &str); 9] = [
        (1e9, "G"),
        (1e6, "M"),
        (1e3, "k"),
        (1.0, ""),
        (1e-3, "m"),
        (1e-6, "µ"),
        (1e-9, "n"),
        (1e-12, "p"),
        (1e-15, "f"),
    ];
    if !value.is_finite() {
        return "—".into();
    }
    let size = value.abs();
    let Some((scale, prefix)) = PREFIXES.into_iter().find(|(scale, _)| size >= scale * 0.99995)
    else {
        return format!("0 {unit}").trim_end().into();
    };
    let scaled = value / scale;
    let digits = if scaled.abs() >= 99.995 { 1 } else if scaled.abs() >= 9.9995 { 2 } else { 3 };
    let mut number = format!("{scaled:.digits$}");
    if number.contains('.') {
        number.truncate(number.trim_end_matches('0').trim_end_matches('.').len());
    }
    format!("{number} {prefix}{unit}").trim_end().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_reason_is_told_before_or_after_the_error() {
        let old = ["Original line no.: 4", "Undefined parameter [nothing]", "ERROR: fatal error in ngspice, exit(1)", "Circuit: * t"];
        assert_eq!(reason(&old).unwrap(), &old[..2]);
        let new = ["Note: x", "Error in netlist line no. 4", "Undefined parameter [nothing]"];
        assert_eq!(reason(&new).unwrap(), &new[1..]);
        assert_eq!(reason(&["Note: x"]), None);
    }

    /// A minimal document with one op analysis.
    fn doc_with_op() -> cw_lang::Document {
        let (doc, diags, _) = cw_lang::parse(
            "project \"p\" {\n    simulate {\n        analysis op\n    }\n}\n",
        );
        assert!(diags.is_empty(), "fixture must parse: {diags:?}");
        doc
    }

    #[test]
    fn analyses_of_finds_the_sim_block() {
        let doc = doc_with_op();
        let analyses = analyses_of(&doc);
        assert_eq!(analyses.len(), 1);
        assert_eq!(analyses[0].kind.name, "op");
    }

    #[test]
    fn analysis_to_spec_maps_kind_and_params() {
        let doc = doc_with_op();
        let analyses = analyses_of(&doc);
        let spec = analysis_to_spec(&analyses[0]);
        assert_eq!(spec.kind, "op");
        assert!(spec.params.is_empty());
    }

    #[test]
    fn analysis_to_spec_maps_tran_params() {
        let (doc, diags, _) = cw_lang::parse(
            "project \"p\" {\n    simulate {\n        analysis tran 1u 1m\n    }\n}\n",
        );
        assert!(diags.is_empty(), "fixture must parse: {diags:?}");
        let spec = analysis_to_spec(&analyses_of(&doc)[0]);
        assert_eq!(spec.kind, "tran");
        assert_eq!(spec.params.len(), 1);
        assert_eq!(spec.params[0].0, "t");
        assert_eq!(spec.params[0].1, vec!["1u", "1m"]);
    }

    #[test]
    fn run_on_the_fixture_divider_gives_a_midpoint() {
        // The pure-demo divider: 10k + 10k from 5V gives 2.5V at the
        // midpoint; a 10k/20k divider gives 3.33V.
        let text = "VCC = rail(\"VCC\", 5V)\n\
                    GND = gnd()\n\
                    R1 = res \"10k\" ref=R1 pkg=R_0402\n\
                    R2 = res \"20k\" ref=R2 pkg=R_0402\n\
                    VCC -- R1.pin1\n\
                    R1.pin2 -- R2.pin1\n\
                    R2.pin2 -- GND\n\
                    project \"divider\" {\n    simulate {\n        analysis op\n    }\n}\n";
        let (doc, diags, _) = cw_lang::parse(text);
        assert!(diags.is_empty(), "fixture must parse: {diags:?}");
        let lowered = cw_doc::lower(&doc).expect("must lower");
        let plot = run(&lowered.schematic, &lowered.library, "", &analyses_of(&doc), "ngspice");
        assert!(plot.result.ok, "divider must simulate: {:?}", plot.result.error);
        let mid = plot
            .series
            .iter()
            .find(|s| s.name == "v(R1.2)")
            .expect("midpoint series");
        assert!(
            (mid.y[0] - 3.33).abs() < 0.01,
            "divider midpoint must be 3.33V, got {}",
            mid.y[0]
        );
    }

    /// What a run of `code` gives, with the real ngspice.
    fn ran(code: &str) -> Run {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = cw_doc::lower(&document).expect("lowers");
        run_all(&lowered, &analyses_of(&document), &Settings::default())
    }

    const FILTER: &str = "V3 = rail(\"V3\", 3.3V)
GND = gnd()
R1 = res \"1k\"
C1 = cap \"1u\"
R2 = res \"100\"
D1 = led \"red\"
V3 -- R1.pin1
R1.pin2 -- C1.pin1
C1.pin2 -- GND
V3 -- R2.pin1
R2.pin2 -- D1.A
D1.K -- GND
net out { R1.pin2 }
project \"p\" { simulate { ANALYSIS } }
";

    fn curve<'a>(run: &'a Run, name: &str) -> &'a Series {
        let plot = run.plot.as_ref().expect("a plot");
        let names: Vec<&String> = plot.series.iter().map(|s| &s.name).collect();
        let found = plot.series.iter().find(|s| s.name == name);
        found.unwrap_or_else(|| panic!("no {name} in {names:?}, {:?}", run.error))
    }

    #[test]
    fn a_transient_gives_curves_named_as_in_the_code() {
        let run = ran(&FILTER.replace("ANALYSIS", "analysis tran 10u 5m"));
        assert_eq!(run.error, None);
        let out = curve(&run, "v(out)");
        assert!(out.len() > 50);
        assert!((out.x.last().unwrap() - 5e-3).abs() < 1e-9);
        assert!((out.y.last().unwrap() - 3.3).abs() < 0.01, "the supply the code states");
    }

    #[test]
    fn a_frequency_sweep_shows_the_filter() {
        let run = ran(&FILTER.replace("ANALYSIS", "analysis ac 10 1 100k"));
        let out = curve(&run, "v(out)");
        // 1k and 1u: 159 Hz.
        let gain = |hertz: f64| {
            let at = out.x.iter().position(|x| *x >= hertz).unwrap();
            out.y[at]
        };
        assert!((gain(1.0) - 1.0).abs() < 0.01);
        assert!(gain(15_900.0) < 0.012);
    }

    #[test]
    fn a_supply_is_swept_by_name() {
        let run = ran(&FILTER.replace("ANALYSIS", "analysis dc { src = V3  from = 0  to = 3  step = 1 }"));
        assert_eq!(curve(&run, "v(V3)").y, [0.0, 1.0, 2.0, 3.0]);
    }

    #[test]
    fn every_part_dissipates_what_flows_through_it() {
        let run = ran(&FILTER.replace("ANALYSIS", "analysis op"));
        let report = run.thermal.expect("a report");
        let power = |name: &str| {
            report.parts.iter().find(|part| part.reference == name).expect("listed").power_w
        };
        assert_eq!(power("C1"), 0.0, "a capacitor passes no direct current");
        assert!(power("R1") < 1e-6);
        // The rest of 3.3 V over 100 ohms, and the same current in the LED.
        let current = (power("R2") / 100.0).sqrt();
        assert!(current > 0.012 && current < 0.015, "{current}");
        let forward = 3.3 - 100.0 * current;
        assert!((power("D1") - forward * current).abs() < 1e-4, "{}", power("D1"));
    }

    #[test]
    fn a_test_block_finds_a_net_by_its_name() {
        let check = "test \"settles at the supply\" { node out = 3.3 tolerance = 0.01 }\n";
        let run = ran(&(FILTER.replace("ANALYSIS", "analysis op") + check));
        assert!(cw_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
        assert_eq!(run.outcomes.len(), 1);
    }

    #[test]
    fn code_in_plain_words_simulates_and_checks_itself() {
        let run = ran(
            "VCC = 3V3\ncircuit lowpass {\n input in\n output out\n param r = 1k\n R1 = r\n C1 = 1uF\n\
             in -- R1 -- out -- C1 -- GND\n}\n\
             U1 = lowpass { in = VCC }\nR1 = 330\nR2 = 1M\nD1 = led red\n\
             VCC -- R1 -- D1 -- GND\nU1.out -- R2 -- GND\n\
             simulate {\n op\n ac 1Hz to 1MHz points 10\n tran 10ms\n}\n\
             test \"filter\" {\n voltage U1.out = 3.3V +- 1%\n current D1 < 10mA\n current D1 > 1mA\n value U1.R1 = 1k\n}\n",
        );
        assert_eq!(run.error, None);
        assert_eq!(run.outcomes.len(), 4);
        assert!(cw_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
        let sweeps: Vec<f64> = run
            .plot
            .as_ref()
            .unwrap()
            .series
            .iter()
            .filter(|series| series.name == "v(U1_out)" && series.len() > 1)
            .map(|series| *series.x.last().unwrap())
            .collect();
        assert!(sweeps.len() == 2 && (sweeps[0] - 1e6).abs() < 1.0, "{sweeps:?}");
    }

    /// The amplifier's supplies and ground come from a part without a model.
    #[test]
    fn a_side_that_nothing_supplies_does_not_fail_the_rest() {
        let run = ran(
            "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- mid -- R2 -- GND\n\
             part converter { pins 1 A, 2 B, 3 P, 4 N }\nU1 = converter\nVCC -- U1.A\nU1.B -- GND\n\
             C1 = 1uF\nR3 = 1k\nD1 = led\nU1.P -- C1 -- U1.N\nU1.P -- R3 -- lit -- D1 -- U1.N\n\
             R4 = 1k\nD2 = led\nR4 -- D2 -- GND\n\
             test \"half\" { voltage mid = 2.5V }\n",
        );
        assert_eq!(run.error, None);
        assert!(run.skipped.contains(&"U1".to_string()), "{:?}", run.skipped);
        assert!(cw_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
    }

    /// The examples of an instrument, down to their isolated side.
    #[test]
    fn the_instruments_pass_their_tests() {
        if cw_kicad::installed::symbol("Timer:NE555P").is_err() {
            return;
        }
        for name in ["daq", "quad"] {
            let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples").join(name).join("main.ecl");
            let project = cw_lang::project::resolve(&entry, entry.parent().unwrap());
            let lowered = cw_doc::lower_unrouted(&project.document).unwrap();
            let run = run_all(&lowered, &analyses_of(&project.document), &Settings::default());
            assert_eq!(run.error, None);
            assert_eq!(run.outcomes.len(), 9);
            assert!(cw_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
        }
    }

    #[test]
    fn quantities_read_as_engineers_write_them() {
        for (value, text) in [
            (3.33333, "3.333 V"),
            (0.0025, "2.5 mV"),
            (12_000.0, "12 kV"),
            (-0.5, "-500 mV"),
            (1.0, "1 V"),
            (0.99999, "1 V"),
            (100.0, "100 V"),
            (0.0, "0 V"),
        ] {
            assert_eq!(quantity(value, "V"), text);
        }
        assert_eq!(quantity(2e-3, ""), "2 m");
        assert_eq!(quantity(f64::NAN, "V"), "—");
    }
}
