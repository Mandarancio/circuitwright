//! Keys as the shell sees them, independent of any windowing toolkit.

use std::fmt;

/// A key press, with the modifiers the shell cares about.
///
/// The window translates its toolkit's events into these; the keymap reads
/// them from `keymap.toml` with [`Key::parse`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// A printable character without modifiers, such as `?`.
    Char(char),
    /// Ctrl plus a printable character, such as `Ctrl+K`.
    Ctrl(char),
    Enter,
    Escape,
    Backspace,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
}

impl Key {
    /// The single character typed, if `text` is one printable character.
    pub fn from_text(text: &str) -> Option<Self> {
        let mut chars = text.chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if !c.is_control() => Some(Self::Char(c)),
            _ => None,
        }
    }

    /// The key as spelled in a keymap file, e.g. `Ctrl+K`, `?`, `Esc`, `Up`.
    ///
    /// Named keys also answer to their long names (`Escape`, `ArrowUp`) and
    /// `Ctrl+k` to any capitalisation. The named keys win over the character
    /// rule, so `↑` is the arrow, not the character.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(letter) = text
            .strip_prefix("Ctrl+")
            .or_else(|| text.strip_prefix("ctrl+"))
        {
            let letter = letter.chars().collect::<Vec<_>>();
            return match letter[..] {
                [c] if c.is_ascii_alphabetic() => Some(Self::Ctrl(c.to_ascii_lowercase())),
                _ => None,
            };
        }
        if let Some(key) = match text {
            "Enter" | "Tab" => Some(Self::Enter),
            "Esc" | "Escape" => Some(Self::Escape),
            "Backspace" => Some(Self::Backspace),
            "Up" | "ArrowUp" | "↑" => Some(Self::ArrowUp),
            "Down" | "ArrowDown" | "↓" => Some(Self::ArrowDown),
            "Left" | "ArrowLeft" | "←" => Some(Self::ArrowLeft),
            "Right" | "ArrowRight" | "→" => Some(Self::ArrowRight),
            _ => None,
        } {
            return Some(key);
        }
        Self::from_text(text)
    }

    /// How the key is written in the help overlay, e.g. `Ctrl+K`.
    pub fn label(&self) -> String {
        match self {
            Self::Char(c) => c.to_string(),
            Self::Ctrl(c) => format!("Ctrl+{}", c.to_ascii_uppercase()),
            Self::Enter => "Enter".to_string(),
            Self::Escape => "Esc".to_string(),
            Self::Backspace => "Backspace".to_string(),
            Self::ArrowUp => "↑".to_string(),
            Self::ArrowDown => "↓".to_string(),
            Self::ArrowLeft => "←".to_string(),
            Self::ArrowRight => "→".to_string(),
        }
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_written_as_on_the_keyboard() {
        assert_eq!(Key::Ctrl('k').label(), "Ctrl+K");
        assert_eq!(Key::Char('?').label(), "?");
        assert_eq!(Key::Escape.label(), "Esc");
        assert_eq!(Key::ArrowDown.label(), "↓");
        assert_eq!(Key::ArrowLeft.label(), "←");
        assert_eq!(Key::ArrowRight.label(), "→");
    }

    #[test]
    fn text_becomes_a_character_key() {
        assert_eq!(Key::from_text("?"), Some(Key::Char('?')));
        assert_eq!(Key::from_text("ab"), None);
        assert_eq!(Key::from_text("\u{7f}"), None);
        assert_eq!(Key::from_text(""), None);
    }

    #[test]
    fn every_key_spelled_as_in_help_parses_back() {
        let keys = [
            Key::Char('b'),
            Key::Char('?'),
            Key::Char(':'),
            Key::Ctrl('k'),
            Key::Enter,
            Key::Escape,
            Key::Backspace,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
        ];
        for key in keys {
            assert_eq!(Key::parse(&key.label()), Some(key), "{}", key.label());
        }
    }

    #[test]
    fn keys_accept_their_long_names_and_reject_the_rest() {
        assert_eq!(Key::parse("Ctrl+K"), Some(Key::Ctrl('k')));
        assert_eq!(Key::parse("ctrl+k "), Some(Key::Ctrl('k')));
        assert_eq!(Key::parse("Escape"), Some(Key::Escape));
        assert_eq!(Key::parse("ArrowDown"), Some(Key::ArrowDown));
        assert_eq!(Key::parse("Left"), Some(Key::ArrowLeft));
        assert_eq!(Key::parse("→"), Some(Key::ArrowRight));
        assert_eq!(Key::parse("Ctrl+K+Q"), None);
        assert_eq!(Key::parse("Ctrl+1"), None);
        assert_eq!(Key::parse("Shift+?"), None);
        assert_eq!(Key::parse("F1"), None);
        assert_eq!(Key::parse(""), None);
    }
}
