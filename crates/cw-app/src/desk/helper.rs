//! Help with the code: what can be written, what a name means, where it is
//! defined and used, and another name for it.
//!
//! What there is to know comes from [`cw_lsp`]; this is its window side.

use std::path::PathBuf;

use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Modifiers, Order, Pos2, Rect, RichText, Sense, Stroke,
    Ui, pos2, vec2,
};
use cw_lsp::{Completion, Kind, Place, Sort};

use super::Command;
use crate::theme;
use crate::workbench::{Workbench, file_name};

/// The height of a line of a list, and the most lines on screen.
const ROW: f32 = 21.0;
const ROWS: usize = 9;

/// What can be written at the cursor.
struct Offer {
    /// Where the word that is being written begins, and the cursor.
    start: usize,
    cursor: usize,
    /// All there is, and what of it fits the word.
    all: Vec<Completion>,
    fitting: Vec<usize>,
    index: usize,
    /// Whether the user has gone through the list, so that Enter means it.
    picked: bool,
}

struct Renaming {
    offset: usize,
    text: String,
    old: String,
    problem: Option<String>,
    fresh: bool,
    /// Whether a language server thinks about it.
    waits: bool,
}

struct Uses {
    name: String,
    /// Each with its line and what that says.
    places: Vec<(Place, usize, String)>,
    index: usize,
}

#[derive(Default)]
pub struct Helper {
    /// The cursor of the editor last used, in bytes, and its file.
    cursor: Option<(Option<PathBuf>, usize)>,
    offer: Option<Offer>,
    renaming: Option<Renaming>,
    uses: Option<Uses>,
    /// Whether the user asked for the list.
    asked: bool,
    /// The cursor for which a language server looks for words.
    waiting: Option<usize>,
    /// For how many frames more the editor asks for the keyboard. egui does
    /// not give it while the last frame had a dialog.
    focus: u8,
    /// What a language server has not answered yet.
    later: Option<Command>,
}

impl Helper {
    /// The cursor was put somewhere, to go on there.
    pub fn moved(&mut self, workbench: &Workbench, offset: usize) {
        self.cursor = Some((workbench.open_file.clone(), offset));
        self.focus = 3;
    }

    /// The editor gets the keyboard back from a dialog.
    pub fn focus_editor(&mut self) {
        self.focus = 3;
    }

    /// Whether the editor should ask for the keyboard in this frame.
    pub fn wants_focus(&mut self) -> bool {
        let wants = self.focus > 0 && !self.is_open();
        self.focus = self.focus.saturating_sub(1);
        wants
    }

    /// The cursor in the open file, in bytes.
    pub fn cursor(&self, workbench: &Workbench) -> Option<usize> {
        let (file, offset) = self.cursor.as_ref()?;
        let sound = workbench.buffer.is_char_boundary(*offset);
        (*file == workbench.open_file && sound).then_some(*offset)
    }

    /// Lets go of the list.
    pub fn close_list(&mut self) {
        self.offer = None;
    }

    /// Whether a dialog of this is open, which has the keyboard.
    pub fn is_open(&self) -> bool {
        self.renaming.is_some() || self.uses.is_some()
    }

    /// Whether there are words on offer.
    pub fn offers(&self) -> bool {
        self.offer.is_some()
    }

    /// Where the word on offer goes.
    pub fn word(&self) -> Option<usize> {
        self.offer.as_ref().map(|offer| offer.start)
    }

    /// The words on offer.
    #[cfg(test)]
    pub fn offered(&self) -> Vec<&str> {
        let offer = self.offer.iter();
        offer.flat_map(|o| o.fitting.iter().map(|at| o.all[*at].label.as_str())).collect()
    }

