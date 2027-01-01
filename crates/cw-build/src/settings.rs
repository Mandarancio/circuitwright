//! The application settings: user preferences that survive restarts, as
//! data.
//!
//! The settings live in `$XDG_CONFIG_HOME/circuitwright/settings.toml`, or
//! under `~/.config` when that variable is not set. A missing or bad file
//! leaves the defaults in place and the application starts anyway, so a
//! typo never locks the user out.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

/// The settings file under the user's configuration directory.
pub const FILE: &str = "circuitwright/settings.toml";
/// The directory of the configuration when the program was called elecagent.
const FORMER_DIR: &str = "elecagent";

/// Copies the files the program kept under its former name to `dir`, its
/// configuration directory, unless that is there already.
pub fn take_along(dir: &Path) -> std::io::Result<()> {
    let former = dir.with_file_name(FORMER_DIR);
    if dir.exists() || !former.is_dir() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    for entry in fs::read_dir(former)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            // With its permissions: one of them holds a key.
            fs::copy(entry.path(), dir.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// A folder as it is known however it was come to.
pub fn whole(folder: &Path) -> PathBuf {
    fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf())
}

/// How the code is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Editing {
    /// As in most programs.
    #[default]
    Standard,
    /// With the modes and the keys of Vim.
    Vim,
    /// With those of Helix.
    Helix,
}

impl Editing {
    /// All of them, with their names.
    pub const ALL: [(Self, &'static str); 3] =
        [(Self::Standard, "Standard"), (Self::Vim, "Vim"), (Self::Helix, "Helix")];
}

/// What the user says of a language other than `.ecl`, where it is not as
/// usual.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Language {
    /// The language server, a program. An empty one is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub server: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// The endings of its files.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<String>>,
    /// A command that takes the code and gives it back in order, with
    /// `{file}` for its name. Without one, the server does it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub formatter: Option<String>,
    /// What begins a comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// How the firmware of a project is built, where it is not as usual. What is
/// said of one chip comes before what is said of them all.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Build {
    /// The folder of the project.
    pub project: PathBuf,
    /// The chip, as the schematic calls it: `U3`. Without one, all of them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chip: Option<String>,
    /// The folder of the compiler.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compiler: Option<String>,
    /// The folder of the SDK, which the build knows as `PICO_SDK_PATH`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sdk: Option<String>,
    /// What is run in place of CMake or Cargo, in the folder of the source,
    /// with `{source}`, `{build}` and `{program}` for the places.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// What is added to the words of the command: `-DPICO_BOARD=pico_w`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<String>,
}

/// What the settings say of a chip in the project at `root`.
pub fn build_of(builds: &[Build], root: &Path, chip: &str) -> Build {
    let root = whole(root);
    let of = |wanted: Option<&str>| builds.iter().find(|build| build.project == root && build.chip.as_deref() == wanted).cloned().unwrap_or_default();
    let (one, all) = (of(Some(chip)), of(None));
    Build {
        project: root.clone(),
        chip: Some(chip.to_string()),
        compiler: one.compiler.or(all.compiler),
        sdk: one.sdk.or(all.sdk),
        command: one.command.or(all.command),
        options: one.options.or(all.options),
    }
}

/// The application settings.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    /// The ngspice binary used for simulations.
    pub ngspice_path: String,
    /// The temperature around the board, in °C.
    pub ambient_c: f64,
    /// The size of the code's letters, in points.
    pub code_size: f32,
    /// Whose keys the code editor has.
    pub editing: Editing,
    /// Whether the user has accepted the licence of EasyEDA's library, which
    /// lets its drawings be fetched.
    pub easyeda: bool,
    /// Whether the drawings move to the part that is picked.
    pub follow: bool,
    /// Whether they also zoom, for the part to be seen well.
    pub follow_zoom: bool,
    /// Whether connections without a track count as errors in the window.
    /// The command line has `check --strict` for that.
    pub strict: bool,
    /// Whether unsaved files are saved without asking before they are built
    /// or run.
    pub save_before_build: bool,
    /// How much larger than usual everything in the window is.
    pub scale: f32,
    /// The keys of the window's commands that are not the usual ones:
    /// `"rename" = "F6"`. An empty one is no key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, String>,
    /// Where the other programs are that are not found by themselves, by the
    /// ids of `cw_core::tools`: `verilator = "/opt/verilator/bin/verilator"`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub tools: BTreeMap<String, String>,
    /// The languages that are not as usual, or added:
    /// `[languages.zig]`, `server = "zls"`, `files = ["zig"]`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub languages: BTreeMap<String, Language>,
    /// The folders of the projects whose own commands may run: building
    /// firmware does that, and some language servers do.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub trusted: Vec<PathBuf>,
    /// The projects whose firmware is not built as usual.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub builds: Vec<Build>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ngspice_path: "ngspice".into(),
            ambient_c: cw_thermal::AMBIENT_C,
            code_size: 13.5,
            editing: Editing::default(),
            easyeda: false,
            follow: true,
            follow_zoom: true,
            strict: false,
            save_before_build: false,
            tools: BTreeMap::new(),
            languages: BTreeMap::new(),
            trusted: Vec::new(),
            builds: Vec::new(),
            scale: 1.0,
            keys: BTreeMap::new(),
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
    /// The settings with the sizes such that the window can be used, whatever
    /// the file says.
    pub fn in_range(mut self) -> Self {
        let usual = Self::default();
        let sound = |value: f32, usual: f32| if value.is_finite() { value } else { usual };
        self.scale = sound(self.scale, usual.scale).clamp(0.5, 3.0);
        self.code_size = sound(self.code_size, usual.code_size).clamp(8.0, 32.0);
        if !self.ambient_c.is_finite() {
            self.ambient_c = usual.ambient_c;
        }
        self
    }

