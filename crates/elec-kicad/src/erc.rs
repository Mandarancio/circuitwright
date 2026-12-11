//! The `kicad-cli sch erc` wrapper: ERC results as data.
//!
//! [`run`] executes `kicad-cli sch erc --format json` on a saved schematic
//! and parses its report into [`ErcViolation`]s. The GUI and the AI read
//! these instead of the CLI text.

use std::io;
use std::path::Path;
use std::process::Command;

use serde::Deserialize;

/// One ERC violation, as data.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ErcViolation {
    /// The sheet path the violation was found on, rooted at `/`.
    pub sheet: String,
    /// Severity: `error`, `warning` or `exclusion`.
    pub severity: String,
    /// The rule's type key, such as `pin_not_connected`.
    pub kind: String,
    /// The human-readable description.
    pub description: String,
    /// Where the violation is, when the report gives a position.
    pub position: Option<Position>,
}

/// A position on the sheet, in the report's coordinate units.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Position {
    pub x: f64,
    pub y: f64,
}

/// Why the ERC run failed.
#[derive(Debug)]
pub enum ErcError {
    /// `kicad-cli` is not on `PATH`.
    MissingBinary(io::Error),
    /// The CLI exited non-zero; the text is its stderr.
    Failed(String),
    /// The JSON report could not be parsed.
    Parse(serde_json::Error),
    /// The report holds a violation shape elecagent does not know.
    UnexpectedShape(String),
}

impl std::fmt::Display for ErcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBinary(error) => write!(
                f,
                "kicad-cli not found on PATH: {error} — install KiCad 10 to run ERC"
            ),
            Self::Failed(text) => write!(f, "kicad-cli sch erc failed: {text}"),
            Self::Parse(error) => write!(f, "ERC report is not valid JSON: {error}"),
            Self::UnexpectedShape(text) => write!(f, "unexpected ERC report: {text}"),
        }
    }
}

impl std::error::Error for ErcError {}

/// Runs ERC on `schematic` and returns every violation, errors and warnings.
///
/// Violations of one sheet are grouped after each other, in the order the
/// report lists them.
pub fn run(schematic: &Path) -> Result<Vec<ErcViolation>, ErcError> {
    let output = Command::new("kicad-cli")
        .args(["sch", "erc", "--format", "json", "--severity-all", "-o"])
        .arg(temp_report_path())
        .arg(schematic)
        .output()
        .map_err(ErcError::MissingBinary)?;
    if !output.status.success() {
        let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(ErcError::Failed(if text.is_empty() {
            format!("exit {}", output.status.code().unwrap_or(-1))
        } else {
            text
        }));
    }
    let text = std::fs::read_to_string(temp_report_path())
        .map_err(|error| ErcError::Failed(error.to_string()))?;
    parse(&text)
}

/// Parses a `kicad-cli sch erc --format json` report into violations.
pub fn parse(json: &str) -> Result<Vec<ErcViolation>, ErcError> {
    let report: Report = serde_json::from_str(json).map_err(ErcError::Parse)?;
    let mut violations = Vec::new();
    for sheet in report.sheets {
        for item in sheet.violations {
            let position = item
                .items
                .iter()
                .find_map(|entry| entry.pos.as_ref())
                .map(|pos| Position { x: pos.x, y: pos.y });
            violations.push(ErcViolation {
                sheet: sheet.path.clone(),
                severity: item.severity,
                kind: item.kind,
                description: item.description,
                position,
            });
        }
    }
    Ok(violations)
}

/// The ERC JSON report shape, as kicad-cli 10.0.8 writes it.
#[derive(Deserialize)]
struct Report {
    sheets: Vec<Sheet>,
}

#[derive(Deserialize)]
struct Sheet {
    path: String,
    violations: Vec<Violation>,
}

#[derive(Deserialize)]
struct Violation {
    description: String,
    severity: String,
    #[serde(rename = "type")]
    kind: String,
    items: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    pos: Option<Pos>,
}

#[derive(Deserialize)]
struct Pos {
    x: f64,
    y: f64,
}

