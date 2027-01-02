//! Builds the firmware of a project, for the user who asks for it: with
//! CMake, with Cargo, with Arduino, with ESP-IDF or by a command of the user's settings.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cw_core::tools;
use serde_json::Value;

use crate::settings::Build;

/// What builds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    CMake,
    Cargo,
    /// A sketch, whose `sketch.yaml` names the board.
    Arduino,
    /// A project of ESP-IDF, whose `sdkconfig` names the chip.
    Idf,
    /// The command of the settings alone.
    Command,
}

/// How the program in a file is built.
#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub how: How,
    /// The folder with its `CMakeLists.txt`, `Cargo.toml` or sketch.
    pub source: PathBuf,
    /// The folder that it is built in.
    pub build: PathBuf,
    /// The program that the code names.
    pub program: PathBuf,
    /// What the settings say of this chip.
    pub with: Build,
}

/// What came of a build.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    /// In a few lines, or why there is no program.
    pub told: Result<String, String>,
    /// What the compiler has to say, by place.
    pub problems: Vec<Problem>,
}

/// An error or a warning of a compiler.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem {
    pub path: PathBuf,
    /// Both from 1.
    pub line: usize,
    pub column: usize,
    pub is_error: bool,
    pub message: String,
}

/// How to build a program, when it has its source beside it: a
/// `CMakeLists.txt` in its folder or in one of the two above that, or a
/// `Cargo.toml` up to where Cargo puts its programs, or a sketch of Arduino.
pub fn recipe(program: &Path) -> Option<Recipe> {
    recipe_with(program, Build::default())
}

/// The same with what the settings say.
pub fn recipe_with(program: &Path, with: Build) -> Option<Recipe> {
    // It is built from another folder than ours.
    let program = &std::path::absolute(program).ok()?;
    let folder = program.parent()?;
    let made = |how, source: &Path, build| Some(Recipe { how, source: source.into(), build, program: program.into(), with: with.clone() });
    // `target/thumbv6m-none-eabi/release/app` is four folders down.
    let cargo = folder.ancestors().take(5).find(|folder| folder.join("Cargo.toml").is_file());
    let cmake = folder.ancestors().take(3).find(|folder| folder.join("CMakeLists.txt").is_file());
    // A sketch is called as its folder.
    let is_sketch = |folder: &&Path| folder.file_name().is_some_and(|name| folder.join(name).with_added_extension("ino").is_file());
    let sketch = folder.ancestors().take(3).find(is_sketch);
    let deeper = |a: &Path, b: &Path| a.components().count() > b.components().count();
    match (cmake, cargo) {
        (Some(source), cargo) if cargo.is_none_or(|cargo| !deeper(cargo, source) && !program.starts_with(cargo.join("target"))) => {
            // Where the program is to be, unless that is among its sources.
            let first = folder.strip_prefix(source).ok()?.components().next();
            let build = source.join(first.map_or("build".as_ref(), |first| Path::new(first.as_os_str())));
            let text = std::fs::read_to_string(source.join("CMakeLists.txt")).unwrap_or_default();
            made(if text.contains(OF_IDF) { How::Idf } else { How::CMake }, source, build)
        }
        (_, Some(source)) => made(How::Cargo, source, source.join("target")),
        _ if sketch.is_some() => made(How::Arduino, sketch?, folder.to_path_buf()),
        _ if with.command.is_some() => {
            let source = folder.ancestors().take(3).find(|folder| folder.join("Makefile").is_file()).unwrap_or(folder);
            made(How::Command, source, folder.to_path_buf())
        }
        _ => None,
    }
}

/// Those of all chips of a circuit, by the settings for the project at `root`.
pub fn recipes(lowered: &cw_doc::Lowered, root: &Path, builds: &[Build]) -> Vec<Recipe> {
    let all = lowered.firmware.iter();
    all.filter_map(|program| recipe_with(&program.file, crate::settings::build_of(builds, root, &program.reference))).collect()
}

