//! Quality-gate runner: `cargo xtask [fmt|clippy|test]`, and
//! `cargo xtask install`.

use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Gate name followed by the arguments passed to `cargo`.
const GATES: [(&str, &[&str]); 3] = [
    ("fmt", &["fmt", "--all", "--", "--check"]),
    (
        "clippy",
        &[
            "clippy",
            "--workspace",
            "--all-targets",
            "--",
            "-D",
            "warnings",
        ],
    ),
    ("test", &["test", "--workspace"]),
];

/// The programs: their crate, their name and the short one.
const PROGRAMS: [(&str, &str, &str); 2] =
    [("cw-app", "circuitwright", "cw"), ("cw-cli", "circuitwright-cli", "cw-cli")];

const USAGE: &str = "usage: cargo xtask [fmt|clippy|test|install]

With no gate name, runs fmt, clippy and test in that order and stops at the
first failure. `fmt` only checks; run `cargo fmt --all` to reformat.

`install` puts circuitwright and circuitwright-cli where cargo installs
programs, with cw and cw-cli as short names for them.";

fn main() -> ExitCode {
    ExitCode::from(run(std::env::args().skip(1)))
}

fn run(args: impl Iterator<Item = String>) -> u8 {
    let args: Vec<String> = args.collect();
    if args == ["install"] {
        return install();
    }
    let gates = match plan(&args) {
        Ok(gates) => gates,
        Err(message) => {
            eprintln!("xtask: {message}\n{USAGE}");
            return 2;
        }
    };
    for (_, cargo_args) in gates {
        println!("==> cargo {}", cargo_args.join(" "));
        if let Err(code) = status_of(&mut cargo(cargo_args)) {
            return code;
        }
    }
    0
}

fn install() -> u8 {
    let set = |name| std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from);
    let home = || set("HOME").map(|home| home.join(".cargo"));
    let root = set("CARGO_INSTALL_ROOT").or_else(|| set("CARGO_HOME")).or_else(home);
    let Some(root) = root else {
        eprintln!("xtask: there is no home directory to install to");
        return 1;
    };
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).with_file_name("");
    for (name, _, _) in PROGRAMS {
        println!("==> cargo install {name}");
        let mut command = cargo(&["install", "--locked", "--path"]);
        command.arg(crates.join(name)).arg("--root").arg(&root);
        if let Err(code) = status_of(&mut command) {
            return code;
        }
    }
    let mut code = 0;
    for (_, program, short) in PROGRAMS {
        match link(&root.join("bin"), program, short) {
            Ok(()) => println!("{short} is {program}"),
            Err(why) => {
                eprintln!("xtask: {short} is not made: {why}");
                code = 1;
            }
        }
    }
    code
}

/// Makes `short` another name for `program` in `dir`. Whatever else has that
/// name stays.
fn link(dir: &Path, program: &str, short: &str) -> Result<(), String> {
    let at = dir.join(short);
    if at.symlink_metadata().is_ok() {
        return match std::fs::read_link(&at) {
            Ok(target) if target == Path::new(program) => Ok(()),
            _ => Err(format!("{} is something else", at.display())),
        };
    }
    std::os::unix::fs::symlink(program, &at).map_err(|error| error.to_string())
}

fn cargo(args: &[&str]) -> Command {
    let mut command = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
    command.args(args);
    command
}

/// Maps the command's exit status to `Ok` on success, else the exit code to
/// propagate. A command killed by a signal has no exit code and counts as 1.
fn status_of(command: &mut Command) -> Result<(), u8> {
    let program = command.get_program().to_string_lossy().into_owned();
    match command.status() {
        Ok(status) if status.success() => Ok(()),
        Ok(status) => Err(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .unwrap_or(1)),
        Err(error) => {
            eprintln!("xtask: failed to run `{program}`: {error}");
            Err(1)
        }
    }
}

/// Resolves the command line to the gates to run, in order.
fn plan(args: &[String]) -> Result<Vec<(&'static str, &'static [&'static str])>, String> {
    match args {
        [] => Ok(GATES.to_vec()),
        [gate] => GATES
            .iter()
            .find(|(name, _)| *name == gate.as_str())
            .map(|gate| vec![*gate])
            .ok_or_else(|| format!("unknown gate `{gate}`")),
        _ => Err(format!("unexpected arguments {}", args.join(" "))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn names(gates: &[(&str, &[&str])]) -> Vec<String> {
        gates.iter().map(|(name, _)| name.to_string()).collect()
    }

    #[test]
    fn a_short_name_is_made_once_and_takes_nobodys_place() {
        let dir = std::env::temp_dir().join(format!("cw-link-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("circuitwright"), "it").unwrap();
        for _ in 0..2 {
            assert_eq!(link(&dir, "circuitwright", "cw"), Ok(()));
            assert_eq!(std::fs::read_to_string(dir.join("cw")).unwrap(), "it");
        }
        // As the program for Morse code is called on some systems.
        std::fs::write(dir.join("cw-cli"), "other").unwrap();
        assert!(link(&dir, "circuitwright-cli", "cw-cli").is_err());
        assert_eq!(std::fs::read_to_string(dir.join("cw-cli")).unwrap(), "other");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn no_arguments_runs_every_gate_in_order() {
        assert_eq!(names(&plan(&args(&[])).unwrap()), ["fmt", "clippy", "test"]);
    }

    #[test]
    fn a_gate_name_runs_only_that_gate() {
        assert_eq!(names(&plan(&args(&["clippy"])).unwrap()), ["clippy"]);
        assert_eq!(names(&plan(&args(&["fmt"])).unwrap()), ["fmt"]);
        assert_eq!(names(&plan(&args(&["test"])).unwrap()), ["test"]);
    }

    #[test]
    fn an_unknown_gate_is_rejected() {
        assert_eq!(plan(&args(&["lint"])).unwrap_err(), "unknown gate `lint`");
    }

    #[test]
    fn extra_arguments_are_rejected() {
        assert!(plan(&args(&["fmt", "--fix"])).is_err());
    }

    #[test]
    fn a_successful_command_is_ok() {
        assert_eq!(status_of(&mut Command::new("true")), Ok(()));
    }

    #[test]
    fn a_failing_command_yields_its_exit_code() {
        let mut command = Command::new("sh");
        command.args(["-c", "exit 3"]);
        assert_eq!(status_of(&mut command), Err(3));
    }

    #[test]
    fn a_command_killed_by_a_signal_fails_non_zero() {
        let mut command = Command::new("sh");
        command.args(["-c", "kill -9 $$"]);
        assert_ne!(status_of(&mut command), Ok(()));
    }

    #[test]
    fn a_missing_program_fails_non_zero() {
        assert_ne!(status_of(&mut Command::new("cw-no-such-program")), Ok(()));
    }
}
