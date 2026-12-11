//! Opening the project named on the command line.

use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use elec_core::project::Project;
use elec_kicad::project::{self as files, ProjectError};

use crate::scene::Scene;

/// How the application is started.
pub const USAGE: &str = "usage: elec-agent [<dir|.kicad_pro>]
       elec-agent --screenshot <scene> --out <png> [<dir|.kicad_pro>]

Opens the KiCad project in <dir>, or named by the .kicad_pro file. With no
argument, the project in the current directory.

--screenshot renders <scene> of the project to <png> and exits, without
opening a window.";

/// The usage text, naming the scenes `--screenshot` takes.
pub fn usage() -> String {
    format!("{USAGE}\n\nScenes: {}", Scene::names())
}

/// The project the application shows.
#[derive(Debug)]
pub struct Launched {
    /// The `.kicad_pro` that was opened.
    pub kicad_pro: PathBuf,
    /// The project, read from `.elec/project.toml`.
    pub project: Project,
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
/// No argument opens the project in `cwd`; a directory the one `.kicad_pro`
/// in it; a file that `.kicad_pro` itself. A path that is neither is no
/// project.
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
    let kicad_pro = if path.is_dir() {
        files::find(&path).map_err(LoadError::Project)?
    } else if path.is_file() {
        std::path::absolute(&path).map_err(|error| LoadError::Project(ProjectError::Io(error)))?
    } else {
        return Err(LoadError::Project(ProjectError::NoProject(
            std::path::absolute(&path).unwrap_or_else(|_| path.clone()),
        )));
    };
    let project = files::open(&kicad_pro).map_err(LoadError::Project)?;
    Ok(Launched { kicad_pro, project })
}

/// Opens the one `.kicad_pro` directly inside `dir`.
fn open_in(dir: &Path) -> Result<Launched, LoadError> {
    let kicad_pro = files::find(dir).map_err(LoadError::Project)?;
    let project = files::open(&kicad_pro).map_err(LoadError::Project)?;
    Ok(Launched { kicad_pro, project })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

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

        assert_eq!(by_dir.kicad_pro, by_file.kicad_pro);
        assert_eq!(by_dir.kicad_pro, dir.join("robot.kicad_pro"));
        assert_eq!(by_dir.project, by_file.project);
        assert_eq!(by_dir.project.root_schematic, dir.join("robot.kicad_sch"));
        assert!(by_dir.project.boards.is_empty());
    }

    #[test]
    fn a_relative_path_is_taken_from_the_cwd() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let launched = load(&args(&["robot.kicad_pro"]), &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(launched.kicad_pro, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn no_argument_opens_the_project_in_the_cwd() {
        let dir = scratch();
        files::init(&dir.join("robot.kicad_pro").to_string_lossy()).unwrap();

        let launched = load(&[], &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(launched.kicad_pro, dir.join("robot.kicad_pro"));
    }

    #[test]
    fn a_missing_project_is_an_error() {
        let dir = scratch();
        let error = load(&args(&[dir.to_str().unwrap()]), cwd()).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(
            error,
            LoadError::Project(ProjectError::NoProject(_))
        ));
        assert!(error.to_string().starts_with("no .kicad_pro file in "));

        let error = load(&[], &dir).unwrap_err();
        assert!(matches!(
            error,
            LoadError::Project(ProjectError::NoProject(_))
        ));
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
        assert_eq!(launched.kicad_pro, dir.join("robot.kicad_pro"));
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
        assert_eq!(launched.kicad_pro, dir.join("robot.kicad_pro"));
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
