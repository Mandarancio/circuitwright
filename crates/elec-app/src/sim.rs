//! The simulate pipeline: DSL analyses in, ngspice run out, plots drawn.
//!
//! The workbench keeps the parsed document; this module walks its
//! `simulate` blocks into [`elec_sim::AnalysisSpec`]s, resolves the
//! schematic to a netlist with the seeded symbol library, emits SPICE,
//! runs ngspice in a temp workdir, parses the `.raw` back into series,
//! and draws them as a plot with draggable cursors.
use std::path::PathBuf;
use elec_thermal::{self as thermal, OpPoint, ThermalReport};

use eframe::egui;
use elec_lang::ast::{Analysis, AnalysisParam, ParamValue};
use elec_sim::{ngspice, raw, series::{Series, Unit}, spice};

use crate::theme;
/// What a simulation run gives.
#[derive(Debug, Default)]
struct Run {
    plot: Option<Plot>,
    thermal: Option<ThermalReport>,
    skipped: Vec<String>,
    outcomes: Vec<elec_doc::Outcome>,
    error: Option<String>,
}

/// The last simulation run, and the one under way.
#[derive(Debug, Default)]
pub struct SimState {
    /// The plot of the document's analyses; `None` when it has none.
    pub plot: Option<Plot>,
    /// The thermal estimate at the operating point.
    pub thermal: Option<ThermalReport>,
    /// The parts that were left out, for want of a model.
    pub skipped: Vec<String>,
    /// The outcomes of the document's `test` blocks.
    pub outcomes: Vec<elec_doc::Outcome>,
    /// What went wrong in the last run.
    pub error: Option<String>,
    /// Whether there has been a run.
    pub ran: bool,
    /// Whether the circuit has changed since the last run.
    pub outdated: bool,
    job: Option<std::sync::mpsc::Receiver<Run>>,
}

impl SimState {
    /// Starts a run in the background, in place of any under way.
    pub fn start(
        &mut self,
        lowered: elec_doc::Lowered,
        analyses: Vec<Analysis>,
        ngspice_exe: String,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // The window may be gone by now.
            let _ = sender.send(run_all(&lowered, &analyses, &ngspice_exe));
        });
        self.job = Some(receiver);
        self.outdated = false;
    }

    /// Whether a run is under way.
    pub fn running(&self) -> bool {
        self.job.is_some()
    }

    /// Takes the results of a finished run. Returns whether one is still
    /// under way.
    pub fn poll(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(job) = &self.job else {
            return false;
        };
        let run = match job.try_recv() {
            Ok(run) => run,
            Err(TryRecvError::Empty) => return true,
            Err(TryRecvError::Disconnected) => {
                Run { error: Some("the simulation stopped unexpectedly".into()), ..Run::default() }
            }
        };
        self.job = None;
        self.ran = true;
        self.plot = run.plot;
        self.thermal = run.thermal;
        self.skipped = run.skipped;
        self.outcomes = run.outcomes;
        self.error = run.error;
        false
    }
}

/// The analyses, the thermal estimate and the tests of one document.
fn run_all(lowered: &elec_doc::Lowered, analyses: &[Analysis], ngspice_exe: &str) -> Run {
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
    Run {
        thermal: op
            .as_ref()
            .map(|op| thermal::report(schematic, library, op, thermal::AMBIENT_C)),
        skipped: spice::not_simulated_with(&elec_netlist::resolve(schematic, library), models),
        outcomes: elec_doc::tests::run(lowered, op.as_ref()),
        plot,
        error,
    }
}

/// The board under the PCB views.
#[derive(Debug, Clone, Default)]
pub struct PcbState {
    /// The board, lowered from the code or loaded from a file.
    pub board: Option<elec_pcb::Board>,
    /// The `.kicad_pcb` file `board` came from; `None` for a lowered one.
    pub file: Option<PathBuf>,
    /// The ratsnest lines of `board`.
    pub rats: Vec<elec_pcb::Rat>,
    /// The design rules `board` breaks, in words.
    pub violations: Vec<String>,
    /// Why the last file did not load.
    pub load_error: Option<String>,
}

