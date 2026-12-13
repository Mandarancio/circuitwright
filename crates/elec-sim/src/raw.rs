//! The ngspice raw-file parser: binary and ASCII raws into typed series.
//!
//! ngspice's rawfile format (see ngspice's `src/frontend/rawfile.c`) is a
//! NUL-terminated `key: value` header followed by the data:
//!
//! ```text
//! title: * ...
//! date: ...
//! plotname: ...
//! flags: real
//! no. variables: 2
//! variables:
//! 0       time    time
//! 1       v(n1)   voltage
//! no. points: 3
//! values:
//! 0.000000000000e+00 5.000000000000e+00
//! ```
//!
//! In binary raws (`flags: binary`) every value is an IEEE-754 double and
//! the header keys/values are separated from the data by NUL bytes; in ASCII
//! raws the values are text. Both parse here.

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

/// The parsed raw header.
#[derive(Debug)]
struct Header {
    /// The variables, in column order; index 0 is the x axis.
    vars: Vec<Var>,
    /// The number of data points.
    points: usize,
    /// Whether the data is binary (IEEE-754 doubles).
    binary: bool,
    /// The byte offset where the data starts, past the `values:` line.
    data_offset: usize,
}

/// Parse a raw file into one series per non-x variable.
pub fn parse(path: &Path) -> Result<Vec<Series>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read raw: {e}"))?;
    let header = parse_header(&bytes)?;
    if header.vars.len() < 2 {
        return Ok(Vec::new());
    }
    let x = read_x(&bytes, &header)?;
    let mut series = Vec::new();
    for (i, var) in header.vars.iter().enumerate().skip(1) {
        let y = read_column(&bytes, &header, i)?;
        let mut s = Series::new(var.name.clone(), unit_of(var));
        s.x = x.clone();
        s.y = y;
        series.push(s);
    }
    Ok(series)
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

/// Split the file into header bytes and the rest.
///
/// The header is a NUL-terminated text block: everything up to and
/// including the NUL that ends the `values:` line.
fn split(bytes: &[u8]) -> Result<(&[u8], &[u8]), String> {
    // Find the "values:" key, then the NUL that ends the header.
    let values = find_key(bytes, b"values:")
        .ok_or_else(|| "no `values:` key in raw header".to_string())?;
    // The header ends at the first NUL after `values:`; the data follows it.
    let end = bytes[values..]
        .iter()
        .position(|&b| b == 0)
        .ok_or("unterminated values line")?;
    let data_start = values + end + 1;
    Ok((&bytes[..values], &bytes[data_start..]))
}

/// Find the byte offset of a header key at the start of a line.
fn find_key(bytes: &[u8], key: &[u8]) -> Option<usize> {
    if bytes.starts_with(key) {
        return Some(0);
    }
    bytes
        .windows(key.len())
        .enumerate()
        .find(|(i, w)| *w == key && (*i == 0 || bytes[*i - 1] == 0 || bytes[*i - 1] == b'\n'))
        .map(|(i, _)| i)
}

/// Parse the header.
fn parse_header(bytes: &[u8]) -> Result<Header, String> {
    let (head, _rest) = split(bytes)?;
    let head = std::str::from_utf8(head).map_err(|_| "raw header is not UTF-8")?;
    let mut binary = false;
    let mut points = 0usize;
    let mut vars: Vec<Var> = Vec::new();
    let mut in_vars = false;
    for line in head.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((key, value)) = line.split_once(':') {
            match key.trim() {
                "flags" => binary = value.trim() == "binary",
                "no. points" => points = value.trim().parse().unwrap_or(0),
                "variables" => in_vars = true,
                "no. variables" => in_vars = false,
                _ => {}
            }
            continue;
        }
        // Inside the variables block, a line is `<idx> <name> <kind>`.
        if in_vars {
            let mut cols = line.split_whitespace();
            if let (Some(_idx), Some(name)) = (cols.next(), cols.next()) {
                let kind = cols.next().unwrap_or("").to_string();
                vars.push(Var {
                    name: name.to_string(),
                    kind,
                });
            }
        }
    }
    if vars.is_empty() {
        return Err("no variables in raw header".to_string());
    }
    Ok(Header {
        vars,
        points,
        binary,
        data_offset: bytes.len() - _rest.len(),
    })
}

