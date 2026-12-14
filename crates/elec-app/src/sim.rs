//! The simulate pipeline: DSL analyses in, ngspice run out, plots drawn.
//!
//! The workbench keeps the parsed document; this module walks its
//! `simulate` blocks into [`elec_sim::AnalysisSpec`]s, resolves the
//! schematic to a netlist with the seeded symbol library, emits SPICE,
//! runs ngspice in a temp workdir, parses the `.raw` back into series,
//! and draws them as a plot with draggable cursors.
use std::path::PathBuf;
use elec_thermal::{self as thermal, OpPoint, ThermalReport};
use elec_pcb::Layer;

use eframe::egui;
use elec_lang::ast::{Analysis, AnalysisParam, ParamValue};
use elec_sim::{ngspice, raw, series::Series, spice};
/// A thermal estimate's status: what was run and what came of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThermalStatus {
    /// The ngspice binary the op point came from, empty until a run.
    pub ngspice: String,
    /// The error of the last run, if it failed.
    pub error: Option<String>,
    /// The op point's stdout, kept so the thermal estimate can be rebuilt.
    pub stdout: String,
}

/// The last simulation run: its plot, and the thermal estimate derived
/// from the same op point.
#[derive(Debug, Clone, Default)]
pub struct SimState {
    /// The plot of the last run, shown in the bottom panel.
    pub plot: Option<Plot>,
    /// The thermal estimate of the last run, shown in the Thermal tab.
    pub thermal: Option<ThermalReport>,
    /// The thermal status line.
    pub thermal_status: ThermalStatus,
    /// Whether the thermal table is shown in the bottom panel.
    pub thermal_shown: bool,
    /// The outcomes of the last `test` check run, shown in the Tests tab.
    pub test_outcomes: Vec<elec_doc::Outcome>,
    /// Whether the tests table is shown in the bottom panel.
    pub tests_shown: bool,
}

/// The PCB view's state: the board under the view, its viewport, the
/// active copper layer, and a flag the canvas sets when the pane is
/// resized and the view should re-fit.
#[derive(Debug, Clone, Default)]
pub struct PcbState {
    /// The loaded board, when a `.kicad_pcb` file is open.
    pub board: Option<elec_pcb::Board>,
    /// The view's pan/zoom state, kept between frames.
    pub viewport: crate::viewport::Viewport,
    /// Which copper layer is on top.
    pub layer: Layer,
    /// Whether the view should re-fit to the board on the next frame.
    pub refit: bool,
    /// The ratsnest lines, recomputed when the board changes.
    pub rats: Vec<elec_pcb::Rat>,
    /// The last load error, shown in the view's status line.
    pub load_error: Option<String>,
    /// The last export or load status, shown in the view's status line.
    pub status: Option<String>,
}

/// One plotted result: the series and the raw run that produced it.
#[derive(Debug, Clone)]
pub struct Plot {
    /// The series to draw, one per traced variable.
    pub series: Vec<Series>,
    /// The raw ngspice run, for the status line.
    pub result: ngspice::SimResult,
    /// The cursor position on the x axis, as a fraction of the range;
    /// `None` until the user drags it.
    pub cursor: Option<f64>,
}

/// The analyses from the DSL, in source order.
pub fn analyses_of(document: &elec_lang::Document) -> Vec<Analysis> {
    let mut out = Vec::new();
    for item in &document.items {
        if let elec_lang::ast::Item::Project(project) = item {
            for pitem in &project.body {
                // The project body is simulate blocks only.
                let elec_lang::ast::ProjectItem::Sim(sim) = pitem;
                out.extend(sim.analyses.iter().cloned());
            }
        }
    }
    out
}

/// Map one DSL analysis to a SPICE spec: the kind lowercased, and each
/// parameter's values as raw text (SPICE suffixes preserved).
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

/// The raw text of every value of an analysis parameter, in order.
fn param_values(param: &AnalysisParam) -> Vec<String> {
    param
        .values
        .iter()
        .map(|v| match v {
            ParamValue::Num(value) => value.text.clone(),
            ParamValue::Str(text) => text.clone(),
            ParamValue::Word(word) => word.clone(),
        })
        .collect()
}