/// One plotted result: the series and the raw run that produced it.
#[derive(Debug, Clone)]
pub struct Plot {
    /// The series to draw, one per traced variable.
    pub series: Vec<Series>,
    /// The operating point, when the analyses have an `op`.
    pub op: OpPoint,
    /// The raw ngspice run.
    pub result: ngspice::SimResult,
    /// The cursor position on the x axis, as a fraction of the range;
    /// `None` until the user drags it.
    pub cursor: Option<f64>,
}

/// The analyses from the DSL, in source order.
pub fn analyses_of(document: &elec_lang::Document) -> Vec<Analysis> {
    let mut out = Vec::new();
    for item in &document.items {
        match item {
            elec_lang::ast::Item::Simulate(sim) => out.extend(sim.analyses.iter().cloned()),
            elec_lang::ast::Item::Project(project) => {
                for pitem in &project.body {
                    // The project body is simulate blocks only.
                    let elec_lang::ast::ProjectItem::Sim(sim) = pitem;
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

/// Runs `specs` on `schematic` with ngspice. Returns the deck, what
/// ngspice said, and the curves of each analysis.
fn simulate(
    netlist: &elec_netlist::Netlist,
    models: &str,
    specs: &[spice::AnalysisSpec],
    ngspice_exe: &str,
) -> (spice::Emitted, ngspice::SimResult, Vec<Series>) {
    let emitted = spice::emit_with(netlist, models, specs);
    // A directory of its own: neither another window's run nor the files of
    // the last one may be taken for this one's.
    let workdir = std::env::temp_dir().join(format!("elecagent-sim-{}", uuid::Uuid::new_v4()));
    let mut result = ngspice::run(&emitted.text, &workdir, ngspice_exe, 30, !models.is_empty());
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
        let is_error = |line: &str| line.to_lowercase().contains("error");
        let lines: Vec<&str> = said.map(str::trim).filter(|line| !line.is_empty()).collect();
        let reason = lines.iter().position(|line| is_error(line));
        result.error = Some(match (reason, result.error.take()) {
            // What it is about may be in the lines after it.
            (Some(at), _) => format!("ngspice: {}", lines[at..lines.len().min(at + 4)].join("\n")),
            (None, Some(error)) => error,
            (None, None) => "none of the analyses gave a result".into(),
        });
    }
    (emitted, result, curves)
}

/// How a net is called to the user: by its name, or, having none, by a pin
/// on it.
fn net_label(netlist: &elec_netlist::Netlist, name: &str) -> String {
    let net = netlist.nets.iter().find(|net| net.name == name);
    // A net nobody named is called by a UUID.
    match net.and_then(|net| net.pins.first()) {
        Some(pin) if uuid::Uuid::try_parse(name).is_ok() => {
            let symbol = netlist.symbols.iter().find(|symbol| symbol.uuid == pin.symbol);
            let reference = symbol.map(elec_thermal::reference_of).unwrap_or_default();
            format!("{reference}.{}", pin.number)
        }
        _ => name.to_string(),
    }
}

/// Run the analyses against `schematic`: resolve the netlist, emit SPICE,
/// run ngspice, and take in its results under the schematic's names. What
/// went wrong is in the plot's result.
pub fn run(
    schematic: &elec_core::schematic::Schematic,
    library: &[elec_kicad::sch::LibSymbol],
    models: &str,
    analyses: &[Analysis],
    ngspice_exe: &str,
) -> Plot {
    let specs: Vec<spice::AnalysisSpec> = analyses.iter().map(analysis_to_spec).collect();
    let netlist = elec_netlist::resolve(schematic, library);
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
    Plot { series, op, result, cursor: None }
}

/// The operating point of `schematic`, and the run it is from.
pub fn run_op(
    schematic: &elec_core::schematic::Schematic,
    library: &[elec_kicad::sch::LibSymbol],
    models: &str,
    ngspice_exe: &str,
) -> (Option<OpPoint>, ngspice::SimResult) {
    let netlist = elec_netlist::resolve(schematic, library);
    let specs = [spice::AnalysisSpec::new("op")];
    let (emitted, result, _) = simulate(&netlist, models, &specs, ngspice_exe);
    let point = emitted.op_point(&result.stdout);
    ((!point.voltages.is_empty()).then_some(point), result)
}

/// The curves' colours, in turn.
const CURVES: [egui::Color32; 6] = [
    egui::Color32::from_rgb(86, 170, 255),
    egui::Color32::from_rgb(255, 152, 92),
    egui::Color32::from_rgb(112, 208, 132),
    egui::Color32::from_rgb(222, 132, 224),
    egui::Color32::from_rgb(236, 200, 92),
    egui::Color32::from_rgb(96, 210, 210),
];

/// Draws the results of a run: single values as a table, curves as charts
/// that share a cursor. The cursor follows the pointer; a click leaves it
/// where it is, another click over it takes it away.
pub fn plot_ui(ui: &mut egui::Ui, plot: &mut Plot) {
    let values: Vec<&Series> = plot.series.iter().filter(|s| s.len() == 1).collect();
    if !values.is_empty() {
        egui::Grid::new("values").num_columns(2).striped(true).spacing([24.0, 6.0]).show(
            ui,
            |ui| {
                for series in values {
                    ui.monospace(&series.name);
                    ui.monospace(quantity(series.y[0], series.unit.suffix()));
                    ui.end_row();
                }
            },
        );
    }
    let curves: Vec<(usize, &Series)> =
        plot.series.iter().enumerate().filter(|(_, s)| s.len() > 1).collect();
    if curves.is_empty() {
        return;
    }
    let row = ui.spacing().item_spacing.y + 20.0;
    let room = ui.available_height() / curves.len() as f32 - row;
    let mut cursor = plot.cursor;
    for (index, series) in curves {
        chart(ui, series, CURVES[index % CURVES.len()], room.max(110.0), &mut cursor);
    }
    plot.cursor = cursor;
}

/// The room left of a chart for the numbers of its scale.
const SCALE_ROOM: f32 = 62.0;

fn chart(
    ui: &mut egui::Ui,
    series: &Series,
    colour: egui::Color32,
    height: f32,
    pinned: &mut Option<f64>,
) {
    let scale = Scale::of(&series.x);
    let (low, high) = range(&series.y);
    let unit = series.unit.suffix();

    let title = ui.horizontal(|ui| {
        ui.colored_label(colour, egui::RichText::new(&series.name).strong());
        ui.label("")
    });
    let (outer, response) = ui
        .allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    let rect = egui::Rect::from_min_max(
        outer.min + egui::vec2(SCALE_ROOM, 2.0),
        outer.max - egui::vec2(6.0, 18.0),
    );
    if rect.width() < 20.0 || rect.height() < 20.0 {
        return;
    }
    let painter = ui.painter();
    painter.rect_filled(rect, 2.0, theme::CANVAS);
    let small = egui::FontId::proportional(10.5);
    for step in 0..=4 {
        let part = step as f32 / 4.0;
        let y = egui::lerp(rect.bottom()..=rect.top(), part);
        let x = egui::lerp(rect.left()..=rect.right(), part);
        let line = egui::Stroke::new(1.0, theme::GRID);
        painter.hline(rect.x_range(), y, line);
        painter.vline(x, rect.y_range(), line);
        let value = low + (high - low) * f64::from(part);
        let at = egui::pos2(rect.left() - 6.0, y);
        let align = egui::Align2::RIGHT_CENTER;
        painter.text(at, align, quantity(value, unit), small.clone(), theme::FAINT);
        let align = match step {
            0 => egui::Align2::LEFT_TOP,
            4 => egui::Align2::RIGHT_TOP,
            _ => egui::Align2::CENTER_TOP,
        };
        let at = egui::pos2(x, rect.bottom() + 4.0);
        let value = scale.value(f64::from(part));
        painter.text(at, align, quantity(value, ""), small.clone(), theme::FAINT);
    }
    let points = series.x.iter().zip(&series.y).filter(|(_, y)| y.is_finite()).map(|(x, y)| {
        egui::pos2(
            egui::lerp(rect.left()..=rect.right(), scale.part(*x) as f32),
            egui::lerp(rect.bottom()..=rect.top(), ((y - low) / (high - low)) as f32),
        )
    });
    let line = egui::Shape::line(points.collect(), egui::Stroke::new(1.6, colour));
    painter.with_clip_rect(rect).add(line);

    let under_pointer = response
        .hover_pos()
        .map(|at| f64::from(((at.x - rect.left()) / rect.width()).clamp(0.0, 1.0)));
    if response.clicked() {
        *pinned = match (*pinned, under_pointer) {
            (Some(old), Some(new)) if (old - new).abs() < 0.01 => None,
            (_, new) => new,
        };
    }
    if let Some(part) = under_pointer.or(*pinned) {
        let x = egui::lerp(rect.left()..=rect.right(), part as f32);
        painter.vline(x, rect.y_range(), egui::Stroke::new(1.0, theme::TEXT));
        let at = scale.value(part);
        let value = interp(&series.x, &series.y, at);
        let y = egui::lerp(rect.bottom()..=rect.top(), ((value - low) / (high - low)) as f32);
        painter.circle_filled(egui::pos2(x, y), 3.0, colour);
        painter.text(
            title.inner.rect.left_center(),
            egui::Align2::LEFT_CENTER,
            format!("{}   at {}", quantity(value, unit), quantity(at, "")),
            egui::FontId::monospace(12.0),
            theme::TEXT,
        );
    }
}

/// The least and the greatest of `values`, with some room when they are
/// one and the same.
fn range(values: &[f64]) -> (f64, f64) {
    let (low, high) = values
        .iter()
        .filter(|v| v.is_finite())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| (low.min(*v), high.max(*v)));
    if low > high {
        (0.0, 1.0)
    } else if high - low <= 1e-9 * high.abs().max(1e-12) {
        let room = (high.abs() * 0.1).max(1e-12);
        (low - room, high + room)
    } else {
        (low, high)
    }
}

/// How x values spread over a chart: evenly, or by decades for a sweep over
/// many of them, as an `ac` analysis is.
struct Scale {
    low: f64,
    high: f64,
    decades: bool,
}

impl Scale {
    fn of(xs: &[f64]) -> Self {
        let (low, high) = range(xs);
        // A sweep by decades has its middle point near the geometric mean,
        // far below the arithmetic one.
        let middle = xs[xs.len() / 2];
        let decades = low > 0.0 && high / low >= 100.0 && middle < (low + high) / 8.0;
        Self { low, high, decades }
    }

    /// The share of the way along the chart `x` is at.
    fn part(&self, x: f64) -> f64 {
        if self.decades {
            (x / self.low).ln() / (self.high / self.low).ln()
        } else {
            (x - self.low) / (self.high - self.low)
        }
    }

    /// The x at `part` of the way.
    fn value(&self, part: f64) -> f64 {
        if self.decades {
            self.low * (self.high / self.low).powf(part)
        } else {
            self.low + part * (self.high - self.low)
        }
    }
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

/// The thermal table: every part's dissipation and junction temperature,
/// hottest first. Returns the part clicked.
pub fn thermal_ui(
    ui: &mut egui::Ui,
    report: &ThermalReport,
    selected: Option<&str>,
) -> Option<String> {
    let mut clicked = None;
    ui.weak(format!(
        "Ambient {:.0} °C, hottest junction {:.1} °C",
        report.ambient_c, report.max_tj_c
    ));
    ui.add_space(4.0);
    let grid = egui::Grid::new("thermal").num_columns(4).striped(true).spacing([20.0, 6.0]);
    grid.show(ui, |ui| {
        for title in ["Part", "Power", "θJA", "Junction"] {
            ui.weak(title);
        }
        ui.end_row();
        for part in &report.parts {
            let colour = report.colour_for(part);
            let picked = selected == Some(part.reference.as_str());
            if ui.selectable_label(picked, &part.reference).clicked() {
                clicked = Some(part.reference.clone());
            }
            ui.monospace(quantity(part.power_w, "W"));
            ui.monospace(format!("{:.0} °C/W", part.theta_ja));
            ui.horizontal(|ui| {
                let (swatch, _) =
                    ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                let colour = egui::Color32::from_rgb(colour.r, colour.g, colour.b);
                ui.painter().rect_filled(swatch, 2.0, colour);
                ui.monospace(format!("{:.1} °C", part.tj_c));
            });
            ui.end_row();
        }
    });
    clicked
}

/// The outcome of every `test` block.
pub fn tests_ui(ui: &mut egui::Ui, outcomes: &[elec_doc::Outcome]) {
    use elec_doc::TestResult;
    let count =
        |wanted: fn(&TestResult) -> bool| outcomes.iter().filter(|o| wanted(&o.result)).count();
    let passed = count(|r| matches!(r, TestResult::Pass(_)));
    let failed = count(|r| matches!(r, TestResult::Fail { .. }));
    let skipped = outcomes.len() - passed - failed;
    ui.weak(format!("{passed} passed, {failed} failed, {skipped} skipped"));
    ui.add_space(4.0);
    let grid = egui::Grid::new("tests").num_columns(3).striped(true).spacing([20.0, 6.0]);
    grid.show(ui, |ui| {
        for outcome in outcomes {
            let (colour, verdict, detail) = match &outcome.result {
                TestResult::Pass(got) => (theme::GOOD, "Pass", format!("{got}")),
                TestResult::Fail { wanted, got } => {
                    (theme::BAD, "Fail", format!("should be {wanted}, is {got}"))
                }
                TestResult::Skipped(reason) => (theme::FAINT, "Skipped", reason.clone()),
            };
            ui.colored_label(colour, verdict);
            ui.label(&outcome.name);
            ui.weak(detail);
            ui.end_row();
        }
    });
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
        let plot = run(&lowered.schematic, &lowered.library, "", &analyses_of(&doc), "ngspice-47");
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
        let (document, problems, _) = elec_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = elec_doc::lower(&document).expect("lowers");
        run_all(&lowered, &analyses_of(&document), "ngspice")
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
        assert!(current > 0.02 && current < 0.033, "{current}");
        let forward = 3.3 - 100.0 * current;
        assert!((power("D1") - forward * current).abs() < 1e-4, "{}", power("D1"));
    }

    #[test]
    fn a_test_block_finds_a_net_by_its_name() {
        let check = "test \"settles at the supply\" { node out = 3.3 tolerance = 0.01 }\n";
        let run = ran(&(FILTER.replace("ANALYSIS", "analysis op") + check));
        assert!(elec_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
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
        assert!(elec_doc::all_passed(&run.outcomes), "{:?}", run.outcomes);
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

    #[test]
    fn a_sweep_by_decades_is_spread_by_decades() {
        let ac: Vec<f64> = (0..=60).map(|i| 10f64.powf(f64::from(i) / 10.0)).collect();
        let scale = Scale::of(&ac);
        assert!((scale.part(1e3) - 0.5).abs() < 1e-9);
        assert!((scale.value(0.5) - 1e3).abs() < 1e-6);
        let time: Vec<f64> = (1..=1000).map(f64::from).collect();
        assert!((Scale::of(&time).part(500.5) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn a_flat_curve_still_has_a_range() {
        let (low, high) = range(&[5.0, 5.0]);
        assert!(low < 5.0 && high > 5.0);
        let (low, high) = range(&[0.0, 0.0]);
        assert!(low < high);
    }
}
