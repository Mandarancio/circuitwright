//! The simulation in the window: runs of [`cw_build::sim`] in the
//! background, and its results as plots and tables.
use std::path::PathBuf;
use cw_build::Settings;
pub use cw_build::sim::{Plot, analyses_of, quantity, run, run_op};
use cw_build::bench::CheckPlot;
use cw_build::sim::{Run, run_all};
use cw_thermal::ThermalReport;

use eframe::egui;
use cw_lang::ast::Analysis;
use cw_sim::series::Series;

use crate::theme;
/// The last simulation run, and the one under way.
#[derive(Debug, Default)]
pub struct SimState {
    /// The plot of the document's analyses; `None` when it has none.
    pub plot: Option<Plot>,
    /// The place of the plots' cursor, as a part of their range; `None`
    /// until the user leaves it somewhere.
    pub cursor: Option<f64>,
    /// The voltage of each net at the operating point.
    pub voltages: std::collections::BTreeMap<String, f64>,
    /// The thermal estimate at the operating point.
    pub thermal: Option<ThermalReport>,
    /// The parts that were left out, for want of a model.
    pub skipped: Vec<String>,
    /// The outcomes of the document's `test` blocks.
    pub outcomes: Vec<cw_doc::Outcome>,
    /// What there is to see of each outcome.
    pub test_plots: Vec<Option<CheckPlot>>,
    /// The outcome whose curves are open.
    pub shown: Option<Shown>,
    /// What the firmware and the board do not agree on, in the tests.
    pub troubles: Vec<String>,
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
        lowered: cw_doc::Lowered,
        analyses: Vec<Analysis>,
        settings: Settings,
    ) {
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // The window may be gone by now.
            let _ = sender.send(run_all(&lowered, &analyses, &settings));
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
        self.cursor = None;
        self.voltages = run.voltages;
        self.thermal = run.thermal;
        self.skipped = run.skipped;
        self.outcomes = run.outcomes;
        self.test_plots = run.test_plots;
        self.troubles = run.troubles;
        self.shown = None;
        self.error = run.error;
        false
    }
}

/// The dialog with the curves of a test.
#[derive(Debug, Default)]
pub struct Shown {
    /// The number of the outcome.
    pub outcome: usize,
    /// Whether only the time that the check looked at is drawn.
    pub close: bool,
    /// The other nets that the user wants to see as well.
    pub more: std::collections::BTreeSet<String>,
    pub cursor: Option<f64>,
}

