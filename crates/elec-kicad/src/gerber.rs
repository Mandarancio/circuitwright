//! The `kicad-cli pcb export gerbers` wrapper: a board's Gerbers, plotted
//! by KiCad's own plotter.
//!
//! [`export_gerbers`] writes a board to a temporary `.kicad_pcb`, runs the
//! CLI's gerber plot on it, and returns the paths of the plotted files. The
//! board text comes from [`elec_pcb::write_board`], so a lowered `board{}`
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
            Self::Failed(text) => write!(f, "kicad-cli pcb export gerbers failed: {text}"),
            Self::Io(error) => write!(f, "Gerber output directory error: {error}"),
        }
    }
}

impl std::error::Error for GerberError {}

/// Plots `board_text` as Gerbers into `output_dir` and returns the plotted
/// files in directory order.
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

    let output = Command::new("kicad-cli")
        .args(["pcb", "export", "gerbers", "--layers", "F.Cu,B.Cu", "-o"])
        .arg(output_dir)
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

    // KiCad plots copper, paste, adhesive, courtyard and margin layers with
    // assorted extensions; collect every Gerber-family file in the output.
    let is_gerber = |path: &Path| {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "gbr" | "gtl" | "gbl" | "gtp" | "gbp" | "gta" | "gba" | "gml" | "gm1"
                )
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

#[cfg(test)]
mod tests {
    use super::*;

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