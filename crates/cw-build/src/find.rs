//! Where a project of code is, and how a new one begins.

use std::path::{Path, PathBuf};

use crate::program::Kind;

/// How deep in a folder a project is looked for, so that a folder with half
/// the disk in it does not take forever.
const DEPTH: usize = 4;

/// The starter project written into an empty directory.
pub const STARTER_ECL: &str = "\
# A voltage divider. Change a line, and every view follows.

VCC = 5V
R1 = 10k
R2 = 20k
C1 = 100nF

VCC -- R1 -- out -- (R2, C1) -- GND

simulate {
    op
    ac 1Hz to 1MHz
}

test \"divider\" {
    voltage out = 3.33V +- 1%
}

board {
    size 40, 20
    place R1 at 10, 10
    place R2 at 20, 10
    place C1 at 30, 10
    route all 0.3mm
}
";

/// The starter project with firmware: the example `lamp`, with its program
/// built, so that it runs at once.
const LAMP: [(&str, &[u8]); 4] = [
    ("main.ecl", include_bytes!("../../../examples/lamp/main.ecl")),
    ("firmware/main.c", include_bytes!("../../../examples/lamp/firmware/main.c")),
    ("firmware/CMakeLists.txt", include_bytes!("../../../examples/lamp/firmware/CMakeLists.txt")),
    ("firmware/lamp.elf", include_bytes!("../../../examples/lamp/firmware/lamp.elf")),
];

/// The `.ecl` file a project in `dir` begins with: its `main.ecl`, or else
/// the first by name, those outside of folders before those in them.
pub fn entry(dir: &Path) -> Option<PathBuf> {
    entry_within(dir, DEPTH)
}

pub fn entry_within(dir: &Path, depth: usize) -> Option<PathBuf> {
    let main = dir.join("main.ecl");
    if main.is_file() {
        return Some(main);
    }
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..depth {
        let mut paths: Vec<PathBuf> = level
            .iter()
            .filter_map(|dir| std::fs::read_dir(dir).ok())
            .flat_map(|entries| entries.flatten().map(|entry| entry.path()))
            .collect();
        paths.sort();
        let ecl = |path: &&PathBuf| path.is_file() && path.extension().is_some_and(|e| e == "ecl");
        if let Some(found) = paths.iter().find(ecl) {
            return Some(found.clone());
        }
        // Not what tools keep for themselves: `.git`, `.elec`.
        let hidden = |path: &Path| {
            path.file_name().is_some_and(|name| name.to_string_lossy().starts_with('.'))
        };
        paths.retain(|path| path.is_dir() && !hidden(path));
        level = paths;
    }
    None
}

/// Makes the folder `folder` with a starter project of a kind. One that has
/// something in it already is left alone. Returns the file the project begins
/// with.
pub fn create(folder: &Path, kind: Kind) -> Result<PathBuf, String> {
    let failed = |error: std::io::Error| format!("Cannot create {}: {error}", folder.display());
    std::fs::create_dir_all(folder).map_err(failed)?;
    if std::fs::read_dir(folder).map_err(failed)?.next().is_some() {
        return Err(format!("There is something in {} already", folder.display()));
    }
    let files = match kind {
        Kind::Electronics => &[("main.ecl", STARTER_ECL.as_bytes())][..],
        Kind::Mixed => &LAMP,
    };
    for (name, bytes) in files {
        let file = folder.join(name);
        std::fs::create_dir_all(file.parent().unwrap_or(folder)).map_err(failed)?;
        std::fs::write(file, bytes).map_err(failed)?;
    }
    Ok(folder.join("main.ecl"))
}

/// What a project is called: by its file, or by its folder when the file is
/// only called `main`.
pub fn name(entry: &Path) -> String {
    let stem = entry.file_stem().filter(|stem| *stem != "main");
    let folder = || {
        let folder = std::path::absolute(entry.parent()?).ok()?;
        Some(folder.file_name()?.to_string_lossy().into_owned())
    };
    let name = stem.map(|stem| stem.to_string_lossy().into_owned()).or_else(folder);
    name.unwrap_or_else(|| "circuit".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cw-build-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_project_begins_with_its_main_file() {
        let dir = scratch();
        std::fs::create_dir_all(dir.join("a")).unwrap();
        for name in ["a/a.ecl", "z.ecl", "b.ecl"] {
            std::fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(entry(&dir), Some(dir.join("b.ecl")));
        std::fs::write(dir.join("main.ecl"), "").unwrap();
        assert_eq!(entry(&dir), Some(dir.join("main.ecl")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_starter_is_a_circuit_without_problems() {
        let (document, problems, _) = cw_lang::parse(STARTER_ECL);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = cw_doc::lower(&document).expect("lowers");
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        let board = lowered.board.expect("a board");
        assert!(cw_pcb::run_drc(&board, 0.1, 0.15).iter().all(|c| c.violations.is_empty()));
    }
}
