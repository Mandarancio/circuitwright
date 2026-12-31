//! Project files on disk: creating a project, opening and saving it.
//!
//! Every path handed out is absolute, and so is every path written to the
//! sidecar, so a project opened from any directory names the same files.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use cw_core::project::{AddBoardError, Project};
use cw_core::schematic::Schematic;
use serde_json::json;

use crate::sch::{KICAD10_VERSION, SchematicFile, write_schematic};

/// The `(generator)` of schematics circuitwright writes.
pub const GENERATOR: &str = "circuitwright";

/// The `meta.version` of `.kicad_pro` files, as the KiCad 10 templates
/// installed with kicad-cli 10.0.8 write it.
const KICAD_PRO_VERSION: u8 = 3;

/// Why a project command failed.
#[derive(Debug)]
pub enum ProjectError {
    Io(io::Error),
    /// `.elec/project.toml` could not be parsed.
    InvalidSidecar(toml::de::Error),
    /// The project could not be serialised as `.elec/project.toml`.
    UnserialisableSidecar(toml::ser::Error),
    /// `init` refuses to replace an existing file.
    AlreadyExists(PathBuf),
    /// The directory holds no `.kicad_pro`.
    NoProject(PathBuf),
    /// The directory holds more than one `.kicad_pro`.
    AmbiguousProject(Vec<PathBuf>),
    /// The project has no board of that name.
    NoBoard(String),
    /// Another board already has this name.
    DuplicateBoard,
    /// The name is empty, `..` or holds a path separator.
    InvalidBoardName,
}

impl ProjectError {
    /// A short, stable identifier for scripts and the AI assistant.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io_error",
            Self::InvalidSidecar(_) | Self::UnserialisableSidecar(_) => "invalid_sidecar",
            Self::AlreadyExists(_) => "already_exists",
            Self::NoProject(_) => "no_project",
            Self::AmbiguousProject(_) => "ambiguous_project",
            Self::NoBoard(_) => "no_board",
            Self::DuplicateBoard => "duplicate_board",
            Self::InvalidBoardName => "invalid_board_name",
        }
    }
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::InvalidSidecar(error) => write!(f, "invalid .elec/project.toml: {error}"),
            Self::UnserialisableSidecar(error) => {
                write!(f, "cannot write .elec/project.toml: {error}")
            }
            Self::AlreadyExists(path) => write!(f, "{} already exists", path.display()),
            Self::NoProject(dir) => {
                write!(f, "no .kicad_pro file in {}", dir.display())
            }
            Self::AmbiguousProject(paths) => write!(
                f,
                "several .kicad_pro files: {}",
                paths
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::NoBoard(name) => write!(f, "no board named `{name}`"),
            Self::DuplicateBoard => write!(f, "a board with this name already exists"),
            Self::InvalidBoardName => write!(
                f,
                "a board name must be non-empty and free of path separators"
            ),
        }
    }
}

impl From<io::Error> for ProjectError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<toml::de::Error> for ProjectError {
    fn from(error: toml::de::Error) -> Self {
        Self::InvalidSidecar(error)
    }
}

impl From<toml::ser::Error> for ProjectError {
    fn from(error: toml::ser::Error) -> Self {
        Self::UnserialisableSidecar(error)
    }
}

impl From<AddBoardError> for ProjectError {
    fn from(error: AddBoardError) -> Self {
        match error {
            AddBoardError::DuplicateName => Self::DuplicateBoard,
            AddBoardError::InvalidName => Self::InvalidBoardName,
        }
    }
}

/// Creates the project `name` in its directory: `<name>.kicad_pro`, an
/// empty root `<name>.kicad_sch` and `.elec/project.toml`.
///
/// Missing directories are created; an existing `.kicad_pro` or root
/// schematic is never replaced.
pub fn init(name: &str) -> Result<Project, ProjectError> {
    let project = Project::new(project_file(name)?);
    for existing in [&project.kicad_pro, &project.root_schematic] {
        if existing.exists() {
            return Err(ProjectError::AlreadyExists(existing.clone()));
        }
    }
    let mut schematic = empty_schematic();
    crate::seed_symbols::embed_into(&mut schematic);
    let pro = kicad_pro_text(&project, &schematic);
    let dir = project.dir();
    if !dir.as_os_str().is_empty() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&project.kicad_pro, pro)?;
    std::fs::write(&project.root_schematic, write_schematic(&schematic))?;
    save(&project)?;
    Ok(project)
}

