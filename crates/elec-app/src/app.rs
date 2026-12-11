//! The egui window over the shell: it feeds keys to the shell and draws
//! [`elec_app::view::ui`] every frame.

use eframe::egui;
use egui::{Event, Key as EguiKey, Modifiers, ViewportCommand};

use elec_app::key::Key;
use elec_app::shell::Shell;
use elec_app::view::ui;

/// The window's minimum size in logical pixels.
const INNER_SIZE: [f32; 2] = [1200.0, 800.0];

/// Shows the shell in a window until the user quits.
pub fn run(title: String, shell: Shell) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size(INNER_SIZE),
        ..Default::default()
    };
    eframe::run_native(
        &title,
        options,
        Box::new(|_cc| {
            Ok(Box::new(App {
                shell,
                last_autosave: None,
            }))
        }),
    )
}

/// The window: a canvas, a status line and, over them, the palette or help.
struct App {
    shell: Shell,
    /// Window time of the last autosave, so frames in between do nothing.
    last_autosave: Option<f64>,
}

/// How long the window waits between two autosaves, in seconds.
const AUTOSAVE_PERIOD: f64 = 60.0;

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.autosave(ctx);
        self.keys(ctx);
        ui(&mut self.shell, ctx);
    }
}

impl App {
    /// Autosaves the shell every [`AUTOSAVE_PERIOD`] of window time, a
    /// save at most, the last one remembered so frames in between do
    /// nothing.
    fn autosave(&mut self, ctx: &egui::Context) {
        let time = ctx.input(|i| i.time);
        if self
            .last_autosave
            .is_none_or(|last| time - last >= AUTOSAVE_PERIOD)
        {
            self.shell.autosave_tick(elec_app::autosave::now());
            self.last_autosave = Some(time);
        }
    }

    /// Feeds every key press of this frame to the shell.
    fn keys(&mut self, ctx: &egui::Context) {
        let events: Vec<Event> = ctx.input(|i| i.events.clone());
        let quit = events.iter().any(|event| {
            translate(event).is_some_and(|key| {
                let action = self.shell.key(key);
                action.is_some() && self.shell.wants_quit()
            })
        });
        if quit {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }
}

/// The shell key of a window event, if it is one the shell knows.
///
/// Key presses become [`Key::Enter`] and the other named keys, or `Ctrl+K`
/// with Ctrl held. Printable characters come as text events, which already
/// heed the keyboard layout (`?` is `Shift+/` on a US layout).
fn translate(event: &Event) -> Option<Key> {
    match event {
        Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => {
            let key = *key;
            match key {
                EguiKey::Enter | EguiKey::Tab if *modifiers == Modifiers::NONE => Some(Key::Enter),
                EguiKey::Escape => Some(Key::Escape),
                EguiKey::Backspace => Some(Key::Backspace),
                EguiKey::ArrowUp => Some(Key::ArrowUp),
                EguiKey::ArrowDown => Some(Key::ArrowDown),
                _ if modifiers.ctrl && !modifiers.alt => {
                    let name = format!("{key:?}");
                    let letter = name.chars().next()?;
                    if letter.is_ascii_alphabetic() && name.len() == 1 {
                        Some(Key::Ctrl(letter.to_ascii_lowercase()))
                    } else {
                        None
                    }
                }
                _ => None,
            }
        }
        Event::Text(text) => Key::from_text(text),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(key: EguiKey, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    #[test]
    fn named_keys_translate() {
        assert_eq!(
            translate(&key(EguiKey::Enter, Modifiers::NONE)),
            Some(Key::Enter)
        );
        assert_eq!(
            translate(&key(EguiKey::Escape, Modifiers::NONE)),
            Some(Key::Escape)
        );
        assert_eq!(
            translate(&key(EguiKey::Backspace, Modifiers::NONE)),
            Some(Key::Backspace)
        );
        assert_eq!(
            translate(&key(EguiKey::ArrowUp, Modifiers::NONE)),
            Some(Key::ArrowUp)
        );
        assert_eq!(
            translate(&key(EguiKey::ArrowDown, Modifiers::NONE)),
            Some(Key::ArrowDown)
        );
    }

    #[test]
    fn ctrl_letters_translate() {
        assert_eq!(
            translate(&key(EguiKey::K, Modifiers::CTRL)),
            Some(Key::Ctrl('k'))
        );
        assert_eq!(
            translate(&key(EguiKey::Q, Modifiers::CTRL)),
            Some(Key::Ctrl('q'))
        );
        assert_eq!(
            translate(&key(EguiKey::K, Modifiers::CTRL | Modifiers::ALT)),
            None
        );
        assert_eq!(translate(&key(EguiKey::Enter, Modifiers::CTRL)), None);
        assert_eq!(translate(&key(EguiKey::F1, Modifiers::CTRL)), None);
    }

    #[test]
    fn text_and_releases_translate() {
        assert_eq!(translate(&Event::Text("?".into())), Some(Key::Char('?')));
        assert_eq!(translate(&Event::Text("b".into())), Some(Key::Char('b')));
        assert_eq!(
            translate(&Event::Key {
                key: EguiKey::Enter,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers: Modifiers::NONE
            }),
            None
        );
        assert_eq!(translate(&Event::Copy), None);
    }

    #[test]
    fn a_plain_letter_is_left_to_the_text_event() {
        assert_eq!(translate(&key(EguiKey::K, Modifiers::NONE)), None);
    }
}