/// Read the x-axis column.
fn read_x(bytes: &[u8], header: &Header) -> Result<Vec<f64>, String> {
    read_column(bytes, header, 0)
}

/// Read one column of the data section.
fn read_column(bytes: &[u8], header: &Header, column: usize) -> Result<Vec<f64>, String> {
    let data = &bytes[header.data_offset..];
    let nvars = header.vars.len();
    let count = header.points.max(data.len() / (nvars * 8).max(1));
    if header.binary {
        // Binary: IEEE-754 doubles, one row of nvars per point.
        let row = nvars * 8;
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let off = i * row + column * 8;
            if off + 8 > data.len() {
                break;
            }
            let buf: [u8; 8] = data[off..off + 8].try_into().unwrap();
            out.push(f64::from_le_bytes(buf));
        }
        Ok(out)
    } else {
        // ASCII: whitespace-separated text, one row per point.
        let text = std::str::from_utf8(data).map_err(|_| "raw data is not UTF-8")?;
        let mut out = Vec::with_capacity(count);
        for line in text.lines() {
            let cols: Vec<&str> = line.split_whitespace().collect();
            if cols.len() <= column {
                continue;
            }
            if let Ok(v) = cols[column].parse::<f64>() {
                out.push(v);
            }
        }
        Ok(out)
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

    /// Build a tiny ASCII raw: time + v(n1), 3 points. The header ends with
    /// a NUL right after the `values:` line, per ngspice's rawfile.c.
    fn ascii_raw() -> String {
        let mut s = String::new();
        s.push_str("title: * test\n");
        s.push_str("flags: ascii\n");
        s.push_str("no. variables: 2\n");
        s.push_str("variables:\n");
        s.push_str("0\ttime\ttime\n");
        s.push_str("1\tv(n1)\tvoltage\n");
        s.push_str("no. points: 3\n");
        s.push_str("values:\n\0");
        s.push_str("0.000000000000e+00\t5.000000000000e+00\n");
        s.push_str("1.000000000000e-03\t2.500000000000e+00\n");
        s.push_str("2.000000000000e-03\t1.250000000000e+00\n");
        s
    }

    #[test]
    fn ascii_raw_parses_into_series() {
        let dir = std::env::temp_dir().join("elec-sim-raw-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("circuit.raw");
        std::fs::write(&path, ascii_raw()).unwrap();
        let series = parse(&path).unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].name, "v(n1)");
        assert_eq!(series[0].unit, Unit::Volts);
        assert_eq!(series[0].len(), 3);
        assert_eq!(series[0].x[1], 1e-3);
        assert_eq!(series[0].y[1], 2.5);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn binary_raw_parses_into_series() {
        let dir = std::env::temp_dir().join("elec-sim-raw-bin-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("circuit.raw");
        let mut s = String::new();
        s.push_str("title: * test\n");
        s.push_str("flags: binary\n");
        s.push_str("no. variables: 2\n");
        s.push_str("variables:\n");
        s.push_str("0\ttime\ttime\n");
        s.push_str("1\tv(n1)\tvoltage\n");
        s.push_str("no. points: 2\n");
        s.push_str("values:\n\0");
        // Two rows of two little-endian doubles.
        let mut bytes = s.into_bytes();
        for v in [0.0f64, 5.0, 1e-3, 2.5] {
            bytes.extend_from_slice(&v.to_le_bytes());
        }
        std::fs::write(&path, &bytes).unwrap();
        let series = parse(&path).unwrap();
        assert_eq!(series.len(), 1);
        assert_eq!(series[0].len(), 2);
        assert_eq!(series[0].x[1], 1e-3);
        assert_eq!(series[0].y[1], 2.5);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}