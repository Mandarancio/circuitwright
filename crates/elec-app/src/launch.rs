//! Opening the project named on the command line.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use elec_core::project::Project;
use elec_kicad::project::{self as files, ProjectError};

use crate::scene::Scene;

/// How the application is started.
pub const USAGE: &str = "usage: elec-agent [<dir|.ecl|.kicad_pro>]
       elec-agent --screenshot <scene> --out <png> [<dir|.ecl|.kicad_pro>]

Opens the elec project in <dir>, or the .ecl / .kicad_pro file named.
With no argument, a welcome dialog with the latest projects. A directory
named with no project in it gets a starter `main.ecl`. A pure .ecl project
needs no .kicad_pro; KiCad files are read and exported when present.

--screenshot renders <scene> of the project to <png> and exits, without
opening a window.";

/// The usage text, naming the scenes `--screenshot` takes.
pub fn usage() -> String {
    format!("{USAGE}\n\nScenes: {}", Scene::names())
}

/// The project the application shows.
#[derive(Debug)]
pub struct Launched {
    /// The root file that was opened: a `.ecl`, a `.kicad_pro`, or a
    /// directory that holds one.
    pub root: PathBuf,
    /// The KiCad project, when a `.kicad_pro` exists; `None` for a pure
    /// `.ecl` project.
    pub project: Option<Project>,
}

