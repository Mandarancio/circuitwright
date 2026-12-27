//! The projects opened last, kept in the user's configuration.

use std::path::{Path, PathBuf};

/// The file's name, next to the settings.
pub const FILE: &str = "recent.toml";
/// How many projects are remembered.
const MOST: usize = 12;

/// The files projects were opened by, the latest first.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Recent {
    pub projects: Vec<PathBuf>,
}

impl Recent {
    /// The list in `path`. One that is missing or damaged is empty: it is
    /// not worth stopping for.
    pub fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        toml::from_str(&text).unwrap_or_default()
    }

    fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, toml::to_string(self).map_err(std::io::Error::other)?)
    }

    /// Puts `project` first in the list in `path`. The file is read anew, for
    /// another window may have changed it.
    pub fn add(path: &Path, project: &Path) -> std::io::Result<()> {
        let mut recent = Self::load(path);
        recent.projects.retain(|known| known != project);
        recent.projects.insert(0, project.to_path_buf());
        recent.projects.truncate(MOST);
        recent.save(path)
    }

    /// Forgets `project`; its files stay.
    pub fn forget(path: &Path, project: &Path) -> std::io::Result<()> {
        let mut recent = Self::load(path);
        recent.projects.retain(|known| known != project);
        recent.save(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_latest_is_first_and_each_is_there_once() {
        let dir = std::env::temp_dir().join(format!("recent-{}", uuid::Uuid::new_v4()));
        let path = dir.join("made").join(FILE);
        assert_eq!(Recent::load(&path), Recent::default(), "no file yet");
        for name in ["/a", "/b", "/a"] {
            Recent::add(&path, Path::new(name)).unwrap();
        }
        assert_eq!(Recent::load(&path).projects, [PathBuf::from("/a"), PathBuf::from("/b")]);
        Recent::forget(&path, Path::new("/a")).unwrap();
        assert_eq!(Recent::load(&path).projects, [PathBuf::from("/b")]);
        for number in 0..20 {
            Recent::add(&path, Path::new(&format!("/{number}"))).unwrap();
        }
        let recent = Recent::load(&path).projects;
        assert_eq!((recent.len(), &recent[0]), (MOST, &PathBuf::from("/19")));
        std::fs::write(&path, "nonsense").unwrap();
        assert_eq!(Recent::load(&path), Recent::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
