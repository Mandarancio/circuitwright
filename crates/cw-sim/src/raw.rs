//! The ngspice raw-file parser: binary and ASCII raws into typed series.
//!
//! A raw file is a text header, then the data (see ngspice's
//! `src/frontend/rawfile.c`):
//!
//! ```text
//! Title: * circuitwright
//! Plotname: Transient Analysis
//! Flags: real
//! No. Variables: 2
//! No. Points: 59
//! Variables:
//!     0  time   time
//!     1  v(n1)  voltage
//! Binary:
//! ```
//!
//! After `Binary:` every value is a double, two for `Flags: complex`, as
//! an `ac` analysis has; after `Values:` they are text, each point led by
//! its number. A complex value is plotted by its magnitude.

use crate::series::{Series, Unit};
use std::path::Path;

/// One variable of the raw file: its name and the header's description.
#[derive(Debug, Clone)]
struct Var {
    /// The variable name, e.g. `v(n1)`.
    name: String,
    /// The header description, e.g. `voltage`.
    kind: String,
}

/// Parse a raw file into one series per non-x variable.
pub fn parse(path: &Path) -> Result<Vec<Series>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read raw: {e}"))?;
    parse_bytes(&bytes)
}

fn parse_bytes(bytes: &[u8]) -> Result<Vec<Series>, String> {
    let mut vars: Vec<Var> = Vec::new();
    let (mut complex, mut points) = (false, 0usize);
    let mut in_vars = false;
    let mut rest = bytes;
    let binary = loop {
        let end = rest.iter().position(|b| *b == b'\n').ok_or("the raw file has no data")?;
        let line = String::from_utf8_lossy(&rest[..end]).trim().to_string();
        rest = &rest[end + 1..];
        let (key, value) = line.split_once(':').unwrap_or((&line, ""));
        match key.to_ascii_lowercase().as_str() {
            "binary" => break true,
            "values" => break false,
            "flags" => complex = value.contains("complex"),
            "no. points" => points = value.trim().parse().unwrap_or(0),
            "variables" => in_vars = true,
            _ if in_vars => {
                let mut cols = line.split_whitespace().skip(1);
                if let Some(name) = cols.next() {
                    let kind = cols.next().unwrap_or("").to_string();
                    vars.push(Var { name: name.to_string(), kind });
                }
            }
            _ => {}
        }
    };
    if vars.len() < 2 {
        return Ok(Vec::new());
    }
    let values = if binary { doubles(rest, complex) } else { texts(rest, vars.len()) };
    let rows: Vec<&[(f64, f64)]> = values.chunks_exact(vars.len()).take(points).collect();
    let x: Vec<f64> = rows.iter().map(|row| row[0].0).collect();
    let series = vars.iter().enumerate().skip(1).map(|(column, var)| {
        let mut series = Series::new(var.name.clone(), unit_of(var));
        series.x = x.clone();
        let value = |(re, im): (f64, f64)| if complex { re.hypot(im) } else { re };
        series.y = rows.iter().map(|row| value(row[column])).collect();
        series
    });
    Ok(series.collect())
}

/// The values of a binary file, with their imaginary parts.
fn doubles(data: &[u8], complex: bool) -> Vec<(f64, f64)> {
    let values = data.as_chunks::<8>().0.iter().map(|bytes| f64::from_le_bytes(*bytes));
    if complex {
        let values: Vec<f64> = values.collect();
        values.as_chunks::<2>().0.iter().map(|[real, imaginary]| (*real, *imaginary)).collect()
    } else {
        values.map(|value| (value, 0.0)).collect()
    }
}

/// The values of an ASCII file, with their imaginary parts, the points'
/// numbers left out.
fn texts(data: &[u8], columns: usize) -> Vec<(f64, f64)> {
    String::from_utf8_lossy(data)
        .split_whitespace()
        .enumerate()
        .filter(|(index, _)| index % (columns + 1) != 0)
        .map(|(_, text)| {
            let (re, im) = text.split_once(',').unwrap_or((text, "0"));
            (re.parse().unwrap_or(f64::NAN), im.parse().unwrap_or(0.0))
        })
        .collect()
}

/// The unit of a variable by its name and header kind.
fn unit_of(var: &Var) -> Unit {
    if var.kind == "voltage" || var.name.starts_with("v(") {
        Unit::Volts
    } else if var.kind == "current" || var.name.starts_with("i(") {
        Unit::Amps
    } else if var.kind == "power" || var.name.starts_with("p(") {
        Unit::Watts
    } else {
        Unit::Unitless
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_of_variants() {
        let v = Var { name: "v(n1)".into(), kind: "voltage".into() };
        assert_eq!(unit_of(&v), Unit::Volts);
        let i = Var { name: "i(v1)".into(), kind: "current".into() };
        assert_eq!(unit_of(&i), Unit::Amps);
        let t = Var { name: "time".into(), kind: "time".into() };
        assert_eq!(unit_of(&t), Unit::Unitless);
    }

    const HEADER: &str = "Title: * t\nDate: Sun Dec 27 00:38:34  2026\nPlotname: P\n\
        Flags: FLAGS\nNo. Variables: 2\nNo. Points: 2\nVariables:\n\
        \t0\ttime\ttime\n\t1\tv(n1)\tvoltage\n";

    fn binary(flags: &str, values: &[f64]) -> Vec<Series> {
        let mut bytes = HEADER.replace("FLAGS", flags).into_bytes();
        bytes.extend(b"Binary:\n");
        bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        parse_bytes(&bytes).unwrap()
    }

    #[test]
    fn binary_values_are_read_point_by_point() {
        // The first value holds a newline byte, which ends no line here.
        let odd = f64::from_le_bytes([10, 10, 0, 0, 0, 0, 0xf0, 0x3f]);
        let series = binary("real", &[0.0, odd, 1e-3, 2.5]);
        assert_eq!(series.len(), 1);
        assert_eq!((series[0].name.as_str(), series[0].unit), ("v(n1)", Unit::Volts));
        assert_eq!(series[0].x, [0.0, 1e-3]);
        assert_eq!(series[0].y, [odd, 2.5]);
    }

    #[test]
    fn complex_values_are_read_as_magnitudes() {
        let series = binary("complex", &[10.0, 0.0, 3.0, 4.0, 20.0, 0.0, 0.0, -2.0]);
        assert_eq!(series[0].x, [10.0, 20.0]);
        assert_eq!(series[0].y, [5.0, 2.0]);
    }

    #[test]
    fn text_values_are_read_without_the_points_numbers() {
        let text = HEADER.replace("FLAGS", "real") + "Values:\n 0\t0.0e0\n\t5.0e0\n\n 1\t1.0e-3\n\t2.5e0\n\n";
        let series = parse_bytes(text.as_bytes()).unwrap();
        assert_eq!(series[0].x, [0.0, 1e-3]);
        assert_eq!(series[0].y, [5.0, 2.5]);
    }

    #[test]
    fn a_file_cut_short_is_an_error() {
        assert!(parse_bytes(b"Title: * t\nFlags: real\n").is_err());
    }
}