/// The board under the PCB views.
#[derive(Debug, Clone, Default)]
pub struct PcbState {
    /// The board, lowered from the code or loaded from a file.
    pub board: Option<cw_pcb::Board>,
    /// The `.kicad_pcb` file `board` came from; `None` for a lowered one.
    pub file: Option<PathBuf>,
    /// The ratsnest lines of `board`.
    pub rats: Vec<cw_pcb::Rat>,
    /// The design rules `board` breaks, in words.
    pub violations: Vec<String>,
    /// Why the last file did not load.
    pub load_error: Option<String>,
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
pub fn plot_ui(ui: &mut egui::Ui, plot: &Plot, cursor: &mut Option<f64>) {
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
    for (index, series) in curves {
        chart(ui, series, CURVES[index % CURVES.len()], room.max(110.0), cursor, &Marks::default());
    }
}

/// Curves of the same time below each other, with nothing to point at.
pub fn traces_ui(ui: &mut egui::Ui, traces: &[Series], height: f32) {
    for (index, series) in traces.iter().enumerate() {
        let window = series.x.last().map(|last| (*last, *last));
        let marks = Marks { window, ..Marks::default() };
        chart(ui, series, CURVES[index % CURVES.len()], height, &mut None, &marks);
    }
}

/// What is pointed out in a chart.
#[derive(Debug, Default)]
struct Marks {
    /// A stretch of its x, or a single place.
    window: Option<(f64, f64)>,
    limit: Option<f64>,
    colour: egui::Color32,
}

/// The part of a curve between two times.
fn cropped(series: &Series, (from, to): (f64, f64)) -> Series {
    let mut part = Series::new(series.name.clone(), series.unit);
    part.push(from, interp(&series.x, &series.y, from));
    for (x, y) in series.x.iter().zip(&series.y).filter(|(x, _)| **x > from && **x < to) {
        part.push(*x, *y);
    }
    part.push(to, interp(&series.x, &series.y, to));
    part
}

/// The curves of the test whose outcome is shown, until the user closes them.
pub fn test_dialog(ctx: &egui::Context, sim: &mut SimState) {
    let Some(mut shown) = sim.shown.take() else { return };
    let (Some(outcome), Some(Some(plot))) = (sim.outcomes.get(shown.outcome), sim.test_plots.get(shown.outcome)) else {
        return;
    };
    let screen = ctx.screen_rect().size();
    let size = egui::vec2((screen.x * 0.85).min(1200.0), (screen.y * 0.8).min(900.0));
    let modal = egui::Modal::new(egui::Id::new("test curves")).show(ctx, |ui| {
        ui.set_width(size.x);
        ui.set_height(size.y);
        let (colour, verdict, detail) = told(outcome);
        ui.horizontal(|ui| {
            ui.heading(&outcome.name);
            ui.colored_label(colour, verdict);
            ui.weak(detail);
        });
        let all = plot.curves.named.iter().chain(&plot.curves.others);
        let end = all.filter_map(|series| series.x.last()).fold(0.0, |end: f64, x| end.max(*x));
        let mut done = false;
        ui.horizontal(|ui| {
            let mut close = shown.close;
            ui.selectable_value(&mut close, false, "Whole test");
            ui.selectable_value(&mut close, true, "Around the check");
            if close != shown.close {
                (shown.close, shown.cursor) = (close, None);
            }
            if !plot.curves.others.is_empty() {
                ui.menu_button("More nets", |ui| {
                    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                        for series in &plot.curves.others {
                            let mut on = shown.more.contains(&series.name);
                            if ui.checkbox(&mut on, &series.name).changed() {
                                match on {
                                    true => shown.more.insert(series.name.clone()),
                                    false => shown.more.remove(&series.name),
                                };
                            }
                        }
                    });
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| done = ui.button("Close").clicked());
        });
        ui.separator();
        let (from, to) = plot.window;
        let room = ((to - from) * 0.25).max(end / 50.0);
        let range = if shown.close { ((from - room).max(0.0), (to + room).min(end)) } else { (0.0, end) };
        // The one that the check is about comes first.
        let mut drawn: Vec<(usize, &Series)> = plot.curves.named.iter().enumerate().collect();
        drawn.sort_by_key(|(_, series)| series.name != plot.about);
        let named = drawn.len();
        let more = plot.curves.others.iter().filter(|series| shown.more.contains(&series.name));
        drawn.extend(more.enumerate().map(|(index, series)| (named + index, series)));
        if drawn.is_empty() {
            ui.weak("The test names no net or part that has a curve. Choose one under More nets.");
        }
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let row = ui.spacing().item_spacing.y + 20.0;
            let height = (ui.available_height() / drawn.len().max(1) as f32 - row).max(110.0);
            for (index, series) in drawn {
                let limit = plot.limit.filter(|_| series.name == plot.about);
                let marks = Marks { window: Some(plot.window), limit, colour };
                let series = cropped(series, range);
                chart(ui, &series, CURVES[index % CURVES.len()], height, &mut shown.cursor, &marks);
            }
        });
        done
    });
    if !modal.inner && !modal.should_close() {
        sim.shown = Some(shown);
    }
}

/// The room left of a chart for the numbers of its scale.
const SCALE_ROOM: f32 = 62.0;

