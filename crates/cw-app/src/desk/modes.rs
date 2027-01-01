//! The modes of Vim and Helix in the code editor: takes the keys before the
//! text field sees them, and shows the mode.

use eframe::egui::{self, Color32, Event, FontId, Id, Key as EguiKey, Modifiers, Ui, pos2};
use egui::text::{CCursor, CCursorRange};

use super::command::Command;
use super::helper::Helper;
use crate::modal::{Act, Key, Modal, Mode, Style};
use crate::theme;
use crate::workbench::Workbench;

#[derive(Debug, Default)]
pub struct Modes {
    modal: Modal,
    /// The editor in use and its file.
    at: Option<(Id, Option<std::path::PathBuf>)>,
    /// The cursor and the other end as the text field was given them.
    given: Option<(usize, usize)>,
}

impl Modes {
    pub fn set_style(&mut self, style: Style) {
        if self.modal.style() != style {
            self.modal.set_style(style);
            (self.at, self.given) = (None, None);
        }
    }

    /// Whether there are modes at all.
    pub fn on(&self) -> bool {
        self.modal.style() != Style::Standard
    }

    #[cfg(test)]
    pub fn mode(&self) -> Mode {
        self.modal.mode()
    }

    /// The character the block cursor of this editor is on, where the text
    /// field's own cursor will not do.
    pub fn block(&self, editor: Id) -> Option<usize> {
        let here = self.at.as_ref().is_some_and(|at| at.0 == editor);
        (self.on() && here && self.modal.mode() != Mode::Insert).then(|| self.modal.cursor())
    }

    /// The cursor of an editor was put on a character by something else than
    /// a key.
    pub fn moved(&mut self, editor: Id, text: &str, index: usize) {
        if self.on() && self.at.as_ref().is_some_and(|at| at.0 == editor) {
            self.modal.follow(text, index, index);
            self.given = None;
        }
    }

    /// Takes the keys of this frame that are not for typing. Returns whether
    /// there were any.
    pub fn keys(
        &mut self,
        ui: &Ui,
        editor: Id,
        workbench: &mut Workbench,
        helper: &mut Helper,
        commands: &mut Vec<Command>,
    ) -> bool {
        if !self.on() || !ui.memory(|memory| memory.has_focus(editor)) {
            return false;
        }
        if self.at.as_ref().is_none_or(|at| at.0 != editor) {
            if self.at.as_ref().is_some_and(|at| at.1 != workbench.open_file) {
                self.modal.restart();
            }
            self.at = Some((editor, workbench.open_file.clone()));
            self.given = None;
        }
        self.modal.note = workbench.open_file.as_deref().and_then(cw_code::language_of).map(|language| language.comment);
        let mut state = egui::TextEdit::load_state(ui.ctx(), editor).unwrap_or_default();
        let range = state.cursor.char_range().unwrap_or_default();
        let has = (range.primary.index, range.secondary.index);
        if self.given != Some(has) || !self.modal.knows(&workbench.buffer) {
            self.modal.follow(&workbench.buffer, has.0, has.1);
        }

        let events = ui.input_mut(|input| std::mem::take(&mut input.events));
        // What is typed before Escape in the same frame comes before it.
        let mut leaves = events.iter().filter(|event| key_of(event) == Some(Key::Escape)).count();
        let mut rest = Vec::new();
        let mut any = false;
        let before = workbench.buffer.clone();
        // A letter with Alt comes as a key and as a text.
        let mut twice = false;
        for event in events {
            if std::mem::take(&mut twice) && matches!(event, Event::Text(_)) {
                continue;
            }
            let Some(key) = key_of(&event) else {
                // Of the keys only what a letter is written with is left.
                let stray = matches!(event, Event::Key { pressed: true, .. } | Event::Text(_));
                if self.modal.types() || !stray {
                    rest.push(event);
                }
                continue;
            };
            leaves -= usize::from(key == Key::Escape);
            if self.modal.types() && key != Key::Escape {
                if leaves > 0 {
                    self.modal.type_key(key, &mut workbench.buffer);
                    any = true;
                } else {
                    rest.push(event);
                }
                continue;
            }
            // Copying as everywhere, but for Helix, which has another use.
            if matches!(event, Event::Copy) && self.modal.style() != Style::Helix {
                rest.push(event);
                continue;
            }
            any = true;
            twice = matches!(key, Key::Alt(_));
            helper.close_list();
            let acts = self.modal.key(key, &mut workbench.buffer);
            for act in acts {
                self.act(act, ui, workbench, commands);
            }
        }
        ui.input_mut(|input| input.events = rest);
        if workbench.buffer != before {
            workbench.refresh();
        }
        if any {
            let (from, to) = self.modal.selection();
            let backward = from != to && self.modal.cursor() == from && to > from + 1;
            let (primary, secondary) = match from == to {
                true => (self.modal.cursor(), self.modal.cursor()),
                false if backward => (from, to),
                false => (to, from),
            };
            let [primary, secondary] = [primary, secondary].map(CCursor::new);
            let range = CCursorRange { primary, secondary, h_pos: None };
            self.given = Some((primary.index, secondary.index));
            state.cursor.set_char_range(Some(range));
            state.store(ui.ctx(), editor);
        } else {
            self.given = Some(has);
        }
        any
    }

