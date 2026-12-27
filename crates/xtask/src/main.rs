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
programs, with cw and cw-cli as short names for them. On Linux it also adds the\napplication to the menu, with its icon and the type of .ecl files.";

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
    if cfg!(target_os = "linux") {
        let data = set("XDG_DATA_HOME").or_else(|| set("HOME").map(|home| home.join(".local/share")));
        let assets = crates.with_file_name("assets/desktop");
        let done = data.ok_or("there is no home directory".to_string());
        match done.and_then(|data| add_to_menu(&assets, &data, &root.join("bin/circuitwright"))) {
            Ok(()) => println!("Circuitwright is in the menu"),
            Err(why) => {
                eprintln!("xtask: the menu entry is not made: {why}");
                code = 1;
            }
        }
    }
    code
}

/// Puts the desktop entry for `program`, its icon and the type of its files
/// into the user's folder `data`.
fn add_to_menu(assets: &Path, data: &Path, program: &Path) -> Result<(), String> {
    let read = |name: &str| {
        let from = assets.join(name);
        std::fs::read(&from).map_err(|error| format!("{}: {error}", from.display()))
    };
    let write = |to: &str, content: &[u8]| {
        let to = data.join(to);
        std::fs::create_dir_all(to.parent().unwrap_or(data))
            .and_then(|()| std::fs::write(&to, content))
            .map_err(|error| format!("{}: {error}", to.display()))
    };
    // By its full path: a menu does not always know cargo's folder.
    let entry = String::from_utf8_lossy(&read("circuitwright.desktop")?)
        .replace("Exec=circuitwright ", &format!("Exec={} ", quoted(program)));
    write("applications/circuitwright.desktop", entry.as_bytes())?;
    write("icons/hicolor/scalable/apps/circuitwright.svg", &read("circuitwright.svg")?)?;
    write("icons/hicolor/256x256/apps/circuitwright.png", &read("circuitwright.png")?)?;
    write("mime/packages/circuitwright.xml", &read("circuitwright.xml")?)?;
    // Desktops without these find the files all the same, only later.
    let tools: [(&str, &[&str], &str); 3] = [
        ("update-mime-database", &[], "mime"),
        ("update-desktop-database", &["-q"], "applications"),
        ("gtk-update-icon-cache", &["-q", "-t", "-f"], "icons/hicolor"),
    ];
    for (tool, args, folder) in tools {
        // A new cache of icons would hide those that others add without it.
        if folder.starts_with("icons") && !data.join(folder).join("icon-theme.cache").exists() {
            continue;
        }
        let _ = Command::new(tool).args(args).arg(data.join(folder)).status();
    }
    Ok(())
}

/// A path as the `Exec` line of a desktop entry has it.
fn quoted(path: &Path) -> String {
    let mut text = String::from("\"");
    for letter in path.to_string_lossy().chars() {
        match letter {
            // Undone twice: for the string, then for the quotes.
            '\\' => text += r"\\\\",
            '"' | '`' | '$' => text += &format!(r"\\{letter}"),
            '%' => text += "%%",
            other => text.push(other),
        }
    }
    text + "\""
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
    fn the_menu_entry_starts_the_installed_program() {
        let data = std::env::temp_dir().join(format!("cw-menu-{}", std::process::id()));
        let assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/desktop");
        add_to_menu(&assets, &data, Path::new("/home/a b/$x/circuitwright")).unwrap();
        let entry = std::fs::read_to_string(data.join("applications/circuitwright.desktop")).unwrap();
        assert!(entry.contains("\nExec=\"/home/a b/\\\\$x/circuitwright\" %f\n"), "{entry}");
        assert!(data.join("icons/hicolor/scalable/apps/circuitwright.svg").exists());
        std::fs::remove_dir_all(&data).unwrap();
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
