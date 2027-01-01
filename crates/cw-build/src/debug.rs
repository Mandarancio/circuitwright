//! What a debugger needs to look into a program that runs on the circuit: how
//! GDB is called, and the launch file for VS Code. The server is that of
//! `cw_cosim::gdb`, which the live run has (`live.rs`).

use std::path::{Path, PathBuf};

use cw_cosim::Family;
use serde_json::{Value, json};

/// The port of the first chip, as other servers for GDB have it. The next ones
/// have those after it.
pub const PORT: u16 = 3333;

/// The GDBs that know these chips, the best first.
fn debuggers(is_avr: bool) -> [&'static str; 3] {
    if is_avr { ["avr-gdb", "gdb-multiarch", "gdb"] } else { ["arm-none-eabi-gdb", "gdb-multiarch", "gdb"] }
}

/// The one that is there, or else the usual one.
pub fn debugger(program: &Path) -> String {
    let is_avr = cw_cosim::Image::read(program).is_ok_and(|image| image.family == Family::Avr);
    let paths: Vec<PathBuf> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    let is_there = |name: &&str| paths.iter().any(|path| path.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)).is_file());
    let all = debuggers(is_avr);
    all.into_iter().find(is_there).unwrap_or(all[0]).into()
}

/// The line that starts GDB on a program, for a terminal.
pub fn line(program: &Path, address: &str) -> String {
    format!("{} \"{}\" -ex \"target remote {address}\"", debugger(program), program.display())
}

/// A chip to look into, its program and the address of its server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub chip: String,
    pub program: PathBuf,
    pub address: String,
}

/// Writes how to debug these chips into the project's `.vscode/launch.json`,
/// for VS Code's C/C++ extension. What else is in the file stays.
pub fn launch(root: &Path, targets: &[Target]) -> Result<PathBuf, String> {
    let file = root.join(".vscode").join("launch.json");
    let mut all = match std::fs::read_to_string(&file) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .ok()
            .filter(|all| all.is_object() && all.get("configurations").is_none_or(Value::is_array))
            // VS Code allows remarks in it, which would be lost.
            .ok_or_else(|| format!("{} has remarks or errors in it, so it is left as it is", file.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => json!({ "version": "0.2.0" }),
        Err(error) => return Err(format!("{}: {error}", file.display())),
    };
    let name = |target: &Target| format!("Circuitwright: {}", target.chip);
    let mut kept: Vec<Value> = all["configurations"].as_array().cloned().unwrap_or_default();
    kept.retain(|one| !targets.iter().any(|target| one["name"] == name(target).as_str()));
    kept.extend(targets.iter().map(|target| {
        let inside = target.program.strip_prefix(root).ok().and_then(Path::to_str);
        let program = inside.map_or(target.program.display().to_string(), |inside| format!("${{workspaceFolder}}/{}", inside.replace('\\', "/")));
        json!({
            "name": name(target),
            "type": "cppdbg",
            "request": "launch",
            "program": program,
            "cwd": "${workspaceFolder}",
            "MIMode": "gdb",
            "miDebuggerPath": debugger(&target.program),
            "miDebuggerServerAddress": target.address,
            "stopAtConnect": true,
        })
    }));
    all["configurations"] = Value::Array(kept);
    let text = serde_json::to_string_pretty(&all).map_err(|error| error.to_string())? + "\n";
    let written = std::fs::create_dir_all(root.join(".vscode")).and_then(|()| std::fs::write(&file, text));
    written.map_err(|error| format!("{}: {error}", file.display()))?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_launch_file_keeps_what_is_in_it() {
        let root = std::env::temp_dir().join(format!("cw-launch-{}", uuid::Uuid::new_v4()));
        let target = |address: &str| Target { chip: "U1".into(), program: root.join("build/app.elf"), address: address.into() };
        let file = launch(&root, &[target("127.0.0.1:3333")]).unwrap();
        let mut all: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(all["configurations"][0]["program"], "${workspaceFolder}/build/app.elf");
        all["configurations"].as_array_mut().unwrap().insert(0, json!({ "name": "Mine" }));
        std::fs::write(&file, all.to_string()).unwrap();
        launch(&root, &[target("127.0.0.1:3334")]).unwrap();
        let all: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(all["configurations"].as_array().unwrap().len(), 2);
        assert_eq!(all["configurations"][0]["name"], "Mine");
        assert_eq!(all["configurations"][1]["miDebuggerServerAddress"], "127.0.0.1:3334");
        std::fs::write(&file, "{ // mine\n}").unwrap();
        assert!(launch(&root, &[target("127.0.0.1:3333")]).unwrap_err().contains("left as it is"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