    /// Does what a command asks about the name at the cursor.
    pub fn perform(&mut self, command: Command, workbench: &mut Workbench) {
        let known = workbench.names().is_some() || workbench.language().is_some();
        self.later = None;
        let Some(offset) = self.cursor(workbench).filter(|_| known) else {
            workbench.message = Some("Put the cursor in the code first".into());
            return;
        };
        match command {
            Command::Complete => self.asked = true,
            Command::GoToDefinition => match workbench.definition(offset) {
                Some(place) => workbench.go_to_place(&place),
                None if workbench.waits() => self.later = Some(command),
                None => workbench.message = Some("There is no definition to go to here".into()),
            },
            Command::FindUses => {
                let places = workbench.uses(offset);
                if workbench.waits() {
                    self.later = Some(command);
                    return;
                }
                let line = |place: Place| {
                    let text = workbench.text_of(&place.path).unwrap_or_default();
                    let before = text.get(..place.start).unwrap_or_default();
                    let number = before.matches('\n').count();
                    let line = text.lines().nth(number).unwrap_or_default().trim().to_string();
                    (place, number + 1, line)
                };
                let name = places.first().map(|place| {
                    let text = workbench.text_of(&place.path).unwrap_or_default();
                    text.get(place.start..place.end).unwrap_or_default().to_string()
                });
                match name {
                    Some(name) => {
                        let places = places.into_iter().map(line).collect();
                        self.uses = Some(Uses { name, places, index: 0 });
                    }
                    None => workbench.message = Some("There is no name here".into()),
                }
            }
            Command::Rename => match workbench.renamable(offset) {
                Ok(old) => {
                    let text = old.clone();
                    self.renaming =
                        Some(Renaming { offset, text, old, problem: None, fresh: true, waits: false });
                }
                Err(problem) => workbench.message = Some(problem),
            },
            Command::Format => {
                // The cursor stays at the same letter.
                let letters = |text: &str| text.chars().filter(|c| !c.is_whitespace()).count();
                let before = letters(&workbench.buffer[..offset]);
                let next = workbench.buffer[offset..].starts_with(|c: char| !c.is_whitespace());
                let text = match workbench.formatted() {
                    Some(Ok(text)) => text,
                    Some(Err(why)) => return workbench.message = Some(why),
                    None => return self.later = Some(command),
                };
                if text != workbench.buffer {
                    let mut at = text.char_indices().filter(|(_, c)| !c.is_whitespace());
                    let place = match next {
                        true => at.nth(before).map(|(at, _)| at),
                        false => before
                            .checked_sub(1)
                            .and_then(|last| at.nth(last))
                            .map(|(at, c)| at + c.len_utf8()),
                    };
                    workbench.pending_cursor = Some(place.unwrap_or(0));
                    workbench.set_buffer(text);
                }
            }
            _ => {}
        }
    }

    // ----- what can be written --------------------------------------------

    /// Takes the keys that are for the list, before the editor sees them.
    /// Returns the cursor behind what was put in the text, if anything was.
    pub fn keys(&mut self, ui: &Ui, editor: Id, workbench: &mut Workbench) -> Option<usize> {
        let offer = self.offer.as_mut()?;
        let (mut step, mut take, mut close) = (0, false, false);
        ui.input_mut(|input| {
            step += input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize;
            step -= input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
            take = input.consume_key(Modifiers::NONE, Key::Tab);
            if offer.picked || step != 0 {
                take |= input.consume_key(Modifiers::NONE, Key::Enter);
            }
            close = input.consume_key(Modifiers::NONE, Key::Escape);
        });
        if step != 0 {
            let count = offer.fitting.len() as isize;
            // The first one is picked by going to it, not past it.
            let from = if offer.picked { offer.index as isize } else { offer.index as isize - 1 };
            let from = if step < 0 && !offer.picked { 0 } else { from };
            offer.index = (from + step).rem_euclid(count) as usize;
            offer.picked = true;
        }
        if close {
            self.offer = None;
            // egui takes it for leaving the field.
            ui.memory_mut(|memory| memory.request_focus(editor));
            return None;
        }
        take.then(|| self.take(workbench)).flatten()
    }

