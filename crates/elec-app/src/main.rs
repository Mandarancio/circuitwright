//! `elec-agent`: keyboard-driven desktop application.

use std::process::ExitCode;

fn main() -> ExitCode {
    ExitCode::from(run(std::env::args().skip(1)))
}

/// The application shell arrives with its own story; until then refuse.
fn run(_args: impl Iterator<Item = String>) -> u8 {
    eprintln!("elec-agent: the application shell is not implemented yet");
    2
}

#[test]
fn without_arguments_it_exits_non_zero() {
    assert_ne!(run(std::iter::empty()), 0);
}