/// The workdir where a run writes its circuit and raw files.
fn workdir() -> PathBuf {
    let dir = std::env::temp_dir().join("elecagent-sim");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Run the analyses against `schematic`: resolve the netlist, emit SPICE,
/// run ngspice, and parse the raw. Never returns `None`: a missing
/// schematic or a failed run becomes a plot whose status line names the
/// problem.
pub fn run(
    schematic: Option<&elec_core::schematic::Schematic>,
    analyses: &[Analysis],
    ngspice_exe: &str,
) -> Plot {
    let Some(schematic) = schematic else {
        return Plot {
            series: Vec::new(),
            result: ngspice::SimResult {
                ok: false,
                stdout: String::new(),
                stderr: String::new(),
                raw: None,
                error: Some("no schematic to simulate".into()),
            },
            cursor: None,
        };
    };
    let specs: Vec<spice::AnalysisSpec> = analyses.iter().map(analysis_to_spec).collect();
    let library = elec_kicad::seed_symbols::prefixed_symbols();
    let netlist = elec_netlist::resolve(schematic, &library);
    let emitted = spice::emit(&netlist, &specs);
    let workdir = workdir();
    let result = ngspice::run(&emitted.text, &workdir, ngspice_exe, 30);
    let series = match &result.raw {
        Some(path) => raw::parse(path).unwrap_or_default(),
        // An `op` analysis writes no raw: its data lands on stdout as
        // `v(<node>) = <value>` lines. Parse those into single-point series.
        None => op_series(&result.stdout),
    };
    Plot { series, result, cursor: None }
}

/// Run an `op` analysis for the thermal estimate: the schematic is
/// resolved to a netlist, a `DC 5`-style op deck is emitted, and ngspice
/// prints every node voltage and device current. Returns the op point
/// plus the raw stdout, so the thermal estimate can be rebuilt without a
/// second run.
pub fn run_op(
    schematic: Option<&elec_core::schematic::Schematic>,
    ngspice_exe: &str,
) -> (Option<OpPoint>, String) {
    let Some(schematic) = schematic else {
        return (None, String::new());
    };
    let netlist = elec_netlist::resolve(schematic, &elec_kicad::seed_symbols::prefixed_symbols());
    // The emitter needs an analysis spec; `op` writes no raw, so a bare
    // `op` deck is all that is required.
    let specs = vec![spice::AnalysisSpec {
        kind: "op".into(),
        params: Vec::new(),
    }];
    let emitted = spice::emit(&netlist, &specs);
    let workdir = workdir();
    let result = ngspice::run(&emitted.text, &workdir, ngspice_exe, 30);
    let stdout = result.stdout.clone();
    let point = thermal::parse_op(&stdout);
    if point.voltages.is_empty() && point.currents.is_empty() {
        (None, stdout)
    } else {
        (Some(point), stdout)
    }
}

/// The single-point voltage series of an `op` run, parsed from ngspice's
/// `print all` output. Node voltages arrive either as `v(<node>) = <value>`
/// (vector form) or as a bare `<node> = <value>` (the `save all` +
/// `print all` form); both parse to one `v(<node>)` series each.
fn op_series(stdout: &str) -> Vec<Series> {
    let mut series = Vec::new();
    for line in stdout.lines() {
        let line = line.trim();
        let (node, rest) = match line.strip_prefix("v(") {
            Some(rest) => match rest.find(')') {
                Some(close) => (&rest[..close], rest[close + 1..].trim()),
                None => continue,
            },
            None => {
                // Bare `n1 = 5.0` form: node is the text before `=`.
                let Some(eq) = line.find('=') else {
                    continue;
                };
                let name = line[..eq].trim();
                // Skip simulation parameters and branch currents.
                if name.contains('#')
                    || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    || name.is_empty()
                {
                    continue;
                }
                (name, line[eq + 1..].trim())
            }
        };
        let value_text = rest.strip_prefix('=').unwrap_or(rest).trim();
        let Ok(value) = value_text.split_whitespace().next().unwrap_or("").parse::<f64>() else {
            continue;
        };
        let mut s = Series::new(format!("v({node})"), elec_sim::series::Unit::Volts);
        s.push(0.0, value);
        series.push(s);
    }
    series
}

/// Draw the plot pane: one polyline per series, an axis frame, and a
/// cursor the user can drag along the x axis. The cursor is persistent —
/// it lives in `plot.cursor` and keeps its value between frames.
pub fn plot_ui(ui: &mut egui::Ui, plot: &mut Plot) {
    let Some(first) = plot.series.first() else {
        ui.label("No simulation data.");
        return;
    };
    if plot.series.iter().skip(1).any(|s| s.len() != first.len()) {
        ui.label("Series lengths differ; cannot align cursors.");
        return;
    }
    let (x_min, x_max) = first.x.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| {
        (lo.min(*v), hi.max(*v))
    });
    let y_min = plot.series.iter().flat_map(|s| &s.y).cloned().fold(f64::MAX, f64::min);
    let y_max = plot.series.iter().flat_map(|s| &s.y).cloned().fold(f64::MIN, f64::max);
    let (x_min, x_max, y_min, y_max) = if x_min >= x_max {
        (x_min - 1.0, x_max + 1.0, y_min - 1.0, y_max + 1.0)
    } else {
        (x_min, x_max, y_min, y_max)
    };

    let colours = [
        egui::Color32::from_rgb(80, 180, 255),
        egui::Color32::from_rgb(255, 140, 90),
        egui::Color32::from_rgb(120, 220, 130),
        egui::Color32::from_rgb(220, 120, 220),
    ];
    for (i, s) in plot.series.iter().enumerate() {
        let colour = colours[i % colours.len()];
        ui.colored_label(colour, format!("{} [{}]", s.name, s.unit.suffix()));
        // One plot area per series, its own rect and painter.
        let (rect, _) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 120.0), egui::Sense::hover());
        let mut painter = ui.painter().clone();
        painter.set_clip_rect(rect);
        // Axis frame.
        painter.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, egui::Color32::DARK_GRAY), egui::epaint::StrokeKind::Middle);
        // One polyline per series, scaled into the rect.
        if s.len() > 1 {
            let w = rect.width() as f64;
            let h = rect.height() as f64;
            let points: Vec<egui::Pos2> = s
                .x
                .iter()
                .zip(s.y.iter())
                .map(|(x, y)| {
                    let px = rect.left() + ((x - x_min) / (x_max - x_min) * w) as f32;
                    let py = rect.bottom() - ((y - y_min) / (y_max - y_min) * h) as f32;
                    egui::pos2(px, py)
                })
                .collect();
            painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, colour)));
        }
        // The cursor line, drawn on every series rect at its fraction.
        if let Some(frac) = plot.cursor {
            let cx = rect.left() + frac as f32 * rect.width();
            painter.add(egui::Shape::line_segment(
                [egui::pos2(cx, rect.top()), egui::pos2(cx, rect.bottom())],
                egui::Stroke::new(1.0, egui::Color32::LIGHT_GRAY),
            ));
        }
    }

    // Cursor: drag a vertical line; the value at the cursor is reported
    // for every series and persists across frames.
    let (cursor_rect, cursor_response) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 20.0),
        egui::Sense::drag(),
    );
    if cursor_response.dragged() || cursor_response.clicked() {
        if let Some(pointer) = cursor_response.interact_pointer_pos() {
            let frac = ((pointer.x - cursor_rect.left()) / cursor_rect.width()).clamp(0.0, 1.0);
            plot.cursor = Some(f64::from(frac));
        }
    }
    if let Some(frac) = plot.cursor {
        let value = x_min + frac * (x_max - x_min);
        let readouts: Vec<String> = plot
            .series
            .iter()
            .map(|s| format!("{} = {:.4}", s.name, interp(&s.x, &s.y, value)))
            .collect();
        ui.label(format!("x = {value:.4} — {}", readouts.join(", ")));
    }
}

