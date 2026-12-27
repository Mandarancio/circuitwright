//! The typed series the plot pane consumes: one x/y curve with metadata.

/// One plotted curve: the x values, the y values, and what they mean.
#[derive(Debug, Clone, PartialEq)]
pub struct Series {
    /// The variable name, e.g. `v(n1)` or `time`.
    pub name: String,
    /// The x values: time for tran, frequency for ac, sweep for dc.
    pub x: Vec<f64>,
    /// The y values.
    pub y: Vec<f64>,
    /// The unit of the y values: V for voltages, A for currents, W for power.
    pub unit: Unit,
}

/// The physical unit of a series.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    /// Volts.
    Volts,
    /// Amperes.
    Amps,
    /// Watts.
    Watts,
    /// A plain ratio or count, unitless.
    Unitless,
}

impl Unit {
    /// The unit suffix to show next to values.
    pub fn suffix(&self) -> &'static str {
        match self {
            Unit::Volts => "V",
            Unit::Amps => "A",
            Unit::Watts => "W",
            Unit::Unitless => "",
        }
    }
}

impl Series {
    /// A new series with no data.
    pub fn new(name: impl Into<String>, unit: Unit) -> Self {
        Self {
            name: name.into(),
            x: Vec::new(),
            y: Vec::new(),
            unit,
        }
    }

    /// Push one (x, y) point.
    pub fn push(&mut self, x: f64, y: f64) {
        self.x.push(x);
        self.y.push(y);
    }

    /// The number of points.
    pub fn len(&self) -> usize {
        self.x.len()
    }

    /// Whether the series is empty.
    pub fn is_empty(&self) -> bool {
        self.x.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn series_pushes_points() {
        let mut s = Series::new("v(n1)", Unit::Volts);
        s.push(0.0, 5.0);
        s.push(1e-3, 2.5);
        assert_eq!(s.len(), 2);
        assert_eq!(s.x[1], 1e-3);
        assert_eq!(s.y[1], 2.5);
    }
}