fn chart(
    ui: &mut egui::Ui,
    series: &Series,
    colour: egui::Color32,
    height: f32,
    pinned: &mut Option<f64>,
    marks: &Marks,
) {
    let scale = Scale::of(&series.x);
    let (mut low, mut high) = range(&series.y);
    if let Some(limit) = marks.limit.filter(|limit| *limit < low || *limit > high) {
        (low, high) = (low.min(limit), high.max(limit));
    }
    let unit = series.unit.suffix();
    // Only the curves of tests are known to be over time here.
    let along = if marks.window.is_some() { "s" } else { "" };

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
        let line = egui::Stroke::new(1.0_f32, theme::GRID);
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
        painter.text(at, align, quantity(value, along), small.clone(), theme::FAINT);
    }
    if let Some((from, to)) = marks.window {
        let place = |x: f64| egui::lerp(rect.left()..=rect.right(), scale.part(x).clamp(0.0, 1.0) as f32);
        let (from, to) = (place(from), place(to));
        let band = egui::Rect::from_x_y_ranges(from..=to, rect.y_range());
        painter.rect_filled(band, 0.0, marks.colour.gamma_multiply(0.12));
        for x in [from, to] {
            painter.vline(x, rect.y_range(), egui::Stroke::new(1.0_f32, marks.colour.gamma_multiply(0.7)));
        }
    }
    if let Some(limit) = marks.limit {
        let y = egui::lerp(rect.bottom()..=rect.top(), ((limit - low) / (high - low)) as f32);
        let line = [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)];
        let stroke = egui::Stroke::new(1.0_f32, marks.colour);
        painter.extend(egui::Shape::dashed_line(&line, stroke, 6.0, 4.0));
    }
    let points = series.x.iter().zip(&series.y).filter(|(_, y)| y.is_finite()).map(|(x, y)| {
        egui::pos2(
            egui::lerp(rect.left()..=rect.right(), scale.part(*x) as f32),
            egui::lerp(rect.bottom()..=rect.top(), ((y - low) / (high - low)) as f32),
        )
    });
    let line = egui::Shape::line(points.collect(), egui::Stroke::new(1.6_f32, colour));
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
        painter.vline(x, rect.y_range(), egui::Stroke::new(1.0_f32, theme::TEXT));
        let at = scale.value(part);
        let value = interp(&series.x, &series.y, at);
        let y = egui::lerp(rect.bottom()..=rect.top(), ((value - low) / (high - low)) as f32);
        painter.circle_filled(egui::pos2(x, y), 3.0, colour);
        painter.text(
            title.inner.rect.left_center(),
            egui::Align2::LEFT_CENTER,
            format!("{}   at {}", quantity(value, unit), quantity(at, along)),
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

/// How an outcome is told: its colour, the verdict and the rest.
fn told(outcome: &cw_doc::Outcome) -> (egui::Color32, &'static str, String) {
    use cw_doc::TestResult;
    let (colour, verdict, detail) = match &outcome.result {
        // What a console said is no number.
        TestResult::Pass(got) if got.is_nan() => (theme::GOOD, "Pass", String::new()),
        TestResult::Fail { wanted, got } if got.is_nan() => (theme::BAD, "Fail", format!("should be {wanted}")),
        TestResult::Pass(got) => (theme::GOOD, "Pass", short(*got, outcome.unit)),
        TestResult::Fail { wanted, got } => {
            (theme::BAD, "Fail", format!("should be {wanted}, is {}", short(*got, outcome.unit)))
        }
        TestResult::Skipped(reason) => (theme::FAINT, "Skipped", reason.clone()),
    };
    match &outcome.note {
        Some(note) if detail.is_empty() => (colour, verdict, note.clone()),
        Some(note) => (colour, verdict, format!("{detail} ({note})")),
        None => (colour, verdict, detail),
    }
}

/// What was clicked in the list of tests, by the number of the outcome.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TestClick {
    Code(usize),
    Plot(usize),
}

/// The outcome of every `test` block, with a button for its curves where
/// there are some.
pub fn tests_ui(
    ui: &mut egui::Ui,
    outcomes: &[cw_doc::Outcome],
    plots: &[Option<CheckPlot>],
) -> Option<TestClick> {
    use cw_doc::TestResult;
    let count =
        |wanted: fn(&TestResult) -> bool| outcomes.iter().filter(|o| wanted(&o.result)).count();
    let passed = count(|r| matches!(r, TestResult::Pass(_)));
    let failed = count(|r| matches!(r, TestResult::Fail { .. }));
    let skipped = outcomes.len() - passed - failed;
    ui.weak(format!("{passed} passed, {failed} failed, {skipped} skipped"));
    ui.add_space(4.0);
    let mut clicked = None;
    let grid = egui::Grid::new("tests").num_columns(4).striped(true).spacing([20.0, 6.0]);
    grid.show(ui, |ui| {
        for (index, outcome) in outcomes.iter().enumerate() {
            let (colour, verdict, detail) = told(outcome);
            ui.colored_label(colour, verdict);
            let name = ui.selectable_label(false, &outcome.name);
            if name.on_hover_text("Show it in the code").clicked() {
                clicked = Some(TestClick::Code(index));
            }
            if plots.get(index).is_some_and(Option::is_some) {
                if ui.small_button("Plot").on_hover_text("Show the curves of this test").clicked() {
                    clicked = Some(TestClick::Plot(index));
                }
            } else {
                ui.label("");
            }
            ui.weak(detail);
            ui.end_row();
        }
    });
    clicked
}

/// A value to read, not to reckon with.
fn short(value: f64, unit: &str) -> String {
    if !value.is_finite() {
        return "never".into();
    }
    match unit {
        // A duty or a count, which are not told in thousandths.
        "" if value.abs() < 1000.0 => format!("{}", (value * 1e4).round() / 1e4),
        _ => quantity(value, unit),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
