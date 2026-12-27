//! Model of a project: the KiCad files plus circuitwright's own sidecar data.
//!
//! A project is `<name>.kicad_pro` with a root `<name>.kicad_sch`, zero or
//! more `<name>-<board>.kicad_pcb` boards and a `.elec/` directory holding
//! everything that is not KiCad's (tests, simulation, AI notes, autosaves).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The `.elec` directory name next to the `.kicad_pro`.
pub const SIDECAR_DIR: &str = ".elec";

/// Name of the sidecar file that describes the project.
pub const SIDECAR_FILE: &str = "project.toml";

/// Everything one project is made of.
///
/// Paths are kept as given, absolute or relative, so a project opened from a
/// relative path stays relative.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    /// Path of `<name>.kicad_pro`.
    pub kicad_pro: PathBuf,
    /// Path of the root `<name>.kicad_sch`.
    pub root_schematic: PathBuf,
    /// The PCBs laid out for this project; empty for schematic-only work.
    pub boards: Vec<Board>,
}

/// One PCB: a `.kicad_pcb` file fed by the sheets assigned to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Board {
    /// Short name, unique in the project; also names the file.
    pub name: String,
    /// Path of `<name>-<board>.kicad_pcb`.
    pub file: PathBuf,
    /// Sheet instance paths that feed this board, `"/"` being the root sheet.
    pub sheets: Vec<String>,
}

/// Why a board cannot be added to a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddBoardError {
    /// Another board already has this name.
    DuplicateName,
    /// The name is empty, `..` or holds a path separator, so it cannot
    /// name the board's file.
    InvalidName,
}

impl Project {
    /// A project with no boards whose root schematic sits next to the
    /// `.kicad_pro` under the same name.
    pub fn new(kicad_pro: impl Into<PathBuf>) -> Self {
        let kicad_pro = kicad_pro.into();
        let root_schematic = kicad_pro.with_extension("kicad_sch");
        Self {
            kicad_pro,
            root_schematic,
            boards: Vec::new(),
        }
    }

    /// The project directory the `.kicad_pro` lies in.
    pub fn dir(&self) -> &Path {
        self.kicad_pro.parent().unwrap_or_else(|| Path::new(""))
    }

    /// The `.elec/` directory next to the `.kicad_pro`.
    pub fn sidecar_dir(&self) -> PathBuf {
        self.dir().join(SIDECAR_DIR)
    }

    /// The sidecar file holding this model, `.elec/project.toml`.
    pub fn sidecar_path(&self) -> PathBuf {
        self.sidecar_dir().join(SIDECAR_FILE)
    }

    /// Adds a board named `<project>-<name>.kicad_pcb`, fed by `sheets`.
    pub fn add_board(&mut self, name: &str, sheets: Vec<String>) -> Result<&Board, AddBoardError> {
        if self.board(name).is_some() {
            return Err(AddBoardError::DuplicateName);
        }
        if name.is_empty() || name == ".." || name.contains(['/', '\\']) {
            return Err(AddBoardError::InvalidName);
        }
        let stem = self
            .kicad_pro
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.boards.push(Board {
            name: name.to_string(),
            file: self.dir().join(format!("{stem}-{name}.kicad_pcb")),
            sheets,
        });
        Ok(self.boards.last().expect("just pushed"))
    }

    /// The board with this name, if any.
    pub fn board(&self, name: &str) -> Option<&Board> {
        self.boards.iter().find(|board| board.name == name)
    }

    /// Removes the board with this name and returns it; `None` when the
    /// project has no such board.
    pub fn remove_board(&mut self, name: &str) -> Option<Board> {
        let index = self.boards.iter().position(|board| board.name == name)?;
        Some(self.boards.remove(index))
    }