/// Linear interpolation of `ys` at `x` inside `[xs[0], xs[last]]`; the
/// first and last values outside the range.
fn interp(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    match xs.windows(2).position(|w| x <= w[1]) {
        Some(i) => {
            let (x0, x1) = (xs[i], xs[i + 1]);
            let (y0, y1) = (ys[i], ys[i + 1]);
            if x1 == x0 { y0 } else { y0 + (y1 - y0) * (x - x0) / (x1 - x0) }
        }
        None => *ys.last().unwrap_or(&0.0),
    }
}

/// The plot pane's status line: what ran and whether it succeeded.
pub fn status_line(plot: &Plot) -> String {
    match &plot.result.error {
        Some(error) => format!("ngspice error: {error}"),
        None => format!("ngspice ok — {} series", plot.series.len()),
    }
}

/// The thermal pane: a table of every part's dissipation and estimated
/// junction temperature, hottest first, with a colour swatch per row.
/// This is the port of the python `thermal_estimate` table.
pub fn thermal_ui(ui: &mut egui::Ui, report: Option<&ThermalReport>) {
    ui.heading("Thermal");
    if let Some(report) = report {
        ui.label(format!(
            "Ambient {:.0} °C · max Tj {:.1} °C · {} parts",
            report.ambient_c,
            report.max_tj_c,
            report.parts.len()
        ));
        ui.separator();
        for part in &report.parts {
            let colour = report.colour_for(part);
            let (r, g, b) = (colour.r, colour.g, colour.b);
            ui.horizontal(|ui| {
                // The heat swatch: a filled square in the part's colour.
                let (rect, _) = ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 2.0, egui::Color32::from_rgb(r, g, b));
                ui.label(&part.reference);
                ui.label(format!("{:.3} mW", part.power_w * 1000.0));
                ui.label(format!("θJA {:.0} °C/W", part.theta_ja));
                ui.label(format!("Tj {:.1} °C", part.tj_c));
            });
        }
    } else {
        ui.label("Run a simulation to estimate thermal behaviour.");
    }
}

