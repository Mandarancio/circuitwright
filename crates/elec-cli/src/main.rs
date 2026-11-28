//! `elec`: headless command-line interface.

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(run(std::env::args().skip(1)))
}

/// Subcommands arrive with the project-commands story; until then refuse.
fn run(_args: impl Iterator<Item = String>) -> u8 {
    eprintln!("elec: no subcommands are implemented yet");
    2
}

#[test]
fn without_arguments_it_exits_non_zero() {
    assert_ne!(run(std::iter::empty()), 0);
}