/// The report's output path: a fresh file in the system temp dir per run.
fn temp_report_path() -> std::path::PathBuf {
    std::env::temp_dir().join(format!("elec-erc-{}.json", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    use elec_core::geometry::Placement;
    use elec_core::schematic::{Item, Schematic, SymbolInstance};

    use crate::sch::{LibPin, LibSymbol, PinType, SchematicFile, write_schematic};
    const REPORT: &str = r#"{
        "$schema": "https://schemas.kicad.org/erc.v1.json",
        "sheets": [
            {
                "path": "/",
                "violations": [
                    {
                        "description": "Pin not connected",
                        "items": [
                            {
                                "description": "Symbol R1 Pin 1 [Passive, Line]",
                                "pos": { "x": 50.8, "y": 54.61 },
                                "uuid": "abc"
                            }
                        ],
                        "severity": "error",
                        "type": "pin_not_connected"
                    }
                ]
            },
            {
                "path": "/sheet2",
                "violations": [
                    {
                        "description": "Hierarchical label pin not connected",
                        "items": [],
                        "severity": "warning",
                        "type": "label_repeated"
                    }
                ]
            }
        ]
    }"#;

    #[test]
    fn a_report_parses_into_violations_with_positions() {
        let violations = parse(REPORT).unwrap();
        assert_eq!(violations.len(), 2);
        assert_eq!(violations[0].kind, "pin_not_connected");
        assert_eq!(violations[0].severity, "error");
        assert_eq!(violations[0].sheet, "/");
        let position = violations[0].position.expect("position");
        assert!((position.x - 50.8).abs() < 1e-9);
        assert!((position.y - 54.61).abs() < 1e-9);
        assert_eq!(violations[1].kind, "label_repeated");
        assert_eq!(violations[1].sheet, "/sheet2");
        assert_eq!(violations[1].severity, "warning");
        assert!(violations[1].position.is_none());
    }

    #[test]
    fn a_malformed_report_is_an_error() {
        assert!(parse("not json").is_err());
    }

    #[test]
    fn a_missing_binary_names_the_dependency() {
        // An empty PATH cannot find kicad-cli: the error must say so.
        let error = ErcError::MissingBinary(io::Error::new(
            io::ErrorKind::NotFound,
            "No such file or directory (os error 2)",
        ));
        let text = error.to_string();
        assert!(text.contains("kicad-cli"), "{text}");
        assert!(text.contains("install"), "{text}");
    }

    #[test]
    fn erc_of_a_known_bad_schematic_reports_the_violation() {
        // A project whose symbol pins touch no wires: KiCad reports
        // pin_not_connected. Skipped when kicad-cli is not installed.
        let scratch = std::env::temp_dir().join(format!("elec-kicad-erc-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&scratch).unwrap();
        let schematic = scratch.join("bad.kicad_sch");
        let mut document = Schematic::new("bad");
        document.items.push(Item::Symbol(SymbolInstance::new(
            "Device:R",
            Placement {
                position: elec_core::geometry::Point {
                    x: elec_core::geometry::Millimetres(50.8),
                    y: elec_core::geometry::Millimetres(50.8),
                },
                rotation: elec_core::geometry::Degrees(0.0),
                mirror: None,
            },
        )));
        let mut resistor = LibSymbol {
            lib_id: "Device:R".to_string(),
            power: None,
            graphics: Vec::new(),
            pins: Vec::new(),
            pin_numbers: false,
            pin_names: false,
            pin_name_offset: elec_core::geometry::Millimetres(0.0),
        };
        for number in ["1", "2"] {
            resistor.pins.push(LibPin {
                number: number.to_string(),
                name: number.to_string(),
                pin_type: PinType::Passive,
                at: Placement {
                    position: elec_core::geometry::Point {
                        x: elec_core::geometry::Millimetres(if number == "1" { 0.0 } else { 5.08 }),
                        y: elec_core::geometry::Millimetres(0.0),
                    },
                    rotation: elec_core::geometry::Degrees(0.0),
                    mirror: None,
                },
                length: elec_core::geometry::Millimetres(2.54),
                unit: 1,
                body_style: 0,
            });
        }
        let file = SchematicFile {
            document,
            lib_symbols: vec![resistor],
            power_references: Vec::new(),
        };
        std::fs::write(&schematic, write_schematic(&file)).unwrap();
        let Ok(output) = Command::new("kicad-cli")
            .args(["sch", "erc", "--format", "json", "--severity-all", "-o"])
            .arg(scratch.join("bad-erc.json"))
            .arg(&schematic)
            .output()
        else {
            // No kicad-cli on this machine: nothing to check against.
            return;
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report = std::fs::read_to_string(scratch.join("bad-erc.json")).unwrap();
        let violations = parse(&report).unwrap();
        assert!(
            violations.iter().any(|v| v.kind == "pin_not_connected"),
            "{violations:?}"
        );
        std::fs::remove_dir_all(&scratch).ok();
    }
}