    /// Whether the commands of a project may run.
    pub fn trusts(&self, root: &Path) -> bool {
        let root = whole(root);
        self.trusted.iter().any(|trusted| root.starts_with(trusted))
    }

    /// The user says that they may.
    pub fn trust(&mut self, root: &Path) {
        if !self.trusts(root) {
            self.trusted.push(whole(root));
        }
    }

    /// Has all that calls other programs find them by these settings.
    pub fn use_tools(&self) {
        let mut places = self.tools.clone();
        // The simulator has had a line of its own from the start.
        places.insert(cw_core::tools::NGSPICE.into(), self.ngspice_path.clone());
        cw_core::tools::choose(places);
    }

    /// Says where a tool is; nothing for where it is found by itself.
    pub fn place_tool(&mut self, id: &str, place: &str) {
        let place = place.trim();
        if id == cw_core::tools::NGSPICE {
            self.ngspice_path = if place.is_empty() { Self::default().ngspice_path } else { place.into() };
        } else if place.is_empty() {
            self.tools.remove(id);
        } else {
            self.tools.insert(id.into(), place.into());
        }
    }

    /// Where the settings say that a tool is.
    pub fn tool_place(&self, id: &str) -> Option<&str> {
        if id == cw_core::tools::NGSPICE {
            return Some(self.ngspice_path.as_str()).filter(|place| *place != Self::default().ngspice_path);
        }
        self.tools.get(id).map(String::as_str)
    }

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
        let path = Self::default_path();
        if let Some(dir) = path.parent() {
            // Without them there are the defaults.
            let _ = take_along(dir);
        }
        Self::load_from(&path)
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

    /// `$XDG_CONFIG_HOME/circuitwright/settings.toml`, or under `~/.config` when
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
    fn a_tool_has_its_place_in_the_file() {
        let mut settings = Settings::default();
        assert!(!settings.to_toml().contains("tools"));
        settings.keys.insert("rename".into(), "F6".into());
        settings.place_tool("verilator", " /opt/verilator ");
        settings.place_tool("ngspice", "ngspice-47");
        let read = Settings::from_toml(&settings.to_toml()).unwrap();
        assert_eq!(read, settings);
        assert_eq!((read.tool_place("verilator"), read.ngspice_path.as_str()), (Some("/opt/verilator"), "ngspice-47"));
        settings.place_tool("verilator", "");
        settings.place_tool("ngspice", "");
        assert_eq!((settings.tool_place("verilator"), settings.tool_place("ngspice")), (None, None));
    }

    #[test]
    fn a_saved_setting_is_loaded_again() {
        let dir = std::env::temp_dir().join(format!("settings-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.toml");
        assert_eq!(Settings::load_from(&path).unwrap(), Settings::default(), "no file yet");
        let settings = Settings {
            ngspice_path: "/opt/ngspice".into(),
            ambient_c: 40.0,
            keys: [("rename".into(), "F6".into())].into(),
            ..Settings::default()
        };
        settings.save_to(&path).unwrap();
        let back = Settings::load_from(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(back, settings);
    }

    #[test]
    fn a_file_from_an_older_version_still_loads() {
        let settings = Settings::from_toml("split_ratio = 0.7\n").unwrap();
        assert_eq!(settings, Settings::default());
    }

    #[test]
    fn load_from_bad_file_reports_parse_error() {
        let dir = std::env::temp_dir().join("circuitwright_test_settings_bad");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.toml");
        fs::write(&path, "ngspice_path = 3\n").unwrap();
        let error = Settings::load_from(&path).unwrap_err();
        assert!(matches!(error, SettingsError::Parse { .. }), "got {error:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_kept_under_the_former_name_is_taken_along_once() {
        let base = std::env::temp_dir().join(format!("cw-former-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let (old, new) = (base.join(FORMER_DIR), base.join("circuitwright"));
        // There is nothing to take along at first.
        take_along(&new).unwrap();
        assert!(!new.exists());
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("settings.toml"), "scale = 1.5\n").unwrap();
        take_along(&new).unwrap();
        assert_eq!(Settings::load_from(&new.join("settings.toml")).unwrap().scale, 1.5);
        assert!(old.join("settings.toml").exists(), "the old ones stay");
        // What is there is never written over.
        fs::write(old.join("settings.toml"), "scale = 2.0\n").unwrap();
        take_along(&new).unwrap();
        assert_eq!(Settings::load_from(&new.join("settings.toml")).unwrap().scale, 1.5);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn the_default_path_follows_xdg_or_the_home_directory() {
        assert_eq!(
            Settings::default_path_in(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/me"))),
            PathBuf::from("/xdg/circuitwright/settings.toml")
        );
        assert_eq!(
            Settings::default_path_in(None, Some(OsStr::new("/home/me"))),
            PathBuf::from("/home/me/.config/circuitwright/settings.toml")
        );
    }
}