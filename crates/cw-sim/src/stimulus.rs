//! What a test does to a circuit while time passes: contacts that close,
//! resistors that change, nets that are driven and parts that break.

use std::collections::BTreeMap;
use std::fmt::Write;

/// A value that changes at times, in seconds; the first is that of the start.
pub type Steps = Vec<(f64, f64)>;

/// How long a change takes, for ngspice takes none in no time.
pub const EDGE: f64 = 1e-7;

/// All that happens, by the references of parts and the names of nets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stimulus {
    /// Whether a contact is closed: 1 or 0.
    pub contacts: BTreeMap<String, Steps>,
    /// The ohms of a resistor, or where a potentiometer stands, 0 to 1.
    pub settings: BTreeMap<String, Steps>,
    /// What a chip measures by its model, by the chip and the name of it.
    pub senses: BTreeMap<(String, String), Steps>,
    /// The signals on a net, by when each takes over from the one before.
    pub drives: BTreeMap<String, Vec<(f64, Signal)>>,
    /// Since when no current goes through a part.
    pub open: BTreeMap<String, f64>,
    /// Since when the ends of a part are joined.
    pub short: BTreeMap<String, f64>,
    /// What the pins of chips do that run their firmware.
    pub pins: Vec<PinSource>,
}

/// The pin of a chip: a source with some resistance, both of which change.
#[derive(Debug, Clone, PartialEq)]
pub struct PinSource {
    pub net: String,
    pub volts: Steps,
    pub ohms: Steps,
}

/// A signal, whose own time begins when it takes over.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Pwm { frequency: f64, duty: f64, high: f64 },
    Sine { frequency: f64, amplitude: f64, offset: f64 },
    /// Volts at times, straight lines between them, and the last one after.
    Points(Steps),
}

impl Signal {
    /// How long one round of it takes.
    pub fn period(&self) -> Option<f64> {
        match self {
            Signal::Pwm { frequency, .. } | Signal::Sine { frequency, .. } => Some(1.0 / frequency),
            Signal::Points(_) => None,
        }
    }

    /// The source for ngspice, of a signal that begins at `at`.
    pub(crate) fn source(&self, at: f64) -> String {
        match self {
            Signal::Pwm { duty, high, .. } if *duty <= 0.0 || *duty >= 1.0 => format!("DC {:e}", duty.round() * high),
            Signal::Pwm { frequency, duty, high } => {
                let period = 1.0 / frequency;
                // Measured at half its height the pulse is as long as asked.
                let edge = (period / 200.0).min(period * duty / 4.0).min(period * (1.0 - duty) / 4.0).min(1e-6);
                let long = period * duty - edge;
                format!("PULSE(0 {high:e} {at:e} {edge:e} {edge:e} {long:e} {period:e})")
            }
            Signal::Sine { frequency, amplitude, offset } => format!("SIN({offset:e} {amplitude:e} {frequency:e} {at:e})"),
            Signal::Points(points) => {
                let points: Steps = points.iter().map(|(time, volts)| (time + at, *volts)).collect();
                pwl(&points)
            }
        }
    }
}

/// Straight lines between points. ngspice wants the times to rise.
fn pwl(points: &[(f64, f64)]) -> String {
    let mut text = String::from("PWL(");
    let mut last = f64::NEG_INFINITY;
    for (time, value) in points {
        let time = if *time <= last { last + EDGE / 100.0 } else { *time };
        let _ = write!(text, "{time:.12e} {value:e} ");
        last = time;
    }
    text.trim_end().to_string() + ")"
}

/// A value that stays from one step to the next.
pub(crate) fn stairs(steps: &[(f64, f64)]) -> String {
    pwl(&course(steps))
}

/// The points between which such a value goes in straight lines, as ngspice
/// has it.
pub fn course(steps: &[(f64, f64)]) -> Steps {
    let mut points: Steps = Vec::new();
    for (time, value) in steps {
        match points.last() {
            Some((_, before)) if *time > 0.0 => {
                let before = *before;
                points.push((*time, before));
                points.push((time + EDGE, *value));
            }
            // What is done before any time passes is so from the start.
            _ => points = vec![(0.0, *value)],
        }
    }
    points
}

/// What such a value is at a time.
pub fn value_at(steps: &[(f64, f64)], time: f64) -> f64 {
    let after = steps.partition_point(|step| step.0 <= time);
    steps[after.saturating_sub(1)].1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stair_begins_with_what_is_done_first() {
        assert_eq!(stairs(&[(0.0, 0.0), (0.0, 1.0)]), "PWL(0.000000000000e0 1e0)");
        let two = stairs(&[(0.0, 0.0), (1e-3, 1.0)]);
        assert_eq!(two, "PWL(0.000000000000e0 0e0 1.000000000000e-3 0e0 1.000100000000e-3 1e0)");
        assert_eq!(value_at(&[(0.0, 5.0), (2.0, 7.0)], 1.9), 5.0);
        assert_eq!(value_at(&[(0.0, 5.0), (2.0, 7.0)], 2.0), 7.0);
    }

    #[test]
    fn a_pulse_is_as_long_as_its_duty_says() {
        let text = Signal::Pwm { frequency: 1e3, duty: 0.25, high: 5.0 }.source(0.0);
        assert_eq!(text, "PULSE(0 5e0 0e0 1e-6 1e-6 2.49e-4 1e-3)");
        assert_eq!(Signal::Pwm { frequency: 1e3, duty: 1.0, high: 5.0 }.source(0.0), "DC 5e0");
    }
}
