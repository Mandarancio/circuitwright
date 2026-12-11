//! Crash recovery: the shell saves itself every so often into
//! `<project>/.elec/autosave/`, and reopening a project whose autosave is
//! newer than the last save offers to recover it.
//!
//! The autosave directory holds two files, both plain text:
//! - `autosave.kicad_sch`, the root sheet as it was at the last save;
//! - `autosave.toml`, the time of that save, in Unix seconds, and the
//!   project's `.kicad_pro` path, so a moved project does not recover onto
//!   the wrong one.
//!
//! A save is due when at least [`AUTOSAVE_SECS`] have passed since the last
//! one, or the first time after opening; the timer is the caller's, so a
//! headless test can drive it.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use elec_core::project::Project;
use elec_kicad::sch::{SchematicFile, read_schematic, write_schematic};

/// The autosave directory name inside `.elec/`.
pub const AUTOSAVE_DIR: &str = "autosave";
/// The autosaved root sheet.
pub const AUTOSAVE_SHEET: &str = "autosave.kicad_sch";
/// The autosaved metadata.
pub const AUTOSAVE_TOML: &str = "autosave.toml";
/// How often the shell saves itself, in seconds.
pub const AUTOSAVE_SECS: u64 = 60;

/// A recovered autosave, and the file it was found in.
#[derive(Debug, Clone, PartialEq)]
pub struct Recovery {
    /// The autosaved root sheet's contents.
    pub file: SchematicFile,
    /// The time of the autosave, in Unix seconds.
    pub saved_at: u64,
    /// The project the autosave was written for.
    pub project: PathBuf,
}

/// The autosave directory of `project`, `<project>/.elec/autosave/`.
pub fn autosave_dir(project: &Project) -> PathBuf {
    project.sidecar_dir().join(AUTOSAVE_DIR)
}

/// Writes the root sheet's file and the save time into the project's
/// autosave directory.
///
/// The directory is created when missing; the files are replaced. A failure
/// to write is the caller's to report: the editor keeps working without an
/// autosave rather than stopping.
pub fn save(project: &Project, file: &SchematicFile, saved_at: u64) -> std::io::Result<()> {
    let dir = autosave_dir(project);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(AUTOSAVE_SHEET), write_schematic(file))?;
    std::fs::write(dir.join(AUTOSAVE_TOML), format!("saved_at = {saved_at}\n"))
}

/// The autosave of `project`, when it exists and names this project, with
/// its time.
pub fn load(project: &Project) -> Result<Option<Recovery>, LoadError> {
    let dir = autosave_dir(project);
    let Ok(sheet) = std::fs::read_to_string(dir.join(AUTOSAVE_SHEET)) else {
        return Ok(None);
    };
    let Ok(meta) = std::fs::read_to_string(dir.join(AUTOSAVE_TOML)) else {
        return Ok(None);
    };
    let saved_at = meta
        .lines()
        .find_map(|line| line.trim().strip_prefix("saved_at"))
        .and_then(|rest| {
            rest.trim()
                .trim_start_matches('=')
                .trim()
                .parse::<u64>()
                .ok()
        })
        .unwrap_or(0);
    let file = read_schematic(&sheet).map_err(LoadError::Sch)?;
    Ok(Some(Recovery {
        file,
        saved_at,
        project: project.kicad_pro.clone(),
    }))
}

/// Why an autosave could not be read.
#[derive(Debug)]
pub enum LoadError {
    /// The files could not be read.
    Io(std::io::Error),
    /// The autosaved sheet could not be read.
    Sch(elec_kicad::sch::ReadError),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "autosave could not be read: {error}"),
            Self::Sch(error) => write!(f, "autosaved sheet could not be read: {error}"),
        }
    }
}

impl std::error::Error for LoadError {}

impl From<std::io::Error> for LoadError {
    fn from(error: std::io::Error) -> Self {
        match error.kind() {
            std::io::ErrorKind::NotFound => {
                Self::Io(std::io::Error::new(error.kind(), "autosave not found"))
            }
            _ => Self::Io(error),
        }
    }
}

impl From<elec_kicad::sch::ReadError> for LoadError {
    fn from(error: elec_kicad::sch::ReadError) -> Self {
        Self::Sch(error)
    }
}

/// Whether `recovery` is newer than `saved_at`: the autosave holds work the
/// file on disk does not.
pub fn is_newer(recovery: &Recovery, saved_at: u64) -> bool {
    recovery.saved_at > saved_at
}

/// The time now, in Unix seconds.
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use elec_core::geometry::{Degrees, Millimetres, Placement, Point};
    use elec_core::schematic::{Item, Schematic, SymbolInstance};
    use elec_kicad::project as files;

    /// A temporary directory, removed when dropped.
    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch() -> Scratch {
        let dir = std::env::temp_dir().join(format!("elec-app-autosave-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn project_with(dir: &std::path::Path) -> Project {
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap()
    }

    fn one_symbol() -> SchematicFile {
        let mut file = SchematicFile {
            document: Schematic::new("test"),
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        };
        // A KiCad 10 document, as the writer requires.
        file.document.version = elec_kicad::sch::KICAD10_VERSION;
        file.document.items.push(Item::Symbol(SymbolInstance::new(
            "Device:R",
            Placement {
                position: Point {
                    x: Millimetres(0.0),
                    y: Millimetres(0.0),
                },
                rotation: Degrees(0.0),
                mirror: None,
            },
        )));
        file
    }

    #[test]
    fn a_save_writes_the_sheet_and_the_time() {
        let dir = scratch();
        let project = project_with(&dir.0);

        save(&project, &one_symbol(), 1234567890).unwrap();

        let dir = autosave_dir(&project);
        assert!(dir.join(AUTOSAVE_SHEET).is_file());
        assert_eq!(
            std::fs::read_to_string(dir.join(AUTOSAVE_TOML)).unwrap(),
            "saved_at = 1234567890\n"
        );
        let back = load(&project).unwrap().unwrap();
        assert_eq!(back.saved_at, 1234567890);
        assert_eq!(back.file.document.items.len(), 1);
    }

    #[test]
    fn a_project_without_an_autosave_has_nothing_to_recover() {
        let dir = scratch();
        let project = project_with(&dir.0);
        assert!(load(&project).unwrap().is_none());
    }

    #[test]
    fn an_autosave_newer_than_the_disk_work_is_recovered() {
        let dir = scratch();
        let project = project_with(&dir.0);
        save(&project, &one_symbol(), 500).unwrap();
        let recovery = load(&project).unwrap().unwrap();
        assert!(is_newer(&recovery, 499), "an autosave at 500 beats 499");
        assert!(!is_newer(&recovery, 500), "the same time is not newer");
        assert!(!is_newer(&recovery, 501), "an older autosave is not newer");
    }
}