/// The tests pane: one row per `test` block in the project, colour-coded
/// by verdict: pass, fail, or skipped.
pub fn tests_ui(ui: &mut egui::Ui, outcomes: &[elec_doc::Outcome]) {
    ui.heading("Tests");
    if outcomes.is_empty() {
        ui.label("No test blocks found in the project.");
        return;
    }
    let passed = outcomes.iter().filter(|o| matches!(o.result, elec_doc::TestResult::Pass(_))).count();
    let failed = outcomes.iter().filter(|o| matches!(o.result, elec_doc::TestResult::Fail { .. })).count();
    let skipped = outcomes.len() - passed - failed;
    ui.label(format!("{} passed · {} failed · {} skipped", passed, failed, skipped));
    ui.separator();
    for outcome in outcomes {
        let (colour, label) = match &outcome.result {
            elec_doc::TestResult::Pass(got) => (egui::Color32::LIGHT_GREEN, format!("PASS ({got})")),
            elec_doc::TestResult::Fail { expected, got, tolerance } => {
                let tol = tolerance.map(|t| format!(" ±{:.1}%", t * 100.0)).unwrap_or_default();
                (egui::Color32::LIGHT_RED, format!("FAIL (expected {expected}{tol}, got {got})"))
            }
            elec_doc::TestResult::Skipped(reason) => (egui::Color32::LIGHT_GRAY, format!("SKIPPED: {reason}")),
        };
        ui.colored_label(colour, format!("{}: {}", outcome.name, label));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal document with one op analysis.
    fn doc_with_op() -> elec_lang::Document {
        let (doc, diags, _) = elec_lang::parse(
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
        let (doc, diags, _) = elec_lang::parse(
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
        let (doc, diags, _) = elec_lang::parse(text);
        assert!(diags.is_empty(), "fixture must parse: {diags:?}");
        let lowered = elec_doc::lower(&doc).expect("must lower");
        let plot = run(Some(&lowered.schematic), &analyses_of(&doc), "ngspice-47");
        assert!(plot.result.ok, "divider must simulate: {:?}", plot.result.error);
        // v(n2) is the divider midpoint.
        let mid = plot
            .series
            .iter()
            .find(|s| s.name.contains("n2"))
            .expect("midpoint series");
        assert!(
            (mid.y[0] - 3.33).abs() < 0.01,
            "divider midpoint must be 3.33V, got {}",
            mid.y[0]
        );
    }
}