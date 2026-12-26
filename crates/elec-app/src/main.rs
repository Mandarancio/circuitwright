//! `elec-agent`: the keyboard-driven desktop application.
//!
//! `elec-agent [<dir|.kicad_pro>]` opens a project and shows the shell:
//! a canvas, a status line, a command palette on `Ctrl+K` and context help
//! on `?`, or on whatever `~/.config/elecagent/keymap.toml` binds instead.

mod app;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use elec_app::keymap::Keymap;
use elec_app::launch::{Invocation, LoadError, USAGE, launch};
use elec_app::shell::Shell;

/// Exit code when the project cannot be opened.
const FAILURE: u8 = 1;
/// Exit code when the command line does not parse.
const USAGE_EXIT: u8 = 2;

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let invocation = match launch(&args, &cwd) {
        Ok(invocation) => invocation,
        Err(error) => {
            let code = failure_code(&error);
            eprintln!("elec-agent: {error}\n{USAGE}");
            return ExitCode::from(code);
        }
    };
    match invocation {
        Invocation::Screenshot {
            scene,
            out,
            launched,
        } => {
            let Some(project) = launched.project.clone() else {
                eprintln!(
                    "elec-agent: --screenshot needs a .kicad_pro; {} is a pure .ecl project",
                    launched.root.display()
                );
                return ExitCode::from(FAILURE);
            };
            match elec_app::render::screenshot(&mut scene.open(project), &out) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("elec-agent: {error}");
                    ExitCode::from(FAILURE)
                }
            }
        }
        Invocation::Open(launched) => opened(*launched),
    }
}

/// The canvas shell for a launch, when there is one: a pure `.ecl`
/// project has no KiCad schematic to draw.
fn shell_for(launched: &elec_app::launch::Launched) -> Option<elec_app::shell::Shell> {
    launched.project.clone().map(Shell::new)
}

/// Shows the opened project in a window.
fn opened(launched: elec_app::launch::Launched) -> ExitCode {
    let title = launched
        .root
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "elecagent".to_string());
    let shell = shell_for(&launched).map(|shell| shell.with_keymap(keymap()));
    let settings = elec_app::settings::Settings::load().unwrap_or_else(|error| {
        eprintln!("elec-agent: {error}; using the default settings");
        elec_app::settings::Settings::default()
    });
    let root = launched.root.parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    let files = elec_app::layout::Files::of(&root);
    let mut workbench = elec_app::workbench::Workbench::open(root);
    // The file named, not only the project it is in.
    if launched.root.extension().is_some_and(|extension| extension == "ecl") {
        workbench.open_path(launched.root.clone());
    }
    let desk = elec_app::desk::Desk::new(workbench, shell, files, settings.ngspice_path);
    match app::run(&format!("{title} — elecagent"), desk) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("elec-agent: {error}");
            ExitCode::from(FAILURE)
        }
    }
}

/// The keymap file, or the built-in keys when the file is missing or bad.
///
/// A bad file is reported on stderr and the application keeps starting, so
/// a typo in the keymap never locks the user out.
fn keymap() -> Keymap {
    Keymap::load().unwrap_or_else(|error| {
        eprintln!("elec-agent: {error}; using the default keys");
        Keymap::default()
    })
}

/// A malformed command line exits 2; a project that cannot be opened, 1.
fn failure_code(error: &LoadError) -> u8 {
    match error {
        LoadError::Usage(_) => USAGE_EXIT,
        LoadError::Project(_) => FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use elec_kicad::project::ProjectError;

    #[test]
    fn a_bad_command_line_is_a_usage_error_and_a_bad_project_a_failure() {
        assert_eq!(failure_code(&LoadError::Usage("x".into())), USAGE_EXIT);
        assert_eq!(
            failure_code(&LoadError::Project(ProjectError::NoProject("x".into()))),
            FAILURE
        );
    }
}