    /// To be told once the text field is drawn: Escape is the editor's, not
    /// the way out of the field.
    pub fn shown(&mut self, ui: &Ui, editor: Id, rows: usize) {
        if self.on() {
            self.modal.page = rows;
            let filter = egui::EventFilter {
                tab: true,
                horizontal_arrows: true,
                vertical_arrows: true,
                escape: true,
            };
            ui.memory_mut(|memory| memory.set_focus_lock_filter(editor, filter));
        }
    }

    fn act(
        &self,
        act: Act,
        ui: &Ui,
        workbench: &mut Workbench,
        commands: &mut Vec<Command>,
    ) {
        commands.push(match act {
            Act::Save => Command::Save,
            Act::SaveAll => Command::SaveAll,
            Act::Quit => Command::Quit,
            Act::Format => Command::Format,
            Act::Definition => Command::GoToDefinition,
            Act::Uses => Command::FindUses,
            Act::Rename => Command::Rename,
            Act::Palette => Command::Palette,
            Act::Files => Command::OpenFile,
            Act::Buffers => Command::SwitchFile,
            Act::Copy(text) => return ui.ctx().copy_text(text),
            Act::Say(text) => {
                workbench.message = Some(text);
                return;
            }
        });
    }

    /// Draws the line below the text: the mode, and the command being typed.
    pub fn line(&self, ui: &mut Ui, editor: Id) {
        let rect = ui.max_rect();
        let painter = ui.painter();
        painter.rect_filled(rect, 0.0, theme::HEADER);
        if self.at.as_ref().is_some_and(|at| at.0 != editor) {
            return;
        }
        let y = rect.center().y;
        let colour = match self.modal.mode() {
            Mode::Normal => theme::ACCENT,
            Mode::Insert => theme::GOOD,
            Mode::Visual | Mode::Lines => theme::PICKED,
        };
        let font = FontId::monospace(11.0);
        let name = painter.layout_no_wrap(self.modal.name().into(), font, Color32::BLACK);
        let mut chip = rect;
        chip.set_width(name.size().x + 16.0);
        painter.rect_filled(chip, 0.0, colour);
        let middle = chip.center() - name.size() / 2.0;
        painter.galley(middle, name, Color32::BLACK);
        let mut pending = self.modal.pending();
        if self.modal.writes_line() {
            pending.push('▏');
        }
        let at = pos2(chip.right() + 10.0, y);
        let align = egui::Align2::LEFT_CENTER;
        painter.text(at, align, pending, FontId::monospace(12.5), theme::TEXT);
    }
}

/// The key an event stands for. Letters come as text, so that they are those
/// of the user's keyboard.
fn key_of(event: &Event) -> Option<Key> {
    match event {
        Event::Text(text) => {
            let mut letters = text.chars();
            letters.next().filter(|_| letters.next().is_none()).map(Key::Char)
        }
        Event::Copy => Some(Key::Ctrl('c')),
        Event::Key { key, pressed: true, modifiers, .. } => {
            let bare = Modifiers { shift: false, ..*modifiers }.is_none();
            let name = key.name();
            let letter = name.chars().next().filter(|c| name.len() == 1 && c.is_ascii_alphabetic());
            match (key, letter) {
                (EguiKey::OpenBracket, _) if modifiers.ctrl => Some(Key::Escape),
                (EguiKey::Escape, _) => Some(Key::Escape),
                // With these the text field does what it does everywhere.
                (_, Some('A' | 'Z' | 'Y')) if modifiers.ctrl => None,
                (_, Some(letter)) if modifiers.ctrl && !modifiers.alt => {
                    Some(Key::Ctrl(letter.to_ascii_lowercase()))
                }
                (EguiKey::D, _) if modifiers.alt => Some(Key::Alt('d')),
                (EguiKey::Semicolon, _) if modifiers.alt => Some(Key::Alt(';')),
                (EguiKey::Backtick, _) if modifiers.alt => Some(Key::Alt('`')),
                _ if !bare => None,
                (EguiKey::Enter, _) => Some(Key::Enter),
                (EguiKey::Backspace, _) => Some(Key::Backspace),
                (EguiKey::Delete, _) => Some(Key::Delete),
                (EguiKey::ArrowLeft, _) => Some(Key::Left),
                (EguiKey::ArrowRight, _) => Some(Key::Right),
                (EguiKey::ArrowUp, _) => Some(Key::Up),
                (EguiKey::ArrowDown, _) => Some(Key::Down),
                (EguiKey::Home, _) => Some(Key::Home),
                (EguiKey::End, _) => Some(Key::End),
                (EguiKey::PageUp, _) => Some(Key::PageUp),
                (EguiKey::PageDown, _) => Some(Key::PageDown),
                _ => None,
            }
        }
        _ => None,
    }
}