/// Opens the project at `kicad_pro`, reading `.elec/project.toml`.
///
/// A project without a sidecar, one KiCad created, opens with zero boards
/// and nothing is written.
pub fn open(kicad_pro: &Path) -> Result<Project, ProjectError> {
    let project = Project::new(std::path::absolute(kicad_pro)?);
    let sidecar = project.sidecar_path();
    let text = match std::fs::read_to_string(&sidecar) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(project),
        Err(error) => return Err(ProjectError::Io(error)),
    };
    Ok(Project::from_toml(project.kicad_pro, &text)?)
}

/// Writes `.elec/project.toml`, creating `.elec/` when needed.
pub fn save(project: &Project) -> Result<(), ProjectError> {
    std::fs::create_dir_all(project.sidecar_dir())?;
    std::fs::write(project.sidecar_path(), project.to_toml()?)?;
    Ok(())
}

/// The one `.kicad_pro` file directly inside `dir`.
pub fn find(dir: &Path) -> Result<PathBuf, ProjectError> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(ProjectError::NoProject(std::path::absolute(dir)?));
        }
        Err(error) => return Err(ProjectError::Io(error)),
    };
    let mut found: Vec<PathBuf> = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<PathBuf>, _>>()?
        .into_iter()
        .filter(|path| path.is_file() && path.extension().is_some_and(|ext| ext == "kicad_pro"))
        .collect();
    match found.len() {
        0 => Err(ProjectError::NoProject(std::path::absolute(dir)?)),
        1 => Ok(found.remove(0)),
        _ => {
            found.sort();
            Err(ProjectError::AmbiguousProject(found))
        }
    }
}

/// `name` with `.kicad_pro` appended unless it already ends with it, made
/// absolute.
fn project_file(name: &str) -> Result<PathBuf, ProjectError> {
    let mut path = std::path::absolute(name)?;
    if path.extension().is_none_or(|ext| ext != "kicad_pro") {
        path.as_mut_os_string().push(".kicad_pro");
    }
    Ok(path)
}

/// A root sheet of the KiCad 10 format with nothing on it.
fn empty_schematic() -> SchematicFile {
    let mut document = Schematic::new(GENERATOR);
    document.version = KICAD10_VERSION;
    SchematicFile {
        document,
        lib_symbols: Vec::new(),
        power_references: Vec::new(),
    }
}

