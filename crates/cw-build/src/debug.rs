//! What a debugger needs to look into a program that runs on the circuit: how
//! GDB is called, and the launch file for VS Code. The server is that of
//! `cw_cosim::gdb`, which the live run has (`live.rs`).

use std::path::{Path, PathBuf};

use cw_core::tools;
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
    let image = cw_cosim::Image::read(program).ok();
    if let Some(device) = image.as_ref().filter(|image| image.family == Family::Esp).and_then(|image| image.device.as_deref()) {
        return for_esp(device);
    }
    let is_avr = image.is_some_and(|image| image.family == Family::Avr);
    let paths: Vec<PathBuf> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
    let is_there = |name: &&str| paths.iter().any(|path| path.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)).is_file());
    let all = debuggers(is_avr);
    all.into_iter().find(is_there).unwrap_or(all[0]).into()
}

/// Espressif's own, one for each of its older chips, which Arduino has among
/// its tools.
fn for_esp(device: &str) -> String {
    let (folder, name) = match device {
        "esp32" | "esp32s2" | "esp32s3" => ("xtensa-esp-elf-gdb", format!("xtensa-{device}-elf-gdb")),
        _ => ("riscv32-esp-elf-gdb", "riscv32-esp-elf-gdb".to_string()),
    };
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let on_path = std::env::var_os("PATH").is_some_and(|path| std::env::split_paths(&path).any(|path| path.join(&file).is_file()));
    // `packages/esp32/hardware/esp32/3.3.0` is where the package is.
    let arduino = || {
        let package = tools::place(tools::ARDUINO_ESP32)?.ancestors().nth(3)?.join("tools").join(folder);
        let versions = std::fs::read_dir(package).ok()?.flatten().map(|version| version.path().join("bin").join(&file));
        versions.filter(|file| file.is_file()).max()
    };
    match arduino().filter(|_| !on_path) {
        Some(file) => file.display().to_string(),
        None => name,
    }
}

/// The file with the names and lines of a program. The image of an ESP32 has
/// none: its ELF file is beside it.
pub fn symbols(program: &Path) -> PathBuf {
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    if program.extension().is_none_or(|kind| kind != "bin") {
        return program.to_path_buf();
    }
    let same = name.strip_suffix(".merged.bin").map(|name| program.with_file_name(format!("{name}.elf"))).filter(|file| file.is_file());
    let all = || {
        let files = std::fs::read_dir(program.parent()?).ok()?.flatten().map(|file| file.path());
        let mut files = files.filter(|file| file.extension().is_some_and(|kind| kind == "elf"));
        files.next().filter(|_| files.next().is_none())
    };
    same.or_else(all).unwrap_or(program.to_path_buf())
}

/// The line that starts GDB on a program, for a terminal.
pub fn line(program: &Path, address: &str) -> String {
    let debugger = debugger(program);
    let debugger = if debugger.contains(' ') { format!("\"{debugger}\"") } else { debugger };
    format!("{debugger} \"{}\" -ex \"target remote {address}\"", symbols(program).display())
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
        let symbols = symbols(&target.program);
        let inside = symbols.strip_prefix(root).ok().and_then(Path::to_str);
        let program = inside.map_or(symbols.display().to_string(), |inside| format!("${{workspaceFolder}}/{}", inside.replace('\\', "/")));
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
