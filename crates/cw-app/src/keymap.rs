//! The keymap: which key runs which action in each context, as data.
//!
//! The keys come from `~/.config/circuitwright/keymap.toml`, or from the built-in
//! vim-like defaults when that file is missing:
//!
//! ```toml
//! [global]
//! "Ctrl+K" = "palette.open"
//! "?" = "help.toggle"
//!
//! [schematic]
//! "b" = "project.show_boards"
//! "h" = "canvas.pan_left"
//! ```
//!
//! A context's key wins over the same key in `global`; the other `global`
//! keys apply everywhere.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use crate::action::Action;
use crate::key::Key;
use crate::shell::Binding;

/// Where the user's attention is. The active context decides what keys do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Context {
    /// Keys that apply in every other context too.
    Global,
    /// The schematic editor.
    #[default]
    Schematic,
    /// The board editor.
    Pcb,
    /// The plotter.
    Plotter,
}

impl Context {
    /// Every context, as the keymap file names them.
    pub const ALL: [Context; 4] = [
        Context::Global,
        Context::Schematic,
        Context::Pcb,
        Context::Plotter,
    ];

    /// How the context is spelled in the keymap file.
    pub fn id(self) -> &'static str {
        match self {
            Context::Global => "global",
            Context::Schematic => "schematic",
            Context::Pcb => "pcb",
            Context::Plotter => "plotter",
        }
    }

    /// The context a keymap file names, if it is one.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|context| context.id() == id)
    }

    fn index(self) -> usize {
        Self::ALL
            .iter()
            .position(|context| *context == self)
            .expect("a context is in ALL")
    }
}

/// The built-in, vim-like keys, in the keymap file's own format.
pub const DEFAULT: &str = r#"[global]
"Ctrl+K" = "palette.open"
":" = "palette.open"
"?" = "help.toggle"
"q" = "app.quit"
"Ctrl+Q" = "app.quit"

[schematic]
"b" = "project.show_boards"
# the canvas: vim's keys, and the arrows, scroll a fifth of the canvas
"h" = "canvas.pan_left"
"j" = "canvas.pan_down"
"k" = "canvas.pan_up"
"l" = "canvas.pan_right"
"Left" = "canvas.pan_left"
"Down" = "canvas.pan_down"
"Up" = "canvas.pan_up"
"Right" = "canvas.pan_right"
"+" = "canvas.zoom_in"
"=" = "canvas.zoom_in"
"-" = "canvas.zoom_out"
    "f" = "canvas.zoom_fit"
    "u" = "edit.undo"
    "U" = "edit.redo"
    "a" = "select.all"
    "Escape" = "select.clear"
    "r" = "autosave.recover"
    "R" = "autosave.discard"
    # selection edits: Ctrl+N/E/S/Y nudge the selection one grid step
    # (up/down/left/right), e opens the property editor, E duplicates,
    # x deletes, m mirrors about X, w/w rotates, p opens the symbol
    # chooser, Enter places it
    "Ctrl+N" = "edit.nudge_up"
    "Ctrl+E" = "edit.nudge_down"
    "Ctrl+S" = "edit.nudge_left"
    "Ctrl+Y" = "edit.nudge_right"
    "e" = "edit.properties"
    "E" = "edit.duplicate"
    "x" = "edit.delete_selection"
    "m" = "edit.mirror_selected_x"
    "w" = "edit.rotate_selected"
    "W" = "edit.rotate_selected_back"
    "p" = "symbol.choose"
    "Enter" = "symbol.place"
    "d" = "wire.start"
    "Ctrl+L" = "label.local"
    "Ctrl+G" = "label.global"
    "Ctrl+P" = "label.power"
[pcb]
    "b" = "project.show_boards"

[plotter]
"b" = "project.show_boards"
"#;

/// The keymap file under the user's configuration directory.
pub const FILE: &str = "circuitwright/keymap.toml";

/// The keys of every context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    contexts: [BTreeMap<Key, Action>; Context::ALL.len()],
}

