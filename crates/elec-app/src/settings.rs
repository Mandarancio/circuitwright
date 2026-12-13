//! The application settings: user preferences that survive restarts, as
//! data.
//!
//! The settings live in `$XDG_CONFIG_HOME/elecagent/settings.toml`, or
//! under `~/.config` when that variable is not set. A missing or bad file
//! leaves the defaults in place and the application starts anyway, so a
//! typo never locks the user out.

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// The settings file under the user's configuration directory.
pub const FILE: &str = "elecagent/settings.toml";
/// The application settings.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Settings {
    /// The editor/view split: 0.0 = all code, 1.0 = all view.
    pub split_ratio: f32,
    /// The ngspice binary used for simulations.
    pub ngspice_path: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            split_ratio: 0.5,
            ngspice_path: "ngspice-47".into(),
        }
    }
}

/// Why the settings could not be loaded or saved.
#[derive(Debug)]
pub enum SettingsError {
    /// The file could not be read.
    Io {
        /// The file the error came from.
        path: PathBuf,
        /// The underlying error.
        source: std::io::Error,
    },
    /// The file could not be parsed as TOML.
    Parse {
        /// The file the error came from.
        path: PathBuf,
        /// The parse error.
        error: toml::de::Error,
    },
}

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "cannot read {}: {source}", path.display()),
            Self::Parse { path, error } => write!(f, "bad settings in {}: {error}", path.display()),
        }
    }
}

impl std::error::Error for SettingsError {}

impl Settings {
    /// The settings as the text of a file spells it.
    pub fn to_toml(&self) -> String {
        toml::to_string(self).expect("settings are always valid TOML")
    }

    /// The settings as the text of a file spells them.
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(text)
    }

    /// The settings the application starts with: the file at
    /// [`Settings::default_path`], or the defaults when there is none.
    pub fn load() -> Result<Self, SettingsError> {
        Self::load_from(&Self::default_path())
    }

    /// The settings in `path`, or the defaults when the file is missing.
    pub fn load_from(path: &Path) -> Result<Self, SettingsError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(SettingsError::Io {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        Self::from_toml(&text).map_err(|error| SettingsError::Parse {
            path: path.to_path_buf(),
            error,
        })
    }

    /// Writes the settings to `path`, creating parent directories.
    pub fn save_to(&self, path: &Path) -> Result<(), SettingsError> {
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(path, self.to_toml()).map_err(|source| SettingsError::Io {
            path: path.to_path_buf(),
            source,
        })
    }

    /// `$XDG_CONFIG_HOME/elecagent/settings.toml`, or under `~/.config` when
    /// that variable is not set.
    pub fn default_path() -> PathBuf {
        Self::default_path_in(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    /// [`Settings::default_path`] with the environment given, for tests.
    pub fn default_path_in(
        xdg_config_home: Option<&std::ffi::OsStr>,
        home: Option<&std::ffi::OsStr>,
    ) -> PathBuf {
        let dir = match xdg_config_home.filter(|value| !value.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => match home.filter(|value| !value.is_empty()) {
                Some(home) => PathBuf::from(home).join(".config"),
                None => PathBuf::from("~/.config"),
            },
        };
        dir.join(FILE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn settings_round_trip_through_toml() {
        let settings = Settings { split_ratio: 0.35, ..Default::default() };
        let text = settings.to_toml();
        let back = Settings::from_toml(&text).unwrap();
        assert!((back.split_ratio - 0.35).abs() < 1e-6);
    }

    #[test]
    fn settings_default_is_half_split() {
        let settings = Settings::default();
        assert!((settings.split_ratio - 0.5).abs() < 1e-6);
    }

    #[test]
    fn load_from_missing_file_is_defaults() {
        let dir = std::env::temp_dir().join("elecagent_test_settings_missing");
        let _ = fs::remove_dir_all(&dir);
        let settings = Settings::load_from(&dir.join("nope.toml")).unwrap();
        assert!((settings.split_ratio - 0.5).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_then_load_keeps_the_ratio() {
        let dir = std::env::temp_dir().join("elecagent_test_settings_roundtrip");
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("settings.toml");
        let settings = Settings { split_ratio: 0.7, ..Default::default() };
        settings.save_to(&path).unwrap();
        let back = Settings::load_from(&path).unwrap();
        assert!((back.split_ratio - 0.7).abs() < 1e-6);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_from_bad_file_reports_parse_error() {
        let dir = std::env::temp_dir().join("elecagent_test_settings_bad");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        fs::write(&path, "split_ratio = \"not a number\"\n").unwrap();
        let error = Settings::load_from(&path).unwrap_err();
        assert!(matches!(error, SettingsError::Parse { .. }), "got {error:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_default_path_follows_xdg_or_the_home_directory() {
        assert_eq!(
            Settings::default_path_in(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/me"))),
            PathBuf::from("/xdg/elecagent/settings.toml")
        );
        assert_eq!(
            Settings::default_path_in(None, Some(OsStr::new("/home/me"))),
            PathBuf::from("/home/me/.config/elecagent/settings.toml")
        );
    }
}