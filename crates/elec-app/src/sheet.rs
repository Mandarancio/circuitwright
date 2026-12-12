//! The sheet the canvas shows: the project's root schematic, read from its
//! file with the library symbols embedded in it.

use std::io;

use elec_core::project::Project;
use elec_core::schematic::Schematic;
use elec_kicad::sch::{KICAD10_VERSION, SchematicFile, read_schematic};

/// The root sheet of a project as its file holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// The file's contents: the items and the library symbols they draw with.
    pub file: SchematicFile,
    /// Why the file could not be read, when it could not; the sheet is then
    /// empty, and nothing is written over the file until the user saves.
    pub error: Option<String>,
}

impl Sheet {
    /// The root schematic of `project`. A project without a root schematic
    /// file shows an empty sheet, as one being started does.
    pub fn load(project: &Project) -> Self {
        let text = match std::fs::read_to_string(&project.root_schematic) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Self::empty(),
            Err(error) => return Self::failed(error.to_string()),
        };
        match read_schematic(&text) {
            Ok(mut file) => {
                elec_kicad::seed_symbols::embed_into(&mut file);
                Self { file, error: None }
            }
            Err(error) => Self::failed(error.to_string()),
        }
    }

    /// An empty sheet in the KiCad 10 format, with the seeded device symbols
    /// embedded so a placed part draws its body from the first placement.
    pub fn empty() -> Self {
        let mut document = Schematic::new(elec_kicad::project::GENERATOR);
        document.version = KICAD10_VERSION;
        let mut file = SchematicFile {
            document,
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        };
        elec_kicad::seed_symbols::embed_into(&mut file);
        Self { file, error: None }
    }

    fn failed(error: String) -> Self {
        Self {
            error: Some(error),
            ..Self::empty()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("elec-app-sheet-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The `divider.kicad_sch` fixture of `elec-kicad`, saved by KiCad 10.
    fn divider() -> String {
        std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../elec-kicad/fixtures/kicad-10/divider.kicad_sch"
        ))
        .unwrap()
    }

    #[test]
    fn a_project_without_a_root_schematic_shows_an_empty_sheet() {
        let sheet = Sheet::load(&Project::new("/home/me/robot/robot.kicad_pro"));
        assert_eq!(sheet.error, None);
        assert!(!sheet.file.lib_symbols.is_empty());
        assert!(sheet.file.document.items.is_empty());
        assert_eq!(sheet.file.document.version, KICAD10_VERSION);
        assert_eq!(sheet.file.document.generator, "elecagent");
    }

    #[test]
    fn the_root_schematic_is_read_with_its_library_symbols() {
        let dir = scratch();
        std::fs::write(dir.join("robot.kicad_sch"), divider()).unwrap();
        let sheet = Sheet::load(&Project::new(dir.join("robot.kicad_pro")));
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(sheet.error, None);
        // The seeded devices are embedded alongside the file's own symbols.
        assert!(
            sheet
                .file
                .lib_symbols
                .iter()
                .any(|s| s.lib_id == "Device:R")
        );
        assert!(
            sheet
                .file
                .lib_symbols
                .iter()
                .any(|s| s.lib_id == "elec-seed:R")
        );
        assert_eq!(sheet.file.document.items.len(), 8);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_empty_sheet_with_the_reason() {
        let dir = scratch();
        std::fs::write(dir.join("robot.kicad_sch"), "(kicad_sch (version 7)").unwrap();
        let sheet = Sheet::load(&Project::new(dir.join("robot.kicad_pro")));
        let error = sheet.error.clone().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(error.contains("unclosed list"), "{error}");
        assert!(sheet.file.document.items.is_empty());

        // a directory where the file should be
        let dir = scratch();
        std::fs::create_dir(dir.join("robot.kicad_sch")).unwrap();
        let sheet = Sheet::load(&Project::new(dir.join("robot.kicad_pro")));
        let error = sheet.error.clone().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!error.is_empty());

        // a file of another format version
        let dir = scratch();
        std::fs::write(
            dir.join("robot.kicad_sch"),
            "(kicad_sch (version 20250114))",
        )
        .unwrap();
        let sheet = Sheet::load(&Project::new(dir.join("robot.kicad_pro")));
        let error = sheet.error.clone().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(error.contains("20250114"), "{error}");
    }
}