/// What a program has written, and whether it did what it should.
fn run(command: &mut Command, name: &str) -> Result<(bool, String, String), String> {
    // In the language that is read below.
    command.env_remove("LC_ALL").env_remove("LANGUAGE").env("LC_MESSAGES", "C");
    let done = command.stdin(Stdio::null()).output().map_err(|error| format!("cannot run {name}: {error}"))?;
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Ok((done.status.success(), text(&done.stdout), text(&done.stderr)))
}

/// The lines with the errors in what a build has written.
fn errors_in(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).filter(|line| !line.trim().is_empty()).collect();
    let errors = lines.iter().position(|line| line.contains("error") || line.contains("CMake Error"));
    let from = errors.unwrap_or(lines.len().saturating_sub(8));
    lines[from..].iter().take(8).copied().collect::<Vec<_>>().join("\n")
}

/// `main.c:12:5` as its parts.
fn place_in(text: &str) -> Option<(&str, usize, usize)> {
    let (rest, last) = text.rsplit_once(':')?;
    let last: usize = last.trim().parse().ok()?;
    match rest.rsplit_once(':').and_then(|(path, line)| Some((path, line.parse().ok()?))) {
        Some((path, line)) => Some((path, line, last)),
        None => Some((rest, last, 1)),
    }
}

/// The errors and warnings in what compilers write: GCC and Clang, CMake,
/// Verilator and GHDL. A file is looked for in `folders`; one that is not
/// there is left out.
pub fn problems_in(text: &str, folders: &[&Path]) -> Vec<Problem> {
    let whole = |path: &str| {
        let path = Path::new(path.trim());
        let places = std::iter::once(path.to_path_buf()).filter(|path| path.is_absolute()).chain(folders.iter().map(|folder| folder.join(path)));
        places.into_iter().find(|path| path.is_file()).map(|path| std::fs::canonicalize(&path).unwrap_or(path))
    };
    let is_design = |path: &str| [".v", ".sv", ".vh", ".svh", ".vhd", ".vhdl"].iter().any(|ending| path.ends_with(ending));
    let mut problems: Vec<Problem> = Vec::new();
    let mut add = |place: Option<(&str, usize, usize)>, is_error, message: &str| {
        let Some((path, line, column)) = place else { return };
        let Some(path) = whole(path) else { return };
        let problem = Problem { path, line: line.max(1), column: column.max(1), is_error, message: message.trim().to_string() };
        if !problem.message.is_empty() && !problems.contains(&problem) {
            problems.push(problem);
        }
    };
    let lines: Vec<&str> = text.lines().collect();
    for (number, line) in lines.iter().enumerate() {
        let line = line.trim_end();
        let named = [(": fatal error: ", true), (": error: ", true), (": warning: ", false)];
        let named = named.iter().filter_map(|(word, is_error)| Some((line.split_once(word)?, *is_error))).next();
        if let Some(((place, message), is_error)) = named {
            add(place_in(place), is_error, message);
        } else if let Some((place, _)) = line.split_once(": undefined reference to ") {
            // By its line with debug information, or by its section without.
            let message = &line[place.len() + 2..];
            let place = place.split_once(":(").map(|(path, _)| (path, 1, 1)).or_else(|| place_in(place));
            add(place, true, message);
        } else if let Some((place, _)) = line.strip_prefix("CMake Error at ").and_then(|rest| rest.split_once(" (")) {
            // What is wrong comes in the lines after, set in.
            let more = lines[number + 1..].iter().skip_while(|line| line.trim().is_empty()).take_while(|line| line.starts_with("  "));
            let message = more.map(|line| line.trim()).collect::<Vec<_>>().join(" ");
            add(place_in(place.trim_end_matches(':')), true, &message);
        } else {
            // `%Error: top.v:3:1: …` and `top.vhd:3:1: …`, several to a line
            // where we have joined them.
            for piece in line.split("; ") {
                let is_error = !piece.starts_with("%Warning");
                let piece = match piece.strip_prefix('%') {
                    Some(rest) => rest.split_once(": ").map_or("", |(_, rest)| rest),
                    None => piece,
                };
                // The third colon ends the place.
                let Some((end, _)) = piece.match_indices(':').nth(2) else { continue };
                let place = place_in(&piece[..end]).filter(|(path, _, _)| is_design(path));
                add(place, is_error, &piece[end + 1..]);
            }
        }
    }
    problems
}