    /// Puts the word that is picked in the text.
    fn take(&mut self, workbench: &mut Workbench) -> Option<usize> {
        let offer = self.offer.take()?;
        let word = &offer.all[*offer.fitting.get(offer.index)?].label;
        workbench.buffer.get(offer.start..offer.cursor)?;
        workbench.buffer.replace_range(offer.start..offer.cursor, word);
        workbench.refresh();
        Some(offer.start + word.len())
    }

    /// Brings the list up to date with the cursor, in bytes. `typed` is what
    /// was typed in this frame.
    pub fn follow(&mut self, workbench: &mut Workbench, cursor: Option<usize>, typed: Option<char>) {
        let waited = self.waiting.take().is_some_and(|waiting| Some(waiting) == cursor);
        let asked = std::mem::take(&mut self.asked);
        let Some(cursor) = cursor else {
            self.offer = None;
            return;
        };
        self.cursor = Some((workbench.open_file.clone(), cursor));
        let letter = |c: char| c.is_alphanumeric() || c == '_';
        let other = workbench.language().is_some();
        let before = &workbench.buffer[..cursor];
        let arrow = other && typed.is_some() && (before.ends_with("->") || before.ends_with("::"));
        let begins = arrow || typed.is_some_and(|c| letter(c) && !(other && c.is_numeric()) || c == '.' || c == '"' && !other);
        let same = self.offer.as_ref().is_some_and(|offer| offer.cursor == cursor);
        if same && !asked && !waited {
            return;
        }
        // A list that is open stays while its word is edited.
        let stays = self.offer.as_ref().is_some_and(|offer| {
            let word = workbench.buffer.get(offer.start..cursor);
            // The names of a library have more in them than letters.
            let library = offer.all.first().is_some_and(|c| c.sort == Sort::Library);
            let fits = |c| letter(c) || library && !"\"\n".contains(c);
            word.is_some_and(|word| !word.is_empty() && word.chars().all(fits))
        });
        self.offer = None;
        if !(begins || asked || stays || waited) {
            return;
        }
        let found = workbench.completions(cursor);
        if workbench.waits() {
            self.waiting = Some(cursor);
            self.asked = asked;
        }
        let Some((start, all)) = found else { return };
        let word = workbench.buffer[start..cursor].to_lowercase();
        // What a library has was looked for by more than its name.
        let found = |c: &Completion| c.sort == Sort::Library;
        let begins = |c: &Completion| found(c) || c.label.to_lowercase().starts_with(&word);
        let has = |c: &Completion| c.label.to_lowercase().contains(&word) && !begins(c);
        let of = |fits: &dyn Fn(&Completion) -> bool| -> Vec<usize> {
            (0..all.len()).filter(|at| fits(&all[*at])).collect()
        };
        let mut fitting = of(&begins);
        fitting.extend(of(&has));
        // A word that is there already needs no help.
        let done = fitting.iter().any(|at| all[*at].label == workbench.buffer[start..cursor]);
        if !fitting.is_empty() && (asked || !done) {
            self.offer = Some(Offer { start, cursor, all, fitting, index: 0, picked: false });
        }
    }