    /// Serialises the model as the sidecar file's TOML.
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        // The `.kicad_pro` path is where the file lives, not its content.
        #[derive(Serialize)]
        struct File<'a> {
            root_schematic: &'a Path,
            boards: &'a [Board],
        }
        toml::to_string(&File {
            root_schematic: &self.root_schematic,
            boards: &self.boards,
        })
    }

    /// Reads the sidecar file of the project at `kicad_pro`.
    pub fn from_toml(kicad_pro: impl Into<PathBuf>, text: &str) -> Result<Self, toml::de::Error> {
        #[derive(Deserialize)]
        struct File {
            root_schematic: PathBuf,
            #[serde(default)]
            boards: Vec<Board>,
        }
        let file: File = toml::from_str(text)?;
        Ok(Self {
            kicad_pro: kicad_pro.into(),
            root_schematic: file.root_schematic,
            boards: file.boards,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kicad_pro() -> PathBuf {
        PathBuf::from("/home/me/robot/robot.kicad_pro")
    }

    fn sample() -> Project {
        let mut project = Project::new(kicad_pro());
        project
            .add_board("main", vec!["/".to_string(), "/power/".to_string()])
            .unwrap();
        project.add_board("panel", vec!["/".to_string()]).unwrap();
        project
    }

    #[test]
    fn new_project_has_no_boards_and_derives_its_files_from_the_pro_name() {
        let project = Project::new(kicad_pro());
        assert!(project.boards.is_empty());
        assert_eq!(
            project.root_schematic,
            PathBuf::from("/home/me/robot/robot.kicad_sch")
        );
        assert_eq!(project.sidecar_dir(), PathBuf::from("/home/me/robot/.elec"));
    }

    #[test]
    fn a_project_without_a_directory_keeps_its_paths_relative() {
        let project = Project::new(PathBuf::from("robot.kicad_pro"));
        assert_eq!(project.root_schematic, PathBuf::from("robot.kicad_sch"));
        assert_eq!(project.sidecar_dir(), PathBuf::from(".elec"));
    }

    #[test]
    fn boards_name_their_file_and_the_sheets_that_feed_them() {
        let project = sample();
        assert_eq!(project.boards.len(), 2);
        let main = project.board("main").unwrap();
        assert_eq!(
            main.file,
            PathBuf::from("/home/me/robot/robot-main.kicad_pcb")
        );
        assert_eq!(main.sheets, vec!["/", "/power/"]);
        assert_eq!(
            project.board("panel").unwrap().file,
            PathBuf::from("/home/me/robot/robot-panel.kicad_pcb")
        );
        assert!(project.board("missing").is_none());
    }

    #[test]
    fn two_boards_cannot_share_a_name() {
        let mut project = Project::new(kicad_pro());
        project.add_board("main", vec![]).unwrap();
        assert_eq!(
            project.add_board("main", vec![]),
            Err(AddBoardError::DuplicateName)
        );
        assert_eq!(project.boards.len(), 1);
    }

    #[test]
    fn removing_a_board_drops_it_and_leaves_the_others() {
        let mut project = sample();
        let removed = project.remove_board("main").unwrap();
        assert_eq!(removed.name, "main");
        assert_eq!(project.boards.len(), 1);
        assert!(project.board("main").is_none());
        assert!(project.board("panel").is_some());
    }

    #[test]
    fn removing_the_last_board_leaves_a_project_without_boards() {
        let mut project = sample();
        project.remove_board("main").unwrap();
        project.remove_board("panel").unwrap();
        assert!(project.boards.is_empty());
        let back = Project::from_toml(kicad_pro(), &project.to_toml().unwrap()).unwrap();
        assert_eq!(back, project);
        assert!(back.boards.is_empty());
    }

    #[test]
    fn removing_an_unknown_board_changes_nothing() {
        let mut project = sample();
        assert_eq!(project.remove_board("missing"), None);
        assert_eq!(project, sample());
    }

    #[test]
    fn a_board_name_that_cannot_be_a_file_name_is_refused() {
        let mut project = Project::new(kicad_pro());
        for name in ["", "..", "a/b", "a\\b"] {
            assert_eq!(
                project.add_board(name, vec![]),
                Err(AddBoardError::InvalidName),
                "{name:?}"
            );
        }
        assert!(project.boards.is_empty());
    }

    #[test]
    fn the_sidecar_file_round_trips_through_toml() {
        let project = sample();
        let text = project.to_toml().unwrap();
        let back = Project::from_toml(kicad_pro(), &text).unwrap();
        assert_eq!(back, project);
    }

    #[test]
    fn a_project_with_zero_boards_round_trips_through_toml() {
        let project = Project::new(kicad_pro());
        let text = project.to_toml().unwrap();
        let back = Project::from_toml(kicad_pro(), &text).unwrap();
        assert_eq!(back, project);
        assert!(back.boards.is_empty());
    }

    #[test]
    fn the_sidecar_file_is_written_in_the_toml_table_style() {
        let text = sample().to_toml().unwrap();
        assert!(text.starts_with("root_schematic = \"/home/me/robot/robot.kicad_sch\"\n"));
        assert!(text.contains("[[boards]]\nname = \"main\"\n"));
        assert!(text.contains("sheets = [\"/\", \"/power/\"]\n"));
    }
}
