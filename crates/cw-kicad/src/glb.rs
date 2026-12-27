//! The `kicad-cli pcb export glb` wrapper: a board as a 3D model.

use std::io;
use std::path::Path;
use std::process::Command;

/// Why the 3D export failed.
#[derive(Debug)]
pub enum GlbError {
    /// `kicad-cli` is not on `PATH`.
    MissingBinary(io::Error),
    /// The CLI wrote no model; the text is what it said.
    Failed(String),
    /// The model could not be read back.
    Io(io::Error),
}

impl std::fmt::Display for GlbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingBinary(error) => write!(
                f,
                "kicad-cli not found on PATH: {error} — install KiCad 10 to build the 3D view"
            ),
            Self::Failed(text) => write!(f, "kicad-cli pcb export glb failed: {text}"),
            Self::Io(error) => write!(f, "cannot read the 3D model: {error}"),
        }
    }
}

impl std::error::Error for GlbError {}

/// Exports the `.kicad_pcb` at `board` and returns the `.glb`: the body,
/// copper, silkscreen and the components' 3D models.
///
/// The board is read where it is, so models it names relative to its
/// project resolve.
pub fn export_glb(board: &Path) -> Result<Vec<u8>, GlbError> {
    let out = std::env::temp_dir().join(format!("circuitwright-{}.glb", uuid::Uuid::new_v4()));
    let output = Command::new("kicad-cli")
        .args(["pcb", "export", "glb", "--subst-models"])
        .args(["--include-tracks", "--include-pads", "--include-zones"])
        .args(["--include-silkscreen", "-o"])
        .arg(&out)
        .arg(board)
        .output()
        .map_err(GlbError::MissingBinary)?;
    // A component model KiCad cannot find is a complaint, not a failure:
    // what counts is whether there is a model.
    if out.exists() {
        let glb = std::fs::read(&out).map_err(GlbError::Io);
        let _ = std::fs::remove_file(&out);
        return glb;
    }
    let said = complaint(
        &String::from_utf8_lossy(&output.stderr),
        &String::from_utf8_lossy(&output.stdout),
    );
    Err(GlbError::Failed(
        said.unwrap_or_else(|| output.status.to_string()),
    ))
}

/// What the CLI gave as its reason. It warns on stderr about things that
/// stop nothing, and puts errors on either stream, so warnings only count
/// when there is nothing else.
fn complaint(stderr: &str, stdout: &str) -> Option<String> {
    let lines = || stderr.lines().chain(stdout.lines()).map(str::trim);
    let join = |lines: Vec<&str>| (!lines.is_empty()).then(|| lines.join("\n"));
    join(
        lines()
            .filter(|l| !l.is_empty() && !l.contains("Warning:"))
            .collect(),
    )
    .or_else(|| join(lines().filter(|l| !l.is_empty()).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_kicad() -> bool {
        Command::new("kicad-cli").arg("version").output().is_ok()
    }

    #[test]
    fn a_warning_does_not_hide_the_error() {
        let stderr = "00:11:11: Warning: Invalid lock file '/tmp/x'.\n";
        let stdout = "Failed to load board: Expecting at\n";
        assert_eq!(
            complaint(stderr, stdout).as_deref(),
            Some("Failed to load board: Expecting at")
        );
    }

    #[test]
    fn a_lone_warning_is_still_reported() {
        assert_eq!(complaint("Warning: odd", ""), Some("Warning: odd".into()));
    }

    /// A directory with `b.kicad_pcb`, a board with `outline`.
    fn board(outline: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("cw-glb-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let text = format!(
            r#"(kicad_pcb (version 20241229) (generator "circuitwright") (general (thickness 1.6))
            (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)) {outline})"#
        );
        std::fs::write(dir.join("b.kicad_pcb"), text).unwrap();
        dir
    }

    #[test]
    fn a_board_exports_as_a_glb() {
        if !has_kicad() {
            return;
        }
        let dir = board(
            r#"(gr_rect (start 0 0) (end 20 10) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts"))"#,
        );
        let glb = export_glb(&dir.join("b.kicad_pcb"));
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(glb.expect("exports").starts_with(b"glTF"));
    }

    #[test]
    fn a_missing_board_is_an_error_with_a_message() {
        if !has_kicad() {
            return;
        }
        let error = export_glb(Path::new("/nonexistent/x.kicad_pcb")).unwrap_err();
        assert!(
            matches!(&error, GlbError::Failed(text) if !text.is_empty()),
            "{error:?}"
        );
    }
}
