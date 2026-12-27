//! `elec-agent`: the keyboard-driven desktop application.
//!
//! `elec-agent [<dir|.ecl|.kicad_pro>]` opens a project; without one it
//! opens on the welcome dialog, with the latest projects.

mod app;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use elec_app::host::Host;
use elec_app::launch::{Invocation, LoadError, USAGE, launch};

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
        Invocation::Welcome => show(Host::welcome(&cwd, config())),
        Invocation::Open(launched) => show(Host::open(*launched, config())),
    }
}

/// Shows the window until the user quits.
fn show(host: Host) -> ExitCode {
    match app::run(host) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("elec-agent: {error}");
            ExitCode::from(FAILURE)
        }
    }
}

/// Where the user's configuration is.
fn config() -> PathBuf {
    let settings = elec_app::settings::Settings::default_path();
    settings.parent().map(PathBuf::from).unwrap_or_default()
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
