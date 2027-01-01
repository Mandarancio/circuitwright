//! `circuitwright`: the keyboard-driven desktop application.
//!
//! `circuitwright [<dir|.ecl|.kicad_pro>]` opens a project; without one it
//! opens on the welcome dialog, with the latest projects.

mod app;

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;

use cw_app::host::Host;
use cw_app::launch::{Invocation, LoadError, USAGE, launch};

/// Exit code when the project cannot be opened.
const FAILURE: u8 = 1;
/// Exit code when the command line does not parse.
const USAGE_EXIT: u8 = 2;

fn main() -> ExitCode {
    if cw_build::worker::is_worker() {
        return cw_build::worker::work();
    }
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let invocation = match launch(&args, &cwd) {
        Ok(invocation) => invocation,
        Err(error) => {
            let code = failure_code(&error);
            eprintln!("circuitwright: {error}\n{USAGE}");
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
                    "circuitwright: --screenshot needs a .kicad_pro; {} is a pure .ecl project",
                    launched.root.display()
                );
                return ExitCode::from(FAILURE);
            };
            match cw_app::render::screenshot(&mut scene.open(project), &out) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("circuitwright: {error}");
                    ExitCode::from(FAILURE)
                }
            }
        }
        Invocation::Welcome => show(Host::welcome(&cwd, config()).with_servers()),
        Invocation::Open(launched) => show(Host::open(*launched, config()).with_servers()),
    }
}

/// Shows the window until the user quits.
fn show(host: Host) -> ExitCode {
    match app::run(host) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("circuitwright: {error}");
            ExitCode::from(FAILURE)
        }
    }
}

/// Where the user's configuration is.
fn config() -> PathBuf {
    let settings = cw_app::settings::Settings::default_path();
    let dir = settings.parent().map(PathBuf::from).unwrap_or_default();
    if let Err(error) = cw_app::settings::take_along(&dir) {
        eprintln!("circuitwright: the former settings are not taken along: {error}");
    }
    dir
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
    use cw_kicad::project::ProjectError;

    #[test]
    fn a_bad_command_line_is_a_usage_error_and_a_bad_project_a_failure() {
        assert_eq!(failure_code(&LoadError::Usage("x".into())), USAGE_EXIT);
        assert_eq!(
            failure_code(&LoadError::Project(ProjectError::NoProject("x".into()))),
            FAILURE
        );
    }
}