/// What Cargo tells by its `--message-format=json`: the problems, the text for
/// people, and the programs that it has made.
fn of_cargo(text: &str, source: &Path) -> (Vec<Problem>, String, Vec<PathBuf>) {
    let (mut problems, mut told, mut made) = (Vec::new(), String::new(), Vec::new());
    for message in text.lines().filter_map(|line| serde_json::from_str::<Value>(line).ok()) {
        if let Some(program) = message["executable"].as_str() {
            made.push(PathBuf::from(program));
        }
        let message = &message["message"];
        let is_error = message["level"].as_str().is_some_and(|level| level.starts_with("error"));
        if !is_error && message["level"] != "warning" {
            continue;
        }
        if is_error {
            told += message["rendered"].as_str().unwrap_or_default();
        }
        let spans = message["spans"].as_array().into_iter().flatten();
        let Some(span) = spans.into_iter().find(|span| span["is_primary"] == true) else { continue };
        let number = |name: &str| span[name].as_u64().map_or(1, |number| number as usize);
        let Some(path) = span["file_name"].as_str().map(|file| source.join(file)).filter(|path| path.is_file()) else { continue };
        let label = span["label"].as_str().map_or(String::new(), |label| format!(": {label}"));
        let message = format!("{}{label}", message["message"].as_str().unwrap_or_default());
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        problems.push(Problem { path, line: number("line_start"), column: number("column_start"), is_error, message });
    }
    problems.dedup();
    (problems, told, made)
}

