//! The keys of the window's commands: the usual ones, but for those the
//! user's settings change.

use std::collections::BTreeMap;

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};

use super::Command;

/// The key of every command that has one.
#[derive(Debug, Clone, PartialEq)]
pub struct Keys(Vec<(Command, Option<KeyboardShortcut>)>);

impl Keys {
    /// The usual keys with the `changes` of the settings, by the commands'
    /// ids, and what is wrong with those. A key that a change gives to one
    /// command is taken from the one that usually has it.
    pub fn new(changes: &BTreeMap<String, String>) -> (Self, Vec<String>) {
        let mut keys = Self(Command::keyed().into_iter().map(|c| (c, c.shortcut())).collect());
        let mut problems = Vec::new();
        let mut wanted = Vec::new();
        for (id, text) in changes {
            let Some(command) = Command::keyed().into_iter().find(|c| c.id() == *id) else {
                problems.push(format!("there is no command `{id}` to give a key"));
                continue;
            };
            match (text.trim().is_empty(), read(text)) {
                (true, _) => wanted.push((command, None)),
                (_, None) => problems.push(format!("`{text}` is not a key")),
                (_, Some(key)) => match refusal(&key) {
                    Some(why) => problems.push(format!("`{text}`: {why}")),
                    None => wanted.push((command, Some(key))),
                },
            }
        }
        // First those without, so that they take nothing from the others.
        wanted.sort_by_key(|(_, key)| key.is_some());
        for (command, key) in wanted {
            keys.set(command, key);
        }
        (keys, problems)
    }

    pub fn of(&self, command: Command) -> Option<KeyboardShortcut> {
        self.0.iter().find(|(known, _)| *known == command)?.1
    }

    /// Gives `command` a key, or none. Returns the command it was taken from.
    pub fn set(&mut self, command: Command, key: Option<KeyboardShortcut>) -> Option<Command> {
        let mut loser = None;
        for (known, held) in &mut self.0 {
            if *known == command {
                *held = key;
            } else if key.is_some() && *held == key {
                *held = None;
                loser = Some(*known);
            }
        }
        loser
    }

    /// What differs from the usual keys, as the settings hold it.
    pub fn changes(&self) -> BTreeMap<String, String> {
        let changed = self.0.iter().filter(|(command, key)| *key != command.shortcut());
        changed.map(|(command, key)| (command.id(), key.as_ref().map(write).unwrap_or_default())).collect()
    }

    /// The commands whose keys were pressed, taking those from the input.
    pub fn pressed(&self, ctx: &egui::Context, may: impl Fn(Command) -> bool) -> Vec<Command> {
        let mut keyed: Vec<(Command, KeyboardShortcut)> =
            self.0.iter().filter_map(|(command, key)| Some((*command, (*key)?))).collect();
        // egui takes Ctrl+Shift+S for Ctrl+S as well: the longer goes first.
        keyed.sort_by_key(|(_, key)| !(key.modifiers.shift || key.modifiers.alt));
        keyed.retain(|(command, key)| {
            may(*command) && ctx.input_mut(|input| input.consume_shortcut(key))
        });
        keyed.into_iter().map(|(command, _)| command).collect()
    }

    /// `text` with the key of `command` behind it, for under the pointer.
    pub fn hint(&self, ctx: &egui::Context, text: &str, command: Command) -> String {
        match self.of(command) {
            Some(key) => format!("{text} ({})", shown(ctx, &key)),
            None => text.into(),
        }
    }
}

/// A key as the window shows it: as is usual on the system.
pub fn shown(ctx: &egui::Context, key: &KeyboardShortcut) -> String {
    let text = ctx.format_shortcut(key);
    [("Comma", ","), ("Period", "."), ("Backslash", "\\")]
        .into_iter()
        .fold(text, |text, (name, sign)| text.replace(name, sign))
}

/// A key as the settings write it, such as `Ctrl+Shift+F12`.
pub fn write(key: &KeyboardShortcut) -> String {
    let mut text = String::new();
    for (held, name) in [
        (key.modifiers.command || key.modifiers.ctrl, "Ctrl+"),
        (key.modifiers.alt, "Alt+"),
        (key.modifiers.shift, "Shift+"),
    ] {
        if held {
            text += name;
        }
    }
    text + match key.logical_key {
        Key::Backslash => "\\",
        Key::Comma => ",",
        Key::Period => ".",
        other => other.name(),
    }
}

pub fn read(text: &str) -> Option<KeyboardShortcut> {
    let mut modifiers = Modifiers::NONE;
    let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
    let name = parts.pop()?;
    for part in parts {
        modifiers = modifiers.plus(match part.to_lowercase().as_str() {
            "ctrl" | "cmd" => Modifiers::COMMAND,
            "alt" => Modifiers::ALT,
            "shift" => Modifiers::SHIFT,
            _ => return None,
        });
    }
    let named = Key::ALL.iter().find(|key| key.name().eq_ignore_ascii_case(name));
    let key = named.copied().or_else(|| Key::from_name(name))?;
    Some(KeyboardShortcut::new(modifiers, key))
}