/// The `.kicad_pro` of `project`, laid out as KiCad's own project
/// templates are, with every section it fills in itself left empty.
fn kicad_pro_text(project: &Project, schematic: &SchematicFile) -> String {
    let filename = project
        .kicad_pro
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    serde_json::to_string_pretty(&json!({
        "meta": { "filename": filename, "version": KICAD_PRO_VERSION },
        "sheets": [[schematic.document.uuid.to_string(), "Root"]],
        "board": {},
        "libraries": {},
        "text_variables": {},
    }))
    .expect("serialises to a string")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sch::{KICAD10_VERSION, read_schematic};
    use std::path::{Path, PathBuf};
    use uuid::Uuid;

    /// A scratch directory that exists and is removed when the test ends.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("cw-kicad-project-{}", Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn init_creates_the_pro_the_root_schematic_and_the_sidecar() {
        let scratch = Scratch::new();
        let project = init(scratch.path().join("robot").to_str().unwrap()).unwrap();
        let dir = scratch.path();
        assert_eq!(project.kicad_pro, dir.join("robot.kicad_pro"));
        assert_eq!(project.root_schematic, dir.join("robot.kicad_sch"));
        assert_eq!(project.sidecar_path(), dir.join(".elec/project.toml"));
        assert!(project.boards.is_empty());
        for file in ["robot.kicad_pro", "robot.kicad_sch", ".elec/project.toml"] {
            assert!(dir.join(file).is_file(), "{file}");
        }

        let schematic =
            read_schematic(&std::fs::read_to_string(dir.join("robot.kicad_sch")).unwrap()).unwrap();
        assert_eq!(schematic.document.version, KICAD10_VERSION);
        assert!(schematic.document.items.is_empty());

        let pro: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("robot.kicad_pro")).unwrap())
                .unwrap();
        assert_eq!(pro["meta"]["filename"], "robot.kicad_pro");
        assert_eq!(pro["sheets"][0][1], "Root");
        assert_eq!(pro["sheets"][0][0], schematic.document.uuid.to_string());
    }

    #[test]
    fn init_refuses_to_overwrite_an_existing_project() {
        let scratch = Scratch::new();
        std::fs::write(scratch.path().join("robot.kicad_pro"), "mine").unwrap();
        let error = init(scratch.path().join("robot").to_str().unwrap()).unwrap_err();
        assert_eq!(error.code(), "already_exists");
        assert_eq!(
            std::fs::read_to_string(scratch.path().join("robot.kicad_pro")).unwrap(),
            "mine"
        );
        assert!(!scratch.path().join("robot.kicad_sch").exists());
        assert!(!scratch.path().join(".elec").exists());
    }

    #[test]
    fn init_refuses_to_overwrite_an_existing_root_schematic() {
        let scratch = Scratch::new();
        std::fs::write(scratch.path().join("robot.kicad_sch"), "(kicad_sch)").unwrap();
        let error = init(scratch.path().join("robot").to_str().unwrap()).unwrap_err();
        assert_eq!(error.code(), "already_exists");
        assert!(!scratch.path().join("robot.kicad_pro").exists());
    }

    #[test]
    fn init_creates_missing_directories() {
        let scratch = Scratch::new();
        init(scratch.path().join("a/b/robot").to_str().unwrap()).unwrap();
        assert!(scratch.path().join("a/b/.elec/project.toml").is_file());
    }

    #[test]
    fn init_accepts_a_name_that_already_ends_in_kicad_pro() {
        let scratch = Scratch::new();
        let project = init(scratch.path().join("robot.kicad_pro").to_str().unwrap()).unwrap();
        assert_eq!(project.kicad_pro, scratch.path().join("robot.kicad_pro"));
    }

    #[test]
    fn a_project_without_a_sidecar_opens_with_zero_boards() {
        let scratch = Scratch::new();
        let pro = scratch.path().join("robot.kicad_pro");
        std::fs::write(&pro, "{}").unwrap();
        let project = open(&pro).unwrap();
        assert_eq!(project.kicad_pro, pro);
        assert_eq!(
            project.root_schematic,
            scratch.path().join("robot.kicad_sch")
        );
        assert!(project.boards.is_empty());
        assert!(!scratch.path().join(".elec").exists());
    }

    #[test]
    fn save_writes_the_sidecar_and_open_reads_it_back() {
        let scratch = Scratch::new();
        let mut project = init(scratch.path().join("robot").to_str().unwrap()).unwrap();
        project.add_board("main", vec!["/".to_string()]).unwrap();
        save(&project).unwrap();
        assert_eq!(open(&project.kicad_pro).unwrap(), project);
    }

    #[test]
    fn save_creates_the_sidecar_directory() {
        let scratch = Scratch::new();
        let pro = scratch.path().join("robot.kicad_pro");
        std::fs::write(&pro, "{}").unwrap();
        let project = open(&pro).unwrap();
        save(&project).unwrap();
        assert_eq!(open(&pro).unwrap(), project);
    }

    #[test]
    fn a_broken_sidecar_is_reported() {
        let scratch = Scratch::new();
        std::fs::create_dir_all(scratch.path().join(".elec")).unwrap();
        std::fs::write(scratch.path().join(".elec/project.toml"), "nope").unwrap();
        let error = open(&scratch.path().join("robot.kicad_pro")).unwrap_err();
        assert_eq!(error.code(), "invalid_sidecar");
    }

    #[test]
    fn find_needs_exactly_one_project_file() {
        let scratch = Scratch::new();
        let found = find(scratch.path());
        assert_eq!(found.unwrap_err().code(), "no_project");

        std::fs::write(scratch.path().join("robot.kicad_pro"), "{}").unwrap();
        std::fs::write(scratch.path().join("robot.kicad_sch"), "(kicad_sch)").unwrap();
        assert_eq!(
            find(scratch.path()).unwrap(),
            scratch.path().join("robot.kicad_pro")
        );

        std::fs::write(scratch.path().join("panel.kicad_pro"), "{}").unwrap();
        let error = find(scratch.path()).unwrap_err();
        assert_eq!(error.code(), "ambiguous_project");
        assert!(error.to_string().contains("panel.kicad_pro"));
    }

    #[test]
    fn kicad_cli_reads_an_initialised_project() {
        let scratch = Scratch::new();
        init(scratch.path().join("robot").to_str().unwrap()).unwrap();
        let out = scratch.path().join("out.net");
        let Ok(output) = cw_core::tools::command(cw_core::tools::KICAD)
            .args(["sch", "export", "netlist", "--format", "kicadsexpr", "-o"])
            .arg(&out)
            .arg(scratch.path().join("robot.kicad_sch"))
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
    }
}