/// Why the application could not start.
#[derive(Debug)]
pub enum LoadError {
    /// The command line names more than one project.
    Usage(String),
    /// The project could not be found or read.
    Project(ProjectError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(message) => write!(f, "{message}"),
            Self::Project(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for LoadError {}

/// What the application was asked to do.
#[derive(Debug)]
pub enum Invocation {
    /// Open the window without a project, on the welcome dialog.
    Welcome,
    /// Open the project in a window.
    Open(Box<Launched>),
    /// Render `scene` of the project to the PNG file `out`, without a window.
    Screenshot {
        scene: Scene,
        out: PathBuf,
        launched: Box<Launched>,
    },
}

/// Reads the command line `args`, relative to `cwd`: the project to open, and
/// whether to show it in a window or to render one of its scenes to a file.
pub fn launch(args: &[OsString], cwd: &Path) -> Result<Invocation, LoadError> {
    let mut scene: Option<Option<String>> = None;
    let mut out: Option<Option<OsString>> = None;
    let mut rest: Vec<OsString> = Vec::new();
    let mut flags = args.iter().peekable();
    while let Some(arg) = flags.next() {
        match arg.to_str() {
            Some("--screenshot") => {
                scene = Some(flags.next().map(|s| s.to_string_lossy().into_owned()))
            }
            Some("--out") => out = Some(flags.next().cloned()),
            _ => rest.push(arg.clone()),
        }
    }
    match (scene, out) {
        (None, None) if rest.is_empty() => Ok(Invocation::Welcome),
        (None, None) => load(&rest, cwd).map(|launched| Invocation::Open(Box::new(launched))),
        (Some(scene), Some(out)) => {
            let scene =
                scene.ok_or_else(|| LoadError::Usage("--screenshot needs a scene".into()))?;
            let out = out.ok_or_else(|| LoadError::Usage("--out needs a file".into()))?;
            let scene =
                Scene::from_name(&scene).map_err(|error| LoadError::Usage(error.to_string()))?;
            let launched = load(&rest, cwd)?;
            let out = Path::new(&out);
            let out = if out.is_absolute() {
                out.to_path_buf()
            } else {
                cwd.join(out)
            };
            Ok(Invocation::Screenshot {
                scene,
                out,
                launched: Box::new(launched),
            })
        }
        _ => Err(LoadError::Usage(
            "--screenshot and --out go together".into(),
        )),
    }
}

/// Opens the project the command line `args` names, relative to `cwd`.
///
/// No argument opens the project in `cwd`; a directory the `.ecl` or
/// `.kicad_pro` in it; a file itself. A pure `.ecl` project needs no
/// `.kicad_pro`. A path that is neither is no project.
pub fn load(args: &[OsString], cwd: &Path) -> Result<Launched, LoadError> {
    let [arg] = args else {
        if args.is_empty() {
            return open_in(cwd);
        }
        return Err(LoadError::Usage(format!(
            "unexpected arguments {}",
            args.iter()
                .map(|arg| arg.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ")
        )));
    };
    let path = Path::new(arg);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    open(path)
}

/// Opens a `.ecl` or `.kicad_pro` file, or a directory holding one.
///
/// A directory is resolved by preferring a `.kicad_pro` (KiCad interop)
/// and falling back to the first `.ecl` file found recursively.
fn open(path: PathBuf) -> Result<Launched, LoadError> {
    if path.is_dir() {
        return open_in(&path);
    }
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    match ext {
        "ecl" | "kicad_pro" => {
            let root = std::path::absolute(&path)
                .map_err(|error| LoadError::Project(ProjectError::Io(error)))?;
            let project = if ext == "kicad_pro" {
                Some(files::open(&root).map_err(LoadError::Project)?)
            } else {
                // Pure .ecl: no KiCad project.
                None
            };
            Ok(Launched { root, project })
        }
        _ => Err(LoadError::Project(ProjectError::NoProject(path))),
    }
}

/// Opens the project inside `dir`: a `.kicad_pro` if present, otherwise
/// the first `.ecl` file found recursively. A directory with no project
/// gets a starter `main.ecl` written into it and opens that.
fn open_in(dir: &Path) -> Result<Launched, LoadError> {
    if let Some(launched) = find_in(dir)? {
        return Ok(launched);
    }
    // No project yet: create a starter file so the app opens instead of
    // erroring. A write failure is a real error, reported as such.
    let root = std::path::absolute(dir).unwrap_or_else(|_| dir.to_path_buf());
    let starter = root.join("main.ecl");
    std::fs::write(&starter, STARTER_ECL).map_err(|error| {
        LoadError::Project(ProjectError::Io(error))
    })?;
    Ok(Launched { root: starter, project: None })
}

/// The project in `dir`, if there is one.
fn find_in(dir: &Path) -> Result<Option<Launched>, LoadError> {
    // Prefer .kicad_pro for full KiCad interop.
    if let Ok(kicad_pro) = files::find(dir) {
        let project = files::open(&kicad_pro).map_err(LoadError::Project)?;
        return Ok(Some(Launched { root: kicad_pro, project: Some(project) }));
    }
    // Fall back to .ecl files.
    Ok(find_ecl(dir).map(|root| Launched { root, project: None }))
}

/// Opens the project of a file or in a folder, and writes nothing where
/// there is none. The error is for people.
pub fn existing(path: &Path) -> Result<Launched, String> {
    if !path.exists() {
        return Err(format!("{} is not there any more", path.display()));
    }
    if !path.is_dir() {
        return open(path.to_path_buf()).map_err(|error| error.to_string());
    }
    let none = || format!("There is no project in {}: create a new one instead", path.display());
    find_in(path).map_err(|error| error.to_string())?.ok_or_else(none)
}

/// Makes a folder `name` in `parent` with a starter project. One that has
/// something in it already is left alone.
pub fn create(parent: &Path, name: &str) -> Result<Launched, String> {
    let folder = parent.join(name);
    let failed = |error: std::io::Error| format!("Cannot create {}: {error}", folder.display());
    std::fs::create_dir_all(&folder).map_err(failed)?;
    if std::fs::read_dir(&folder).map_err(failed)?.next().is_some() {
        return Err(format!("There is something in {} already", folder.display()));
    }
    let root = folder.join("main.ecl");
    std::fs::write(&root, STARTER_ECL).map_err(failed)?;
    Ok(Launched { root, project: None })
}

/// The file of the project right in `dir`, without a look into its folders.
pub fn project_file(dir: &Path) -> Option<PathBuf> {
    files::find(dir).ok().or_else(|| find_ecl_within(dir, 1))
}

/// How deep in a folder a project is looked for, so that a folder with half
/// the disk in it does not take forever.
const DEPTH: usize = 4;

/// The starter project written into an empty directory.
pub const STARTER_ECL: &str = "\
# A voltage divider. Change a line, and every view follows.

VCC = 5V
R1 = 10k
R2 = 20k
C1 = 100nF

VCC -- R1 -- out -- (R2, C1) -- GND

simulate {
    op
    ac 1Hz to 1MHz
}

test \"divider\" {
    voltage out = 3.33V +- 1%
}

board {
    place R1 at 10, 10
    place R2 at 20, 10
    place C1 at 30, 10
    route all 0.3mm
}
";

/// The `.ecl` file a project in `dir` begins with: its `main.ecl`, or else
/// the first by name, those outside of folders before those in them.
pub(crate) fn find_ecl(dir: &Path) -> Option<PathBuf> {
    find_ecl_within(dir, DEPTH)
}

fn find_ecl_within(dir: &Path, depth: usize) -> Option<PathBuf> {
    let main = dir.join("main.ecl");
    if main.is_file() {
        return Some(main);
    }
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..depth {
        let mut paths: Vec<PathBuf> = level
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
            .collect();
        paths.sort();
        let ecl = |path: &&PathBuf| path.is_file() && path.extension().is_some_and(|e| e == "ecl");
        if let Some(found) = paths.iter().find(ecl) {
            return Some(found.clone());
        }
        // Not what tools keep for themselves: `.git`, `.elec`.
        let hidden = |path: &Path| {
            path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
        };
        paths.retain(|path| path.is_dir() && !hidden(path));
        level = paths;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn a_project_begins_with_its_main_file() {
        let dir = scratch();
        std::fs::create_dir_all(dir.join("a")).unwrap();
        for name in ["a/a.ecl", "z.ecl", "b.ecl"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(find_ecl(&dir), Some(dir.join("b.ecl")));
        std::fs::write(dir.join("main.ecl"), "").unwrap();
        assert_eq!(find_ecl(&dir), Some(dir.join("main.ecl")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_starter_is_a_circuit_without_problems() {
        let (document, problems, _) = elec_lang::parse(STARTER_ECL);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = elec_doc::lower(&document).expect("lowers");
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        let board = lowered.board.expect("a board");
        assert!(elec_pcb::run_drc(&board, 0.1, 0.15).iter().all(|c| c.violations.is_empty()));
    }

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("elec-app-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn cwd() -> &'static Path {
        Path::new("/home/me")
    }

    #[test]
    fn a_project_opens_from_its_directory_or_its_file() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let by_dir = load(&args(&[dir.to_str().unwrap()]), cwd()).unwrap();
        let by_file = load(
            &args(&[dir.join("robot.kicad_pro").to_str().unwrap()]),
            cwd(),
        )
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(by_dir.root, by_file.root);
        assert_eq!(by_dir.root, dir.join("robot.kicad_pro"));
        assert_eq!(by_dir.project, by_file.project);
        let project = by_dir.project.as_ref().unwrap();
        assert_eq!(project.root_schematic, dir.join("robot.kicad_sch"));
        assert!(project.boards.is_empty());
    }

    #[test]
    fn a_pure_ecl_project_needs_no_kicad_pro() {
        let dir = scratch();
        std::fs::write(dir.join("circuit.ecl"), "R1 = res \"10k\"\n").unwrap();

        let by_file = load(&args(&[dir.join("circuit.ecl").to_str().unwrap()]), cwd()).unwrap();
        let by_dir = load(&args(&[dir.to_str().unwrap()]), cwd()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert!(by_file.project.is_none(), "no KiCad project for a .ecl file");
        assert_eq!(by_file.root, dir.join("circuit.ecl"));
        assert!(by_dir.project.is_none(), "a bare .ecl dir is pure too");
        assert_eq!(by_dir.root, dir.join("circuit.ecl"));
    }

    #[test]
    fn a_relative_path_is_taken_from_the_cwd() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let launched = load(&args(&["robot.kicad_pro"]), &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(launched.root, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn no_argument_opens_the_project_in_the_cwd() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let launched = load(&[], &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(launched.root, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn without_a_project_named_the_welcome_dialog_is_opened() {
        let dir = scratch();
        assert!(matches!(launch(&[], &dir), Ok(Invocation::Welcome)));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "nothing is written");
        let named = launch(&args(&["."]), &dir);
        assert!(matches!(named, Ok(Invocation::Open(_))));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_new_project_never_goes_over_something() {
        let dir = scratch();
        let made = create(&dir.join("deep"), "new").unwrap();
        assert_eq!(made.root, dir.join("deep/new/main.ecl"));
        std::fs::write(&made.root, "mine").unwrap();
        assert!(create(&dir.join("deep"), "new").is_err());
        assert_eq!(std::fs::read_to_string(&made.root).unwrap(), "mine");
        assert_eq!(project_file(&dir), None, "not right in it");
        assert_eq!(existing(&dir).unwrap().root, made.root);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_project_file_is_an_error() {
        let dir = scratch();
        let error = load(&args(&[dir.join("robot.txt").to_str().unwrap()]), cwd()).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(
            error,
            LoadError::Project(ProjectError::NoProject(_))
        ));
        assert!(error.to_string().starts_with("no .kicad_pro file in "));
    }

    #[test]
    fn an_empty_directory_gets_a_starter_project() {
        let dir = scratch();
        let launched = load(&[], &dir).unwrap();
        assert!(launched.project.is_none(), "a starter is pure .ecl");
        assert_eq!(launched.root, dir.join("main.ecl"));
        let text = std::fs::read_to_string(&launched.root).unwrap();
        assert_eq!(text, STARTER_ECL);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn more_than_one_argument_is_a_usage_error() {
        let error = load(&args(&["a", "b"]), cwd()).unwrap_err();
        assert!(matches!(error, LoadError::Usage(_)));
        assert!(error.to_string().contains("unexpected arguments a b"));
    }

    #[test]
    fn the_screenshot_flag_names_a_scene_and_its_file() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();
        let kicad_pro = dir.join("robot.kicad_pro").to_str().unwrap().to_owned();

        let invocation = launch(
            &args(&[
                "--screenshot",
                "palette-query",
                "--out",
                "shot.png",
                &kicad_pro,
            ]),
            &dir,
        )
        .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        let Invocation::Screenshot {
            scene,
            out,
            launched,
        } = invocation
        else {
            panic!("not a screenshot: {invocation:?}");
        };
        assert_eq!(scene, Scene::PaletteQuery);
        assert_eq!(out, dir.join("shot.png"));
        assert_eq!(launched.root, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn the_screenshot_flags_may_follow_the_project_and_the_cwd_opens_it() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let invocation = launch(
            &args(&[
                "robot.kicad_pro",
                "--out",
                "n.png",
                "--screenshot",
                "normal",
            ]),
            &dir,
        )
        .unwrap();
        let Invocation::Screenshot {
            scene,
            out,
            launched,
        } = invocation
        else {
            panic!("not a screenshot: {invocation:?}");
        };
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(scene, Scene::Normal);
        assert_eq!(out, dir.join("n.png"));
        assert_eq!(launched.root, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn an_unknown_scene_is_a_usage_error_listing_the_scenes() {
        let error =
            launch(&args(&["--screenshot", "nope", "--out", "shot.png"]), cwd()).unwrap_err();
        assert!(matches!(error, LoadError::Usage(_)));
        let text = error.to_string();
        assert!(text.contains("nope"), "{text}");
        for scene in Scene::ALL {
            assert!(text.contains(scene.name()), "{text}");
        }
    }

    #[test]
    fn a_screenshot_flag_needs_its_partner_and_its_value() {
        for (list, missing) in [
            (vec!["--screenshot", "normal"], "--out"),
            (vec!["--out", "shot.png"], "--screenshot"),
            (vec!["--screenshot", "normal", "--out"], "--out"),
            (vec!["--out", "shot.png", "--screenshot"], "--screenshot"),
        ] {
            let error = launch(&args(&list), cwd()).unwrap_err();
            assert!(matches!(error, LoadError::Usage(_)), "{list:?}");
            assert!(error.to_string().contains(missing), "{list:?}: {error}");
        }
    }
}