/// Why no command can have this key, if so.
pub fn refusal(key: &KeyboardShortcut) -> Option<&'static str> {
    let Modifiers { alt, command, .. } = key.modifiers;
    let name = key.logical_key.name();
    let function = name.len() > 1 && name.starts_with('F') && name[1..].parse::<u8>().is_ok();
    if !(alt || command || function) {
        return Some("a key that types or moves needs Ctrl or Alt with it");
    }
    if command && !alt {
        match key.logical_key {
            Key::A | Key::C | Key::V | Key::X | Key::Y | Key::Z => {
                return Some("the text editor needs it");
            }
            Key::Plus | Key::Equals | Key::Minus | Key::Num0 => return Some("it changes the scale"),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(changes: &[(&str, &str)]) -> (Keys, Vec<String>) {
        let changes = changes.iter().map(|(id, key)| (id.to_string(), key.to_string())).collect();
        Keys::new(&changes)
    }

    #[test]
    fn a_key_is_read_as_it_is_written() {
        for text in ["F5", "Ctrl+S", "Ctrl+Shift+F12", "Alt+PageDown", "Ctrl+\\", "Ctrl+,", "Ctrl+Space"] {
            assert_eq!(write(&read(text).unwrap()), text);
        }
        assert_eq!(read(" ctrl + shift + s "), read("Ctrl+Shift+S"));
        assert!(read("Ctrl+").is_none() && read("Hyper+S").is_none() && read("").is_none());
    }

    #[test]
    fn signs_are_shown_as_signs() {
        let ctx = egui::Context::default();
        assert!(shown(&ctx, &read("Ctrl+,").unwrap()).ends_with(','));
    }

    #[test]
    fn every_usual_key_can_be_written_and_read() {
        for command in Command::keyed() {
            let Some(key) = command.shortcut() else { continue };
            assert_eq!(read(&write(&key)), Some(key), "{command:?}");
            assert_eq!(refusal(&key), None, "{command:?}");
        }
    }

    #[test]
    fn no_two_commands_have_one_id() {
        let ids: Vec<String> = Command::keyed().into_iter().map(Command::id).collect();
        let once: std::collections::BTreeSet<&String> = ids.iter().collect();
        assert_eq!(once.len(), ids.len(), "{ids:?}");
        assert!(ids.contains(&"rename".to_string()) && ids.contains(&"show-pcb".to_string()));
    }

    #[test]
    fn a_changed_key_is_taken_from_who_had_it() {
        let (keys, problems) = keys(&[("rename", "F5"), ("save", "")]);
        assert!(problems.is_empty());
        assert_eq!(keys.of(Command::Rename), read("F5"));
        assert_eq!(keys.of(Command::Simulate), None);
        assert_eq!(keys.of(Command::Save), None);
        assert_eq!(keys.of(Command::SaveAll), read("Ctrl+Shift+S"));
    }

    #[test]
    fn what_is_wrong_is_told_and_the_rest_holds() {
        let (keys, problems) = keys(&[("rename", "F6"), ("sing", "F7"), ("save", "Ctrl+Nope"), ("quit", "Q")]);
        assert_eq!(problems.len(), 3, "{problems:?}");
        assert_eq!(keys.of(Command::Rename), read("F6"));
        assert_eq!(keys.of(Command::Save), read("Ctrl+S"));
        assert_eq!(keys.of(Command::Quit), read("Ctrl+Q"));
    }

    #[test]
    fn only_changes_are_kept() {
        let (mut keys, _) = keys(&[]);
        assert!(keys.changes().is_empty());
        assert_eq!(keys.set(Command::Rename, read("F5")), Some(Command::Simulate));
        let changes = keys.changes();
        assert_eq!(changes["rename"], "F5");
        assert_eq!(changes["simulate"], "");
        assert_eq!(Keys::new(&changes).0, keys);
        // The usual key again, which nobody else has: no change.
        keys.set(Command::Rename, read("F2"));
        keys.set(Command::Simulate, read("F5"));
        assert!(keys.changes().is_empty());
    }

    #[test]
    fn keys_that_type_or_edit_are_refused() {
        for text in ["Q", "Shift+Q", "Enter", "Ctrl+C", "Ctrl+Z", "Ctrl+Shift+Z", "Escape"] {
            assert!(refusal(&read(text).unwrap()).is_some(), "{text}");
        }
        for text in ["F9", "Ctrl+B", "Alt+Q", "Shift+F2"] {
            assert_eq!(refusal(&read(text).unwrap()), None, "{text}");
        }
    }
}