/// The words of a command, where quotes keep some together, with the folders
/// put in.
fn words(line: &str, recipe: &Recipe) -> Vec<String> {
    let (mut words, mut word, mut quote) = (Vec::new(), None::<String>, None);
    for letter in line.chars() {
        match (quote, letter) {
            (Some(open), _) if open == letter => quote = None,
            (None, '"' | '\'') => {
                quote = Some(letter);
                word.get_or_insert_default();
            }
            (None, _) if letter.is_whitespace() => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    let put = |word: String| {
        let places = [("{source}", &recipe.source), ("{build}", &recipe.build), ("{program}", &recipe.program)];
        places.iter().fold(word, |word, (name, path)| word.replace(name, &path.display().to_string()))
    };
    words.into_iter().map(put).collect()
}

/// A folder of the settings, which may name a program in it instead.
fn folder_of(place: &str) -> Option<PathBuf> {
    let place = tools::expand(place.trim());
    if place.is_file() { place.parent().map(Path::to_path_buf) } else { Some(place).filter(|place| place.is_dir()) }
}

/// What a project of ESP-IDF has in its `CMakeLists.txt`.
const OF_IDF: &str = "/tools/cmake/project.cmake";

/// The file in the folder of a build that tells what it was prepared with.
const PREPARED: &str = "circuitwright-environment";

/// Builds a project of ESP-IDF, and of it the one image for the whole flash.
fn by_idf(recipe: &Recipe, idf: &Path, problems: &mut Vec<Problem>) -> Result<String, String> {
    if !idf.join("tools/idf.py").is_file() {
        return Err(format!("{} is not the folder of ESP-IDF: see Settings, Build", idf.display()));
    }
    let python = ["python3", "python"].into_iter().find_map(tools::find).ok_or("Python is needed by ESP-IDF, and is not found")?;
    // What its `export.sh` sets, without a shell.
    let mut ask = Command::new(python);
    ask.arg(idf.join("tools/idf_tools.py")).args(["export", "--format", "key-value"]).env("IDF_PATH", idf);
    let (good, out, err) = run(&mut ask, "Python")?;
    let set: Vec<(&str, String)> = out.lines().filter_map(|line| line.split_once('=')).map(|(name, value)| (name.trim(), value.trim().to_string())).collect();
    let python = set.iter().find(|(name, _)| *name == "IDF_PYTHON_ENV_PATH").map(|(_, folder)| {
        let within = if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" };
        Path::new(folder).join(within)
    });
    let Some(python) = python.filter(|python| good && python.is_file()) else {
        let why = err.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("it has not been installed");
        return Err(format!("ESP-IDF is there, but not its tools for this chip: run  {}  ({})", idf.join("install.sh").display(), why.trim()));
    };
    let before = std::env::var("PATH").unwrap_or_default();
    let options = words(recipe.with.options.as_deref().unwrap_or_default(), recipe);
    let mut step = |last: &[&std::ffi::OsStr]| {
        let mut command = Command::new(&python);
        command.arg(idf.join("tools/idf.py")).arg("-C").arg(&recipe.source).arg("-B").arg(&recipe.build).args(&options).args(last);
        command.env("IDF_PATH", idf).current_dir(&recipe.source);
        command.envs(set.iter().map(|(name, value)| (*name, value.replace("$PATH", &before).replace("%PATH%", &before))));
        let (good, out, err) = run(&mut command, "ESP-IDF")?;
        problems.extend(problems_in(&format!("{err}\n{out}"), &[&recipe.build, &recipe.source]));
        if good { Ok(()) } else { Err(errors_in(&format!("{out}\n{err}"))) }
    };
    step(&["build".as_ref()])?;
    step(&["merge-bin".as_ref(), "-o".as_ref(), recipe.program.as_os_str()])?;
    let name = recipe.program.file_name().unwrap_or_default().to_string_lossy();
    match recipe.program.is_file() {
        true => Ok(format!("Built {name}")),
        false => Err(format!("ESP-IDF made no {}", recipe.program.display())),
    }
}

/// Builds it. This runs the commands that the project brings along.
pub fn build(recipe: &Recipe) -> Built {
    let mut problems = Vec::new();
    let told = made(recipe, &mut problems);
    // What a library is warned of is not for the user to change.
    let source = std::fs::canonicalize(&recipe.source).unwrap_or(recipe.source.clone());
    problems.retain(|problem| problem.is_error || problem.path.starts_with(&source));
    Built { told, problems }
}

fn made(recipe: &Recipe, problems: &mut Vec<Problem>) -> Result<String, String> {
    let (source, with) = (&recipe.source, &recipe.with);
    let text = std::fs::read_to_string(source.join("CMakeLists.txt")).unwrap_or_default();
    let is_avr = text.contains("avr-gcc");
    let compiler = match &with.compiler {
        Some(place) => Some(folder_of(place).ok_or_else(|| format!("The compiler of the settings is not there: {place}. See Settings, Build"))?),
        None => None,
    };
    let (needed, what): (&[&str], _) = match (recipe.how, is_avr) {
        (How::Cargo, _) => (&[tools::CARGO], "firmware in Rust"),
        (How::CMake, true) => (&[tools::CMAKE, tools::AVR], "the firmware of an AVR"),
        (How::CMake, false) => (&[tools::CMAKE, tools::ARM], "firmware"),
        (How::Arduino, _) => (&[tools::ARDUINO], "a sketch of Arduino"),
        (How::Idf, _) => (&[], "a project of ESP-IDF"),
        (How::Command, _) => (&[], ""),
    };
    let needed = needed.iter().filter(|id| with.command.is_none() && (compiler.is_none() || [tools::CMAKE, tools::CARGO, tools::ARDUINO].contains(id)));
    if let Some(tool) = needed.filter_map(|id| tools::tool(id)).find(|tool| tools::place(tool.id).is_none()) {
        return Err(format!("{} is needed to build {what}, and is not found: see Settings, Tools", tool.name));
    }
    let sdk = match &with.sdk {
        Some(place) => Some(folder_of(place).ok_or_else(|| format!("The SDK of the settings is not there: {place}. See Settings, Build"))?),
        None => tools::place(if recipe.how == How::Idf { tools::ESP_IDF } else { tools::PICO_SDK }),
    };
    if recipe.how == How::Idf && with.command.is_none() {
        let idf = sdk.ok_or("ESP-IDF is needed to build this firmware, and is not found: see Settings, Tools")?;
        return by_idf(recipe, &idf, problems);
    }
    if sdk.is_none() && with.command.is_none() && text.contains("PICO_SDK_PATH") {
        return Err("The Pico SDK is needed to build this firmware, and is not found: see Settings, Tools".into());
    }
    let compilers = compiler.or_else(|| Some(tools::place(if is_avr { tools::AVR } else { tools::ARM })?.parent()?.to_path_buf()));
    let surround = |mut command: Command| {
        if let Some(sdk) = &sdk {
            command.env("PICO_SDK_PATH", sdk);
        }
        // What is built calls them by their names.
        let cargo = tools::place(tools::CARGO).as_deref().and_then(Path::parent).map(Path::to_path_buf).filter(|_| recipe.how == How::Cargo);
        if let Some(folder) = &compilers {
            command.env("PICO_TOOLCHAIN_PATH", folder);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        let known: Vec<PathBuf> = std::env::split_paths(&path).collect();
        // What is on the path already keeps its place: `/usr/bin` in front
        // would hide the user's own programs. One of the settings goes first.
        let first = cargo.into_iter().chain(compilers.clone()).filter(|folder| !known.contains(folder) || with.compiler.is_some());
        if let Ok(path) = std::env::join_paths(first.chain(known.iter().cloned())) {
            command.env("PATH", path);
        }
        command.current_dir(source);
        command
    };
    let mut step = |command: Command, name: &str| {
        let (good, out, err) = run(&mut surround(command), name)?;
        let text = format!("{err}\n{out}");
        problems.extend(problems_in(&text, &[&recipe.build, source]));
        if good { Ok(()) } else { Err(errors_in(&format!("{out}\n{err}"))) }
    };
    let options = words(with.options.as_deref().unwrap_or_default(), recipe);
    if let Some(line) = &with.command {
        let all = words(line, recipe);
        let (name, rest) = all.split_first().ok_or("The command of the settings is empty: see Settings, Build")?;
        let program = tools::find(name).ok_or_else(|| format!("{name} is not found: see Settings, Build"))?;
        let mut command = Command::new(program);
        command.args(rest).args(&options);
        step(command, name)?;
    } else if recipe.how == How::CMake {
        let mut prepare = tools::command(tools::CMAKE);
        prepare.arg("-S").arg(source).arg("-B").arg(&recipe.build);
        // By this the language server finds the headers.
        prepare.arg("-DCMAKE_EXPORT_COMPILE_COMMANDS=ON");
        // A project of STM32CubeMX has its compiler in a file, which only its
        // own presets name.
        let file = source.join("cmake/gcc-arm-none-eabi.cmake");
        if file.is_file() && !text.contains("gcc-arm-none-eabi.cmake") {
            prepare.arg(format!("-DCMAKE_TOOLCHAIN_FILE={}", file.display()));
        }
        // CMake keeps the compiler and the SDK that it has found first.
        let note = recipe.build.join(PREPARED);
        let now = [&with.compiler, &with.sdk, &with.options].map(|one| one.as_deref().unwrap_or_default()).join("\n");
        let before = std::fs::read_to_string(&note).unwrap_or("\n\n".into());
        if now != before && recipe.build.join("CMakeCache.txt").is_file() {
            prepare.arg("--fresh");
        }
        prepare.args(&options);
        step(prepare, "CMake")?;
        if now != before {
            std::fs::write(&note, now).map_err(|error| format!("cannot write {}: {error}", note.display()))?;
        }
        let jobs = std::thread::available_parallelism().map_or(2, |count| count.get().div_ceil(2));
        let mut build = tools::command(tools::CMAKE);
        build.arg("--build").arg(&recipe.build).arg("--parallel").arg(jobs.to_string());
        step(build, "CMake")?;
    }
    if recipe.how == How::Arduino && with.command.is_none() {
        let mut command = tools::command(tools::ARDUINO);
        command.args(["compile", "--no-color", "--output-dir"]).arg(&recipe.build).args(&options).arg(source);
        step(command, "Arduino").map_err(|why| match why.contains("'esp32:esp32' not found") {
            true => "Arduino for ESP32 is needed to build this firmware, and is not found: see Settings, Tools".to_string(),
            false => why,
        })?;
    }
    let name = recipe.program.file_name().unwrap_or_default();
    let mut made = vec![recipe.build.join(name)];
    if recipe.how == How::Cargo && with.command.is_none() {
        let mut command = tools::command(tools::CARGO);
        command.args(["build", "--message-format=json"]);
        let within = recipe.program.strip_prefix(&recipe.build).ok();
        let parts: Vec<String> = within.into_iter().flat_map(Path::components).map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        // Where the program is tells how it is built.
        let (target, profile, what) = match parts.as_slice() {
            [target, profile, "examples", name] => (Some(*target), *profile, Some(("--example", *name))),
            [target, profile, name] => (Some(*target), *profile, Some(("--bin", *name))),
            [profile, name] => (None, *profile, Some(("--bin", *name))),
            _ => (None, "release", None),
        };
        match profile {
            "debug" => {}
            "release" => _ = command.arg("--release"),
            other => _ = command.args(["--profile", other]),
        }
        command.args(target.into_iter().flat_map(|target| ["--target", target]));
        if let Some((kind, name)) = what {
            command.args([kind, name]);
            // The user may have another for all of their projects.
            command.arg("--target-dir").arg(&recipe.build);
        }
        command.args(&options);
        let (good, out, err) = run(&mut surround(command), "Cargo")?;
        let (found, told, programs) = of_cargo(&out, source);
        problems.extend(found);
        if !good {
            let triple = target.or_else(|| told.split("the `").nth(1)?.split('`').next()).unwrap_or("the chip's");
            return Err(match told.contains("can't find crate for `core`") || told.contains("can't find crate for `std`") {
                true => format!("Rust has no library for this chip yet: run  rustup target add {triple}"),
                false => errors_in(if told.is_empty() { &err } else { &told }),
            });
        }
        let stem = recipe.program.file_stem();
        let is_it = |made: &&PathBuf| made.file_name() == Some(name) || made.file_stem() == stem;
        made = programs.iter().find(is_it).or(programs.first()).cloned().into_iter().collect();
    }
    // Some keep the finished program beside the source.
    if let Some(made) = made.iter().find(|made| **made != recipe.program && made.is_file()) {
        std::fs::copy(made, &recipe.program).map_err(|error| format!("cannot write {}: {error}", recipe.program.display()))?;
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
        // One of ESP-IDF says so itself.
        std::fs::write(root.join("fw/CMakeLists.txt"), "include($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(app)\n").unwrap();
        assert_eq!(recipe(&root.join("fw/build/merged-binary.bin")).unwrap().how, How::Idf);
        std::fs::write(root.join("fw/CMakeLists.txt"), "").unwrap();
        // Cargo puts it deeper, and the nearer of the two counts.
        std::fs::create_dir_all(root.join("fw/rust")).unwrap();
        std::fs::write(root.join("fw/rust/Cargo.toml"), "").unwrap();
        let rust = recipe(&root.join("fw/rust/target/thumbv6m-none-eabi/release/app")).unwrap();
        assert_eq!((rust.how, rust.source), (How::Cargo, root.join("fw/rust")));
        assert_eq!(recipe(&root.join("fw/app.elf")).unwrap().how, How::CMake);
        // Without either, only by a command.
        let alone = root.join("other/app.elf");
        assert_eq!(recipe(&alone), None);
        let with = Build { command: Some("make -C '{source}' \"a b\"".into()), ..Build::default() };
        let made = recipe_with(&alone, with.clone()).unwrap();
        assert_eq!((made.how, words(&with.command.unwrap(), &made)), (How::Command, vec!["make".into(), "-C".into(), root.join("other").display().to_string(), "a b".into()]));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn compilers_say_where() {
        let root = std::env::temp_dir().join(format!("cw-problems-{}", std::process::id()));
        std::fs::create_dir_all(root.join("build")).unwrap();
        let root = std::fs::canonicalize(root).unwrap();
        for file in ["main.c", "CMakeLists.txt", "top.v", "top.vhd"] {
            std::fs::write(root.join(file), "").unwrap();
        }
        let text = format!(
            "In file included from {0}/main.c:3:\n{0}/main.c:12:5: error: 'x' undeclared (first use in this function)\n\
             {0}/main.c:12:5: note: each is reported only once\n{0}/main.c:4:1: warning: unused: y [-Wunused]\n\
             ld: CMakeFiles/a.dir/main.c.o: in function `main':\nmain.c:(.text.main+0x4): undefined reference to `foo'\n\
             {0}/gone.c:1:1: error: not there\n\
             CMake Error at CMakeLists.txt:7 (message):\n  No SDK,\n  none at all\n\n\
             %Error: top.v:3:9: syntax error, unexpected ';'\n%Warning-WIDTH: top.v:5:1: too wide\n\
             top.vhd:8:10: no declaration for \"clks\"; top.v:9:2: one more\n",
            root.display()
        );
        let found = problems_in(&text, &[&root.join("build"), &root]);
        let told: Vec<String> = found
            .iter()
            .map(|one| format!("{}:{}:{} {} {}", one.path.strip_prefix(&root).unwrap().display(), one.line, one.column, one.is_error, one.message))
            .collect();
        assert_eq!(told, [
            "main.c:12:5 true 'x' undeclared (first use in this function)",
            "main.c:4:1 false unused: y [-Wunused]",
            "main.c:1:1 true undefined reference to `foo'",
            "CMakeLists.txt:7:1 true No SDK, none at all",
            "top.v:3:9 true syntax error, unexpected ';'",
            "top.v:5:1 false too wide",
            "top.vhd:8:10 true no declaration for \"clks\"",
            "top.v:9:2 true one more",
        ]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A build by the command of the settings, with the SDK that they name.
    #[test]
    fn a_command_of_the_settings_builds() {
        if tools::find("sh").is_none() {
            return;
        }
        let root = std::env::temp_dir().join(format!("cw-command-{}", std::process::id()));
        std::fs::create_dir_all(root.join("sdk")).unwrap();
        let with = Build {
            command: Some("sh -c 'echo $PICO_SDK_PATH > {program}'".into()),
            sdk: Some(root.join("sdk").display().to_string()),
            ..Build::default()
        };
        let program = root.join("app.elf");
        let built = build(&recipe_with(&program, with.clone()).unwrap());
        assert_eq!(built.told, Ok("Built app.elf".into()));
        assert_eq!(std::fs::read_to_string(&program).unwrap().trim(), root.join("sdk").display().to_string());
        let gone = Build { sdk: Some("/there/is/none".into()), ..with };
        assert!(build(&recipe_with(&program, gone).unwrap()).told.unwrap_err().contains("Settings, Build"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