impl Default for Keymap {
    /// The built-in vim-like keys.
    fn default() -> Self {
        Self::vim_like()
    }
}

impl FromStr for Keymap {
    type Err = KeymapError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text)
    }
}

impl Keymap {
    /// The built-in vim-like single-key defaults.
    pub fn vim_like() -> Self {
        Self::parse(DEFAULT).expect("the built-in keymap is valid")
    }

    /// The keymap as the text of a file spells it: a table per context, each
    /// mapping a key to an action identifier.
    pub fn parse(text: &str) -> Result<Self, KeymapError> {
        let raw: BTreeMap<String, BTreeMap<String, String>> =
            toml::from_str(text).map_err(KeymapError::Parse)?;
        Self::from_raw(&raw)
    }

    /// The keymap as a file spells it: a table per context, each mapping a
    /// key to an action identifier.
    pub fn from_raw(raw: &BTreeMap<String, BTreeMap<String, String>>) -> Result<Self, KeymapError> {
        let mut contexts: [BTreeMap<Key, Action>; Context::ALL.len()] = Default::default();
        for (name, table) in raw {
            let context =
                Context::from_id(name).ok_or_else(|| KeymapError::UnknownContext(name.clone()))?;
            let map = &mut contexts[context.index()];
            for (key, id) in table {
                let key = Key::parse(key).ok_or_else(|| KeymapError::UnknownKey {
                    context: context.id(),
                    key: key.clone(),
                })?;
                let action = Action::from_id(id).ok_or_else(|| KeymapError::UnknownAction {
                    context: context.id(),
                    key: key.to_string(),
                    id: id.clone(),
                })?;
                if map.insert(key, action).is_some() {
                    return Err(KeymapError::DuplicateKey {
                        context: context.id(),
                        key: key.to_string(),
                    });
                }
            }
        }
        Ok(Self { contexts })
    }

    /// The keymap the application starts with: the file at
    /// [`Keymap::default_path`], or the defaults when there is none.
    pub fn load() -> Result<Self, KeymapError> {
        Self::load_from(&Self::default_path())
    }

    /// The keymap in `path`, or the defaults when the file is missing.
    pub fn load_from(path: &Path) -> Result<Self, KeymapError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::vim_like());
            }
            Err(error) => {
                return Err(KeymapError::Io {
                    path: path.to_path_buf(),
                    source: error,
                });
            }
        };
        let keymap = Self::parse(&text).map_err(|error| KeymapError::InFile {
            path: path.to_path_buf(),
            error: Box::new(error),
        })?;
        Ok(keymap)
    }

    /// `$XDG_CONFIG_HOME/circuitwright/keymap.toml`, or under `~/.config` when
    /// that variable is not set.
    pub fn default_path() -> PathBuf {
        Self::default_path_in(
            std::env::var_os("XDG_CONFIG_HOME").as_deref(),
            std::env::var_os("HOME").as_deref(),
        )
    }

    /// [`Keymap::default_path`] with the environment given, for tests.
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

    /// The action `key` runs in `context`: the context's own binding, or
    /// else the one in `global`.
    pub fn get(&self, context: Context, key: Key) -> Option<Action> {
        self.contexts[context.index()]
            .get(&key)
            .or_else(|| self.contexts[Context::Global.index()].get(&key))
            .copied()
    }

    /// The first key that runs `action` in `context`: one of the context's
    /// own, or else one of `global`.
    pub fn key_of(&self, context: Context, action: Action) -> Option<Key> {
        self.contexts[context.index()]
            .iter()
            .chain(self.contexts[Context::Global.index()].iter())
            .find(|(_, bound)| **bound == action)
            .map(|(key, _)| *key)
    }

    /// The keys that work in `context`: its own, then those of `global`
    /// it does not shadow.
    pub fn bindings(&self, context: Context) -> Vec<Binding> {
        let mut bindings: Vec<Binding> = self.bindings_of(context);
        if context != Context::Global {
            let keys: Vec<Key> = bindings.iter().map(|binding| binding.key).collect();
            bindings.extend(
                self.bindings_of(Context::Global)
                    .into_iter()
                    .filter(|binding| !keys.contains(&binding.key)),
            );
        }
        bindings
    }

    /// Every binding, by context.
    pub fn entries(&self) -> impl Iterator<Item = (Context, Key, Action)> + '_ {
        Context::ALL.into_iter().flat_map(|context| {
            self.contexts[context.index()]
                .iter()
                .map(move |(key, action)| (context, *key, *action))
        })
    }

    fn bindings_of(&self, context: Context) -> Vec<Binding> {
        self.contexts[context.index()]
            .iter()
            .map(|(key, action)| Binding {
                key: *key,
                action: *action,
                description: action.description(),
            })
            .collect()
    }
}

