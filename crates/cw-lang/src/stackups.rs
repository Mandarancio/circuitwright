//! Where the files of the user's own stackups are: what a board is made of,
//! by a name that `stackup` in the code uses.
//!
//! Those of a project are in its folder `stackups`, those for all projects in
//! the folder `stackups` of the user's configuration. What is in a file is
//! read by `cw-doc`.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub const FOLDER: &str = "stackups";

/// A file with a stackup.
#[derive(Debug, Clone, PartialEq)]
pub struct StackupFile {
    /// What the code calls it: the name of the file.
    pub name: String,
    pub path: PathBuf,
    pub text: Arc<str>,
    /// Whether it is the project's own.
    pub project: bool,
}

/// A name as the code has it: `JLC04161H-7628` is `jlc04161h_7628`.
pub fn plain(name: &str) -> String {
    name.trim().to_lowercase().replace(['-', ' '], "_")
}

/// The folder of the user's stackups for all projects.
pub fn user_folder() -> Option<PathBuf> {
    user_folder_in(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME"))
}

fn user_folder_in(config: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let config = config.filter(|value| !value.is_empty()).map(PathBuf::from);
    let config = config.or_else(|| Some(Path::new(&home?).join(".config")))?;
    Some(config.join("circuitwright").join(FOLDER))
}

/// The folders to look in, and whether each is that of the project in
/// `root`. The first with a name counts.
fn folders(root: Option<&Path>) -> Vec<(PathBuf, bool)> {
    let own = root.map(|root| (root.join(FOLDER), true));
    own.into_iter().chain(user_folder().map(|folder| (folder, false))).collect()
}

/// All stackups that the project in `root` can use, by name; without a
/// `root` those for all projects.
pub fn all(root: Option<&Path>) -> Vec<StackupFile> {
    all_in(folders(root))
}

fn all_in(folders: Vec<(PathBuf, bool)>) -> Vec<StackupFile> {
    let mut found: Vec<StackupFile> = Vec::new();
    for (folder, project) in folders {
        for path in files(&folder) {
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()).map(plain) else { continue };
            if found.iter().any(|other| other.name == name) {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default().into();
            found.push(StackupFile { name, path, text, project });
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

fn files(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let toml = |path: &PathBuf| path.extension().is_some_and(|extension| extension == "toml") && path.is_file();
    let mut files: Vec<PathBuf> = entries.filter_map(|entry| Some(entry.ok()?.path())).filter(toml).collect();
    files.sort();
    files
}

/// The stackup that the code of the project in `root` calls `name`.
pub fn find(name: &str, root: &Path) -> Option<StackupFile> {
    let name = plain(name);
    all(Some(root)).into_iter().find(|file| file.name == name)
}

/// The files and folders to watch: when one of them changes, so may what a
/// board is made of.
pub fn watched(root: &Path) -> Vec<PathBuf> {
    let folders = folders(Some(root)).into_iter().map(|folder| folder.0);
    folders.flat_map(|folder| files(&folder).into_iter().chain([folder])).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_projects_own_goes_before_the_users() {
        let dir = std::env::temp_dir().join(format!("stackups-{}", std::process::id()));
        let (own, user) = (dir.join("own"), dir.join("user"));
        for folder in [&own, &user] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(own.join("House-4.toml"), "own").unwrap();
        std::fs::write(user.join("house_4.toml"), "user").unwrap();
        std::fs::write(user.join("thin.toml"), "thin").unwrap();
        std::fs::write(user.join("notes.txt"), "").unwrap();
        let found = all_in(vec![(own, true), (user, false)]);
        let told: Vec<_> = found.iter().map(|file| (&*file.name, &*file.text, file.project)).collect();
        assert_eq!(told, [("house_4", "own", true), ("thin", "thin", false)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_users_folder_is_in_the_configuration() {
        let at = |config: &str, home: &str| user_folder_in(Some(config.into()), Some(home.into())).unwrap();
        assert_eq!(at("/c", "/home/me"), Path::new("/c/circuitwright/stackups"));
        assert_eq!(at("", "/home/me"), Path::new("/home/me/.config/circuitwright/stackups"));
        assert_eq!(user_folder_in(None, None), None);
    }
}
