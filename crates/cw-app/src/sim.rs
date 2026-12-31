//! The simulation in the window: runs of [`cw_build::sim`] in the
//! background, and its results as plots and tables.
use std::path::PathBuf;
use cw_build::Settings;
pub use cw_build::sim::{Plot, analyses_of, quantity, run, run_op};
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
        self.error = run.error;
        false
    }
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
        chart(ui, series, CURVES[index % CURVES.len()], room.max(110.0), cursor);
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
        painter.text(at, align, quantity(value, ""), small.clone(), theme::FAINT);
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

/// The outcome of every `test` block. Returns the number of the one clicked.
pub fn tests_ui(ui: &mut egui::Ui, outcomes: &[cw_doc::Outcome]) -> Option<usize> {
    use cw_doc::TestResult;
    let count =
        |wanted: fn(&TestResult) -> bool| outcomes.iter().filter(|o| wanted(&o.result)).count();
    let passed = count(|r| matches!(r, TestResult::Pass(_)));
    let failed = count(|r| matches!(r, TestResult::Fail { .. }));
    let skipped = outcomes.len() - passed - failed;
    ui.weak(format!("{passed} passed, {failed} failed, {skipped} skipped"));
    ui.add_space(4.0);
    let mut clicked = None;
    let grid = egui::Grid::new("tests").num_columns(3).striped(true).spacing([20.0, 6.0]);
    grid.show(ui, |ui| {
        for (index, outcome) in outcomes.iter().enumerate() {
            let (colour, verdict, detail) = match &outcome.result {
                TestResult::Pass(got) => (theme::GOOD, "Pass", short(*got, outcome.unit)),
                TestResult::Fail { wanted, got } => {
                    (theme::BAD, "Fail", format!("should be {wanted}, is {}", short(*got, outcome.unit)))
                }
                TestResult::Skipped(reason) => (theme::FAINT, "Skipped", reason.clone()),
            };
            ui.colored_label(colour, verdict);
            let name = ui.selectable_label(false, &outcome.name);
            if name.on_hover_text("Show it in the code").clicked() {
                clicked = Some(index);
            }
            ui.weak(match &outcome.note {
                Some(note) => format!("{detail} ({note})"),
                None => detail,
            });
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