/// Why a keymap could not be read.
#[derive(Debug)]
pub enum KeymapError {
    /// The file could not be read.
    Io {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file exists but is not a keymap.
    InFile {
        path: PathBuf,
        error: Box<KeymapError>,
    },
    /// The file is not valid TOML, or not a table of tables of strings.
    Parse(toml::de::Error),
    /// A table names no context.
    UnknownContext(String),
    /// A key is not spelled as a key.
    UnknownKey { context: &'static str, key: String },
    /// An action identifier names no action a key can be bound to.
    UnknownAction {
        context: &'static str,
        key: String,
        id: String,
    },
    /// Two spellings of one key in the same context, such as `Esc` and
    /// `Escape`.
    DuplicateKey { context: &'static str, key: String },
}

impl KeymapError {
    /// A short, stable identifier.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Io { .. } => "keymap.io",
            Self::InFile { .. } => "keymap.file",
            Self::Parse(_) => "keymap.parse",
            Self::UnknownContext(_) => "keymap.context",
            Self::UnknownKey { .. } => "keymap.key",
            Self::UnknownAction { .. } => "keymap.action",
            Self::DuplicateKey { .. } => "keymap.duplicate",
        }
    }
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::InFile { path, error } => write!(f, "{}: {error}", path.display()),
            Self::Parse(error) => write!(f, "not a keymap: {error}"),
            Self::UnknownContext(name) => write!(f, "no context named {name:?}"),
            Self::UnknownKey { context, key } => write!(f, "[{context}]: not a key: {key:?}"),
            Self::UnknownAction { context, key, id } => {
                write!(f, "[{context}]: {key:?}: no action named {id:?}")
            }
            Self::DuplicateKey { context, key } => {
                write!(f, "[{context}]: {key:?} is bound more than once")
            }
        }
    }
}