    /// Draws the list at the word, `at` its place on screen. Returns the
    /// cursor behind what was put in the text by a click.
    pub fn list(&mut self, ui: &Ui, workbench: &mut Workbench, at: Rect) -> Option<usize> {
        let offer = self.offer.as_mut()?;
        let rows = offer.fitting.len().min(ROWS) as f32;
        let (width, height) = (440.0, rows * ROW + 30.0);
        let screen = ui.ctx().screen_rect();
        let over = at.bottom() + height > screen.bottom() && at.top() - height > screen.top();
        let (corner, place) = match over {
            true => (Align2::LEFT_BOTTOM, at.left_top() - vec2(8.0, 4.0)),
            false => (Align2::LEFT_TOP, at.left_bottom() + vec2(-8.0, 4.0)),
        };
        let area = egui::Area::new(Id::new("offer")).order(Order::Foreground);
        let mut clicked = None;
        let shown = area.pivot(corner).fixed_pos(place).constrain(true).show(ui.ctx(), |ui| {
            egui::Frame::popup(ui.style()).inner_margin(4).show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                let scroll = egui::ScrollArea::vertical().max_height(rows * ROW);
                scroll.auto_shrink([false, true]).show(ui, |ui| {
                    for (row, at) in offer.fitting.iter().enumerate() {
                        let current = row == offer.index;
                        let response = line(ui, &offer.all[*at], current);
                        if response.clicked() {
                            clicked = Some(row);
                        }
                        if current {
                            let clip = ui.clip_rect();
                            if !clip.contains_rect(response.rect.shrink(1.0)) {
                                response.scroll_to_me(None);
                            }
                        }
                    }
                });
                ui.add_space(3.0);
                ui.label(RichText::new("Tab to take it, Esc to close").small().color(theme::FAINT));
            });
        });
        if let Some(row) = clicked {
            offer.index = row;
            return self.take(workbench);
        }
        // A press elsewhere is about something else.
        let pressed = ui.input(|input| input.pointer.any_pressed());
        if pressed && !shown.response.contains_pointer() {
            self.offer = None;
        }
        None
    }

    // ----- dialogs ----------------------------------------------------------

    /// Draws the dialog that is open.
    pub fn dialogs(&mut self, ctx: &egui::Context, workbench: &mut Workbench) {
        if let Some(command) = self.later.take() {
            self.perform(command, workbench);
        }
        self.rename_dialog(ctx, workbench);
        self.uses_dialog(ctx, workbench);
    }

    fn rename_dialog(&mut self, ctx: &egui::Context, workbench: &mut Workbench) {
        let Some(mut renaming) = self.renaming.take() else { return };
        let mut go = false;
        let modal = egui::Modal::new(Id::new("rename")).show(ctx, |ui| {
            ui.set_width(340.0);
            ui.heading(format!("Rename {}", renaming.old));
            ui.add_space(6.0);
            let id = Id::new("new name");
            if renaming.fresh {
                // All of it, to type over.
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                let all = egui::text::CCursorRange::two(
                    egui::text::CCursor::new(0),
                    egui::text::CCursor::new(renaming.text.chars().count()),
                );
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), id);
            }
            let field = egui::TextEdit::singleline(&mut renaming.text)
                .id(id)
                .font(egui::TextStyle::Monospace)
                .desired_width(f32::INFINITY);
            let field = ui.add(field);
            if field.changed() {
                (renaming.problem, renaming.waits) = (None, false);
            }
            go = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if renaming.fresh || go {
                field.request_focus();
            }
            renaming.fresh = false;
            ui.add_space(4.0);
            match &renaming.problem {
                Some(problem) => ui.colored_label(theme::BAD, problem),
                None if renaming.waits => ui.weak("The language server looks for it…"),
                None => ui.weak("In every file of the project. Nothing is saved yet."),
            };
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                go |= ui.button("Rename").clicked();
                ui.button("Cancel").clicked()
            })
            .inner
        });
        if modal.inner || (modal.should_close() && !go) {
            return;
        }
        if go || renaming.waits {
            renaming.waits = false;
            match workbench.rename(renaming.offset, &renaming.text) {
                Ok(true) => return,
                Ok(false) => renaming.waits = true,
                Err(problem) => renaming.problem = Some(problem),
            }
        }
        self.renaming = Some(renaming);
    }

    fn uses_dialog(&mut self, ctx: &egui::Context, workbench: &mut Workbench) {
        let Some(mut uses) = self.uses.take() else { return };
        let mut chosen = None;
        ctx.input_mut(|input| {
            let mut step = input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize;
            step -= input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize;
            let count = uses.places.len() as isize;
            uses.index = (uses.index as isize + step).rem_euclid(count) as usize;
            if input.consume_key(Modifiers::NONE, Key::Enter) {
                chosen = Some(uses.index);
            }
        });
        let modal = egui::Modal::new(Id::new("uses")).show(ctx, |ui| {
            ui.set_width(520.0);
            let count = uses.places.len();
            let places = if count == 1 { "place" } else { "places" };
            ui.heading(format!("{} in {count} {places}", uses.name));
            ui.add_space(6.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (row, (place, number, text)) in uses.places.iter().enumerate() {
                    let size = vec2(ui.available_width(), ROW + 2.0);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                    if row == uses.index || response.hovered() {
                        ui.painter().rect_filled(rect, 3.0, theme::ACCENT.gamma_multiply(0.3));
                    }
                    let middle = rect.left_center() + vec2(8.0, 0.0);
                    let name = format!("{}:{number}", file_name(&place.path));
                    let small = FontId::proportional(12.5);
                    ui.painter().text(middle, Align2::LEFT_CENTER, name, small, theme::FAINT);
                    let clip = ui.painter().with_clip_rect(rect);
                    let at = middle + vec2(130.0, 0.0);
                    clip.text(at, Align2::LEFT_CENTER, text, FontId::monospace(12.5), theme::TEXT);
                    if response.clicked() {
                        chosen = Some(row);
                    }
                }
            });
        });
        match chosen {
            Some(row) => workbench.go_to_place(&uses.places[row].0),
            None if modal.should_close() => {}
            None => self.uses = Some(uses),
        }
    }
}

