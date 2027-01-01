//! Builds the firmware of a project with CMake, for the user who asks for it.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use cw_core::tools;

/// How the program in a file is built.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    /// The folder with its `CMakeLists.txt`.
    pub source: PathBuf,
    /// The folder that it is built in.
    pub build: PathBuf,
    /// The program that the code names.
    pub program: PathBuf,
}

/// How to build a program, when it has its source beside it: a
/// `CMakeLists.txt` in its folder or in one of the two above that.
pub fn recipe(program: &Path) -> Option<Recipe> {
    let folder = program.parent()?;
    let source = folder.ancestors().take(3).find(|folder| folder.join("CMakeLists.txt").is_file())?;
    // Where the program is to be, unless that is among its sources.
    let first = folder.strip_prefix(source).ok()?.components().next();
    let build = source.join(first.map_or("build".as_ref(), |first| Path::new(first.as_os_str())));
    Some(Recipe { source: source.into(), build, program: program.into() })
}

/// Runs a step of the build, and gives the lines with its errors if it fails.
fn step(command: &mut std::process::Command) -> Result<(), String> {
    let done = command.stdin(Stdio::null()).output().map_err(|error| format!("cannot run CMake: {error}"))?;
    if done.status.success() {
        return Ok(());
    }
    let text = [done.stdout, done.stderr].concat();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect();
    let errors = lines.iter().position(|line| line.contains("error") || line.contains("CMake Error"));
    let from = errors.unwrap_or(lines.len().saturating_sub(8));
    Err(lines[from..].iter().take(8).copied().collect::<Vec<_>>().join("\n"))
}

/// Builds it. This runs the commands of its `CMakeLists.txt`.
pub fn build(recipe: &Recipe) -> Result<String, String> {
    let text = std::fs::read_to_string(recipe.source.join("CMakeLists.txt")).unwrap_or_default();
    let is_avr = text.contains("avr-gcc");
    let (needed, what) = match is_avr {
        true => ([tools::CMAKE, tools::AVR], "the firmware of an AVR"),
        false => ([tools::CMAKE, tools::ARM], "firmware"),
    };
    if let Some(tool) = needed.iter().filter_map(|id| tools::tool(id)).find(|tool| tools::place(tool.id).is_none()) {
        return Err(format!("{} is needed to build {what}, and is not found: see Settings, Tools", tool.name));
    }
    let sdk = tools::place(tools::PICO_SDK);
    if sdk.is_none() && text.contains("PICO_SDK_PATH") {
        return Err("The Pico SDK is needed to build this firmware, and is not found: see Settings, Tools".into());
    }
    let cmake = || {
        let mut command = tools::command(tools::CMAKE);
        if let Some(sdk) = &sdk {
            command.env("PICO_SDK_PATH", sdk);
        }
        if let Some(folder) = tools::place(tools::ARM).as_deref().and_then(Path::parent) {
            command.env("PICO_TOOLCHAIN_PATH", folder);
        }
        // Its `CMakeLists.txt` calls it by its name.
        if let Some(folder) = tools::place(if is_avr { tools::AVR } else { tools::ARM }).as_deref().and_then(Path::parent) {
            let path = std::env::var_os("PATH").unwrap_or_default();
            if let Ok(path) = std::env::join_paths(std::iter::once(folder.to_path_buf()).chain(std::env::split_paths(&path))) {
                command.env("PATH", path);
            }
        }
        command
    };
    let mut prepare = cmake();
    prepare.arg("-S").arg(&recipe.source).arg("-B").arg(&recipe.build);
    // By this the language server finds the headers.
    prepare.arg("-DCMAKE_EXPORT_COMPILE_COMMANDS=ON");
    // A project of STM32CubeMX has its compiler in a file, which only its own
    // presets name.
    let file = recipe.source.join("cmake/gcc-arm-none-eabi.cmake");
    if file.is_file() && !text.contains("gcc-arm-none-eabi.cmake") {
        prepare.arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", file.display()));
    }
    step(&mut prepare)?;
    let jobs = std::thread::available_parallelism().map_or(2, |count| count.get().div_ceil(2));
    step(cmake().arg("--build").arg(&recipe.build).arg("--parallel").arg(jobs.to_string()))?;
    // Some keep the finished program beside the source.
    let name = recipe.program.file_name().unwrap_or_default();
    let made = recipe.build.join(name);
    if made != recipe.program && made.is_file() {
        std::fs::copy(&made, &recipe.program).map_err(|error| format!("cannot write {}: {error}", recipe.program.display()))?;
    }
    match recipe.program.is_file() {
        true => Ok(format!("Built {}", name.to_string_lossy())),
        false => Err(format!("The build went well, but made no {}: the code names another file", recipe.program.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_built_where_the_code_looks_for_it() {
        let root = std::env::temp_dir().join(format!("cw-recipe-{}", std::process::id()));
        std::fs::create_dir_all(root.join("fw/build")).unwrap();
        assert_eq!(recipe(&root.join("fw/build/app.elf")), None);
        std::fs::write(root.join("fw/CMakeLists.txt"), "").unwrap();
        let built = recipe(&root.join("fw/out/app.elf")).unwrap();
        assert_eq!((built.source, built.build), (root.join("fw"), root.join("fw/out")));
        let beside = recipe(&root.join("fw/app.elf")).unwrap();
        assert_eq!(beside.build, root.join("fw/build"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
