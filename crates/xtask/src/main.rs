//! Quality-gate runner: `cargo xtask [fmt|clippy|test]`.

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

const USAGE: &str = "usage: cargo xtask [fmt|clippy|test]

With no gate name, runs fmt, clippy and test in that order and stops at the
first failure. `fmt` only checks; run `cargo fmt --all` to reformat.";

fn main() -> ExitCode {
    ExitCode::from(run(std::env::args().skip(1)))
}

fn run(args: impl Iterator<Item = String>) -> u8 {
    let args: Vec<String> = args.collect();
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
        assert_ne!(status_of(&mut Command::new("elec-no-such-program")), Ok(()));
    }
}
