//! The `kicad-cli pcb export` wrapper: what a maker needs to make a board,
//! its Gerbers and its drill file, plotted by KiCad's own plotter.
//!
//! [`export_gerbers`] writes a board to a temporary `.kicad_pcb`, runs the
//! CLI's gerber and drill plots on it, and returns the paths of the plotted files. The
//! board text comes from [`cw_pcb::write_board`], so a lowered `board{}`
//! block exports without ever touching a KiCad project file.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Why the Gerber export failed.
#[derive(Debug)]
pub enum GerberError {
    /// `kicad-cli` is not on `PATH`.
    MissingBinary(io::Error),
    /// The CLI exited non-zero; the text is its stderr.
    Failed(String),
    /// The output directory could not be created or written.
    Io(io::Error),
}

impl std::fmt::Display for GerberError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBinary(error) => write!(
                f,
                "kicad-cli not found on PATH: {error} — install KiCad 10 to export Gerbers"
            ),
            Self::Failed(text) => write!(f, "kicad-cli pcb export failed: {text}"),
            Self::Io(error) => write!(f, "Gerber output directory error: {error}"),
        }
    }
}

impl std::error::Error for GerberError {}

/// Plots `board_text` into `output_dir`: copper, solder mask, paste, legend
/// and edge as Gerbers, and the holes. Returns the files in directory order.
///
/// `output_dir` is created when missing. The board is written to a
/// `board.kicad_pcb` next to the output so the CLI has a real file to
/// plot; the board file is left in place for the caller to inspect or
/// clean up.
pub fn export_gerbers(
    board_text: &str,
    output_dir: &Path,
) -> Result<Vec<PathBuf>, GerberError> {
    std::fs::create_dir_all(output_dir).map_err(GerberError::Io)?;
    let board_path = output_dir.join("board.kicad_pcb");
    std::fs::write(&board_path, board_text).map_err(GerberError::Io)?;

    let layers = format!("{},{OTHERS}", copper_layers(board_text));
    // The CLI takes the folder of the drill file only with a slash at its end.
    let folder = output_dir.join("");
    let plots: [&[&str]; 2] = [&["gerbers", "--layers", &layers], &["drill"]];
    for plot in plots {
        let output = Command::new("kicad-cli")
            .args(["pcb", "export"])
            .args(plot)
            .arg("-o")
            .arg(&folder)
            .arg(&board_path)
            .output()
            .map_err(GerberError::MissingBinary)?;
        if !output.status.success() {
            let text = String::from_utf8_lossy(&output.stderr).trim().to_string();
            let _ = std::fs::remove_file(&board_path);
            return Err(GerberError::Failed(if text.is_empty() {
                format!("exit {}", output.status.code().unwrap_or(-1))
            } else {
                text
            }));
        }
    }

    // KiCad gives each layer an extension of its own.
    let is_gerber = |path: &Path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "gbr" | "gtl" | "gbl" | "gts" | "gbs" | "gto" | "gbo" | "gtp" | "gbp" | "gta" | "gba" | "gml" | "gm1" | "drl"
                ) || is_inner(e)
            })
    };
    let mut files: Vec<PathBuf> = std::fs::read_dir(output_dir)
        .map_err(GerberError::Io)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| is_gerber(path))
        .collect();
    files.sort();
    Ok(files)
}

/// The layers beside the copper that a board is made of.
const OTHERS: &str = "F.Mask,B.Mask,F.Paste,B.Paste,F.Silkscreen,B.Silkscreen,Edge.Cuts";

/// Whether an extension is that of an inner copper layer: `g1`, `g2`, …
fn is_inner(extension: &str) -> bool {
    let number = extension.strip_prefix(['g', 'G']);
    number.is_some_and(|n| !n.is_empty() && n.bytes().all(|byte| byte.is_ascii_digit()))
}

/// The copper layers in a board's table of layers, as the CLI takes them.
fn copper_layers(board_text: &str) -> String {
    let table = board_text.split_once("(layers").map_or("", |(_, rest)| rest);
    let table = table.split_once("Edge.Cuts").map_or(table, |(table, _)| table);
    let inner = (1..=30).map(|number| format!("In{number}.Cu"));
    let inner = inner.filter(|name| table.contains(&format!("\"{name}\"")));
    let names = std::iter::once("F.Cu".to_string()).chain(inner).chain(["B.Cu".to_string()]);
    names.collect::<Vec<_>>().join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inner_layers_are_plotted_too() {
        let board = r#"(kicad_pcb (layers (0 "F.Cu" signal) (4 "In1.Cu" signal)
            (6 "In2.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)))"#;
        assert_eq!(copper_layers(board), "F.Cu,In1.Cu,In2.Cu,B.Cu");
        assert_eq!(copper_layers("(kicad_pcb)"), "F.Cu,B.Cu");
        assert!(is_inner("g1") && is_inner("g12") && !is_inner("gbr") && !is_inner("g"));
    }

    /// The error text for a missing binary names kicad-cli and the fix.
    #[test]
    fn missing_binary_error_is_actionable() {
        let error = GerberError::MissingBinary(io::Error::new(
            io::ErrorKind::NotFound,
            "not found",
        ));
        let text = error.to_string();
        assert!(text.contains("kicad-cli"), "names the binary: {text}");
        assert!(text.contains("KiCad 10"), "names the fix: {text}");
    }
}