/// A line of the list of what can be written.
fn line(ui: &mut Ui, completion: &Completion, current: bool) -> egui::Response {
    let size = vec2(ui.available_width(), ROW);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if current || response.hovered() {
        let strength = if current { 0.35 } else { 0.15 };
        ui.painter().rect_filled(rect, 3.0, theme::ACCENT.gamma_multiply(strength));
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    painter.circle_filled(rect.left_center() + vec2(10.0, 0.0), 3.5, colour(completion.sort));
    let font = FontId::monospace(13.0);
    let label = painter.layout_no_wrap(completion.label.clone(), font, theme::TEXT);
    let detail_at = rect.left() + (label.size().x + 40.0).max(150.0);
    painter.galley(pos2(rect.left() + 22.0, rect.center().y - label.size().y / 2.0), label, theme::TEXT);
    let mut job = egui::text::LayoutJob::simple_singleline(
        completion.detail.clone(),
        FontId::proportional(12.0),
        theme::FAINT,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - detail_at - 6.0).max(20.0));
    let detail = painter.layout_job(job);
    let at = pos2(detail_at, rect.center().y - detail.size().y / 2.0);
    painter.galley(at, detail, theme::FAINT);
    response
}

fn colour(sort: Sort) -> Color32 {
    match sort {
        Sort::Name(Kind::Net | Kind::Supply | Kind::Ground | Kind::Alias) => theme::GOOD,
        Sort::Name(Kind::Pin | Kind::Port(_)) => theme::WARN,
        Sort::Name(_) | Sort::Library => theme::ACCENT,
        Sort::Builtin | Sort::Property => theme::PICKED,
        Sort::Keyword | Sort::File => theme::FAINT,
    }
}

/// The byte under the pointer, when that is on the text and not behind it.
pub fn byte_at(galley: &egui::Galley, origin: Pos2, text: &str, at: Pos2) -> Option<usize> {
    let near = at - origin;
    let row = galley.rows.iter().find(|row| row.rect().y_range().contains(near.y))?;
    if near.x < 0.0 || near.x > row.rect().right() {
        return None;
    }
    let mut index = galley.cursor_from_pos(near).index;
    // The cursor goes to the nearer side of a letter: take the letter.
    let left = galley.pos_from_cursor(egui::text::CCursor::new(index)).left();
    if left > near.x {
        index = index.saturating_sub(1);
    }
    text.char_indices().nth(index).map(|(at, _)| at)
}

/// Underlines a name that a click leads from.
pub fn underline(painter: &egui::Painter, rect: Rect) {
    painter.hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.0_f32, theme::ACCENT));
}
