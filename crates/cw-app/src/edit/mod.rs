//! Changing a circuit by its drawings. Nothing here changes the board or the
//! schematic itself: what the mouse does becomes a change to the code
//! ([`Workbench::edit_code`]), and the views follow that.

pub mod board;
pub mod sheet;

use eframe::egui::{self, Key, Modifiers, Rect, Ui, UiBuilder, vec2};

use crate::theme;
use crate::workbench::Workbench;

pub use board::BoardEdit;
pub use sheet::SheetEdit;

/// Draws a bar of controls at the top of `rect`. Returns what is left of it.
fn bar(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui)) -> Rect {
    let id = ui.id().with("height of the bar");
    let high = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(28.0);
    let (above, below) = rect.split_top_bottom_at_y((rect.top() + high).min(rect.bottom()));
    ui.painter().rect_filled(above, 0.0, theme::PANEL);
    // One row of it: more rows go on below.
    let room = Rect::from_min_size(rect.min + vec2(6.0, 3.0), vec2(rect.width() - 12.0, 22.0));
    let layout = egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true);
    let mut inside = ui.new_child(UiBuilder::new().id_salt("bar of the edit").max_rect(room).layout(layout));
    inside.set_clip_rect(above.intersect(ui.clip_rect()));
    add(&mut inside);
    let now = (inside.min_rect().bottom() + 3.0 - rect.top()).max(28.0);
    if (now - high).abs() > 0.5 {
        ui.data_mut(|data| data.insert_temp(id, now));
        ui.ctx().request_repaint();
    }
    below
}

/// The buttons that take a change back and make it again.
fn undo_buttons(ui: &mut Ui, workbench: &mut Workbench) {
    let [undo, redo] = workbench.undoable();
    if ui.add_enabled(undo, egui::Button::new("Undo")).on_hover_text("Take back the last change made in a view (Ctrl+Z)").clicked() {
        workbench.undo_edit(false);
    }
    if ui.add_enabled(redo, egui::Button::new("Redo")).on_hover_text("Make it again (Ctrl+Shift+Z)").clicked() {
        workbench.undo_edit(true);
    }
}

/// The keys pressed that are for a view: none while a text is typed, or with
/// the mouse elsewhere.
fn keys(ui: &Ui, rect: Rect) -> Vec<(Key, Modifiers)> {
    let here = ui.rect_contains_pointer(rect);
    if !here || ui.ctx().wants_keyboard_input() {
        return Vec::new();
    }
    ui.input(|input| {
        let pressed = input.events.iter().filter_map(|event| match event {
            egui::Event::Key { key, pressed: true, modifiers, .. } => Some((*key, *modifiers)),
            _ => None,
        });
        pressed.collect()
    })
}

/// Does what Ctrl+Z and Ctrl+Shift+Z say. Returns whether it was one.
fn undo_key(workbench: &mut Workbench, key: Key, modifiers: Modifiers) -> bool {
    match key {
        Key::Z if modifiers.command => workbench.undo_edit(modifiers.shift),
        Key::Y if modifiers.command => workbench.undo_edit(true),
        _ => return false,
    }
    true
}

/// A press in a drawing takes the keyboard from the text that has it.
fn take_keyboard(ui: &Ui, response: &egui::Response) {
    if (response.clicked() || response.drag_started())
        && let Some(id) = ui.memory(|memory| memory.focused())
    {
        ui.memory_mut(|memory| memory.surrender_focus(id));
    }
}