impl std::error::Error for KeymapError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::InFile { error, .. } => Some(error.as_ref()),
            Self::Parse(error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("cw-keymap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn the_defaults_are_vim_like_single_keys() {
        let keymap = Keymap::vim_like();
        assert_eq!(
            keymap.get(Context::Global, Key::Ctrl('k')),
            Some(Action::OpenPalette)
        );
        assert_eq!(
            keymap.get(Context::Global, Key::Char(':')),
            Some(Action::OpenPalette)
        );
        assert_eq!(
            keymap.get(Context::Global, Key::Char('?')),
            Some(Action::ToggleHelp)
        );
        assert_eq!(
            keymap.get(Context::Global, Key::Char('q')),
            Some(Action::Quit)
        );
        assert_eq!(
            keymap.get(Context::Global, Key::Ctrl('q')),
            Some(Action::Quit)
        );
        for context in [Context::Schematic, Context::Pcb, Context::Plotter] {
            assert_eq!(
                keymap.get(context, Key::Char('b')),
                Some(Action::ShowBoards),
                "{}",
                context.id()
            );
        }
        assert_eq!(
            keymap.get(Context::Global, Key::Char('b')),
            None,
            "the defaults bind `b` per context only"
        );
    }

    #[test]
    fn the_schematic_canvas_scrolls_with_vim_keys_and_the_arrows_and_zooms() {
        let keymap = Keymap::vim_like();
        for (key, action) in [
            (Key::Char('h'), Action::PanLeft),
            (Key::ArrowLeft, Action::PanLeft),
            (Key::Char('j'), Action::PanDown),
            (Key::ArrowDown, Action::PanDown),
            (Key::Char('k'), Action::PanUp),
            (Key::ArrowUp, Action::PanUp),
            (Key::Char('l'), Action::PanRight),
            (Key::ArrowRight, Action::PanRight),
            (Key::Char('+'), Action::ZoomIn),
            (Key::Char('='), Action::ZoomIn),
            (Key::Char('-'), Action::ZoomOut),
            (Key::Char('f'), Action::ZoomFit),
        ] {
            assert_eq!(keymap.get(Context::Schematic, key), Some(action), "{key}");
            // the canvas keys are the schematic's own, not global
            assert_eq!(keymap.get(Context::Pcb, key), None, "pcb {key}");
        }
        // the arrow keys are the palette's, in the palette: nothing else of
        // the schematic is bound there
        let palette_keys: Vec<Key> = crate::shell::overlay_bindings(crate::shell::Mode::Palette)
            .iter()
            .map(|b| b.key)
            .collect();
        assert_eq!(palette_keys.len(), 5);
    }

    #[test]
    fn every_palette_action_has_a_default_key_and_every_default_key_resolves() {
        let keymap = Keymap::vim_like();
        let bound: Vec<Action> = keymap.entries().map(|(_, _, action)| action).collect();
        // The palette's own keys are the overlay's, fixed; what the palette
        // offers must be reachable by a key of the keymap.
        for (action, _, _) in Action::palette_entries() {
            assert!(bound.contains(action), "{} has no default key", action.id());
        }
        for (context, key, action) in keymap.entries() {
            assert_eq!(
                Action::from_id(action.id()),
                Some(action),
                "{} {key}",
                context.id()
            );
            assert_eq!(
                Key::parse(&key.label()),
                Some(key),
                "{} {key}",
                context.id()
            );
        }
    }

    #[test]
    fn a_context_wins_over_global_and_other_global_keys_still_apply() {
        let keymap = Keymap::parse(
            r#"[global]
"b" = "app.quit"
"?" = "help.toggle"
[schematic]
"b" = "project.show_boards"
"#,
        )
        .unwrap();
        assert_eq!(
            keymap.get(Context::Schematic, Key::Char('b')),
            Some(Action::ShowBoards)
        );
        assert_eq!(
            keymap.get(Context::Pcb, Key::Char('b')),
            Some(Action::Quit),
            "no pcb table: global applies"
        );
        assert_eq!(
            keymap.get(Context::Schematic, Key::Char('?')),
            Some(Action::ToggleHelp)
        );

        let keys: Vec<Key> = keymap
            .bindings(Context::Schematic)
            .into_iter()
            .map(|binding| binding.key)
            .collect();
        assert_eq!(
            keys,
            [Key::Char('b'), Key::Char('?')],
            "the context's key, then the global ones it does not shadow"
        );
        assert_eq!(keymap.bindings(Context::Global).len(), 2);
        assert_eq!(
            keymap.key_of(Context::Schematic, Action::ShowBoards),
            Some(Key::Char('b'))
        );
        assert_eq!(keymap.key_of(Context::Pcb, Action::ShowBoards), None);
        assert_eq!(
            keymap.key_of(Context::Pcb, Action::Quit),
            Some(Key::Char('b')),
            "found in global"
        );
    }

    #[test]
    fn an_unknown_action_is_an_error() {
        let error = Keymap::parse("[schematic]\n\"b\" = \"project.no_boards\"\n").unwrap_err();
        assert!(matches!(error, KeymapError::UnknownAction { .. }));
        assert_eq!(error.code(), "keymap.action");
        assert_eq!(
            error.to_string(),
            "[schematic]: \"b\": no action named \"project.no_boards\""
        );

        let error = Keymap::parse("[global]\n\"x\" = \"palette.type\"\n").unwrap_err();
        assert!(
            matches!(error, KeymapError::UnknownAction { .. }),
            "palette.type carries the typed character and cannot be bound"
        );
    }

    #[test]
    fn a_duplicate_key_in_one_context_is_an_error() {
        let error = Keymap::parse("[palette]\n\"Esc\" = \"close\"\n\"Escape\" = \"help.toggle\"\n")
            .unwrap_err();
        assert!(matches!(error, KeymapError::UnknownContext(_)));
        assert_eq!(error.code(), "keymap.context");

        let error = Keymap::parse("[pcb]\n\"Esc\" = \"close\"\n\"Escape\" = \"help.toggle\"\n")
            .unwrap_err();
        assert!(matches!(error, KeymapError::DuplicateKey { .. }));
        assert_eq!(error.code(), "keymap.duplicate");
        assert_eq!(error.to_string(), "[pcb]: \"Esc\" is bound more than once");

        // The same key in two contexts is fine.
        Keymap::parse("[pcb]\n\"q\" = \"app.quit\"\n[plotter]\n\"q\" = \"app.quit\"\n").unwrap();
    }

    #[test]
    fn an_unknown_key_or_context_is_an_error() {
        let error =
            Keymap::parse("[schematic]\n\"Shift+B\" = \"project.show_boards\"\n").unwrap_err();
        assert!(matches!(error, KeymapError::UnknownKey { .. }));
        assert_eq!(error.code(), "keymap.key");

        let error = Keymap::parse("[palette]\n\"q\" = \"app.quit\"\n").unwrap_err();
        assert!(matches!(error, KeymapError::UnknownContext(_)));

        let error = Keymap::parse("not toml [").unwrap_err();
        assert_eq!(error.code(), "keymap.parse");
        assert_eq!(
            Keymap::parse("").unwrap().entries().count(),
            0,
            "an empty file binds nothing"
        );
    }

    #[test]
    fn a_missing_file_is_the_defaults_and_a_file_is_loaded() {
        let dir = scratch();
        let path = dir.join("keymap.toml");

        let keymap = Keymap::load_from(&path).unwrap();
        assert_eq!(keymap, Keymap::vim_like());
        assert_eq!(keymap, Keymap::default());

        std::fs::write(&path, "[global]\n\"x\" = \"app.quit\"\n").unwrap();
        let keymap = Keymap::load_from(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            keymap.get(Context::Plotter, Key::Char('x')),
            Some(Action::Quit)
        );
        assert_eq!(
            keymap.get(Context::Global, Key::Char('q')),
            None,
            "the file replaces the defaults"
        );
    }

    #[test]
    fn a_bad_file_names_the_file() {
        let dir = scratch();
        let path = dir.join("keymap.toml");
        std::fs::write(&path, "[global]\n\"x\" = \"no.action\"\n").unwrap();
        let error = Keymap::load_from(&path).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(error.code(), "keymap.file");
        assert!(
            error
                .to_string()
                .starts_with(&format!("{}: ", path.display())),
            "{}",
            error
        );
        assert!(error.to_string().contains("no action named \"no.action\""));
    }

    #[test]
    fn the_default_path_follows_xdg_or_the_home_directory() {
        use std::ffi::OsStr;
        assert_eq!(
            Keymap::default_path_in(Some(OsStr::new("/xdg")), Some(OsStr::new("/home/me"))),
            Path::new("/xdg").join(FILE)
        );
        assert_eq!(
            Keymap::default_path_in(None, Some(OsStr::new("/home/me"))),
            Path::new("/home/me/.config").join(FILE)
        );
        assert_eq!(
            Keymap::default_path_in(Some(OsStr::new("")), Some(OsStr::new("/home/me"))),
            Path::new("/home/me/.config").join(FILE),
            "an empty XDG_CONFIG_HOME is not set"
        );
        assert_eq!(FILE, "circuitwright/keymap.toml");
    }
}
