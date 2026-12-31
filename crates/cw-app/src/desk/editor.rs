//! The code editor: highlighted text with line numbers, the current line
//! and the problems marked where they are.

use eframe::egui::{self, Color32, Margin, Rect, Shape, Stroke, pos2, vec2};
use egui::text::{CCursor, CCursorRange};
use egui_extras::syntax_highlighting::{CodeTheme, SyntectSettings, highlight_with};

use super::command::Command;
use super::helper::{self, Helper};
use super::modes::Modes;
use super::rich;
use crate::theme;
use crate::workbench::{Workbench, language_for};

/// The `.ecl` grammar, compiled once from the bundled sublime-syntax file.
const ECL_SYNTAX: &str = include_str!("../../grammars/ecl.sublime-syntax");
/// The room left of the text for the line numbers.
const GUTTER: i8 = 48;

/// The theme and the syntaxes.
pub struct Highlighter {
    theme: CodeTheme,
    settings: SyntectSettings,
}

impl Default for Highlighter {
    fn default() -> Self {
        let mut settings = SyntectSettings::default();
        // The default set cannot gain a syntax after the fact, so the
        // bundled grammar gets a set of its own. A broken bundle degrades
        // to no highlighting rather than panicking.
        if let Ok(grammar) =
            syntect::parsing::SyntaxDefinition::load_from_str(ECL_SYNTAX, true, None)
        {
            let mut builder = syntect::parsing::SyntaxSetBuilder::new();
            builder.add(grammar);
            settings.ps = builder.build();
        }
        Self { theme: CodeTheme::dark(13.5), settings }
    }
}

impl Highlighter {
    /// Sets the size of the letters.
    pub fn resize(&mut self, size: f32) {
        self.theme = CodeTheme::dark(size);
    }

    /// `code` with its colours.
    pub fn job(
        &self,
        ctx: &egui::Context,
        style: &egui::Style,
        code: &str,
        language: &str,
    ) -> egui::text::LayoutJob {
        highlight_with(ctx, style, &self.theme, code, language, &self.settings)
    }
}

/// Draws the editor over all of `ui`.
pub fn show(
    ui: &mut egui::Ui,
    workbench: &mut Workbench,
    highlighter: &Highlighter,
    helper: &mut Helper,
    modes: &mut Modes,
    commands: &mut Vec<Command>,
) {
    // The file is part of the identity: undo must never bring back the text
    // of another file.
    let id = ui.id().with(("code", &workbench.open_file));
    let mut goal = None;
    if let Some(offset) = workbench.pending_show.take() {
        goal = Some(set_cursor(ui, id, &workbench.buffer, offset));
        modes.moved(id, &workbench.buffer, char_index(&workbench.buffer, offset));
    }
    if let Some(offset) = workbench.pending_cursor.take() {
        goal = Some(set_cursor(ui, id, &workbench.buffer, offset));
        modes.moved(id, &workbench.buffer, char_index(&workbench.buffer, offset));
        workbench.cursor_at(offset, false);
        helper.moved(workbench, offset);
    }
    if helper.wants_focus() {
        ui.memory_mut(|memory| memory.request_focus(id));
        ui.ctx().request_repaint();
    }
    let moved = modes.keys(ui, id, workbench, helper, commands);
    // Of two editors, the list is at the one that is written in.
    let writing = ui.memory(|memory| memory.focused().is_none_or(|focused| focused == id));
    if writing && let Some(cursor) = helper.keys(ui, id, workbench) {
        set_cursor(ui, id, &workbench.buffer, cursor);
    }
    let typed = ui.input(|input| {
        let mut texts = input.events.iter().filter_map(|event| match event {
            egui::Event::Text(text) => Some(text),
            _ => None,
        });
        // Something pasted is whole.
        texts.next_back().filter(|text| text.chars().count() == 1).and_then(|text| text.chars().next())
    });

    let language = workbench.open_file.as_deref().map_or("ecl", language_for);
    let mut layouter = |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
        let mut job = highlighter.job(ui.ctx(), ui.style(), text.as_str(), language);
        job.wrap.max_width = f32::INFINITY;
        ui.fonts(|fonts| fonts.layout_job(job))
    };

    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::CANVAS);
    if modes.on() {
        egui::TopBottomPanel::bottom(id.with("mode"))
            .frame(egui::Frame::NONE)
            .show_separator_line(false)
            .exact_height(20.0)
            .show_inside(ui, |ui| modes.line(ui, id));
    }
    let room = ui.available_size();
    let block = modes.block(id);
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        // Painted first, known last.
        let under = ui.painter().add(Shape::Noop);
        if block.is_some() {
            // The cursor is a block, drawn below.
            ui.visuals_mut().text_cursor.stroke = Stroke::NONE;
        }
        let output = egui::TextEdit::multiline(&mut workbench.buffer)
            .id(id)
            .frame(false)
            .font(egui::TextStyle::Monospace)
            .layouter(&mut layouter)
            .min_size(room)
            .desired_width(room.x)
            .lock_focus(true)
            .margin(Margin { left: GUTTER, right: 12, top: 6, bottom: 6 })
            .show(ui);
        let (galley, origin) = (&output.galley, output.galley_pos);
        let view = ui.clip_rect();
        // The field tells its cursor only while it has the keyboard.
        let range = output.cursor_range.or_else(|| output.state.cursor.char_range());
        let index = range.map(|range| block.unwrap_or(range.primary.index));
        let cursor_line = index.map(|index| line_of(&workbench.buffer, index));
        let row_rect = |line: usize| {
            galley.rows.get(line).map(|row| {
                let row = row.rect().translate(origin.to_vec2());
                Rect::from_x_y_ranges(view.x_range(), row.y_range())
            })
        };

        if output.response.changed() {
            workbench.refresh();
        }
        let place = |text: &str, offset: usize| {
            let cursor = CCursor::new(char_index(text, offset));
            galley.pos_from_cursor(cursor).translate(origin.to_vec2())
        };
        let span_rect = |text: &str, start: usize, end: usize| {
            Rect::from_min_max(place(text, start).min, place(text, end).max)
        };
        let shown = index.map(|index| byte_index(&workbench.buffer, index));
        let cursor = shown.filter(|_| output.response.has_focus());
        if let Some(cursor) = cursor {
            workbench.cursor_at(cursor, true);
        }

        if output.response.has_focus() {
            let rows = view.height() / ui.text_style_height(&egui::TextStyle::Monospace);
            modes.shown(ui, id, rows as usize);
        }

        let mut marks = Vec::new();
        if let Some(row) = cursor_line.and_then(row_rect) {
            marks.push(Shape::rect_filled(row, 0.0, Color32::from_white_alpha(9)));
        }
        // The other places of the name at the cursor.
        let same = shown.map(|cursor| workbench.same_name(cursor)).unwrap_or_default();
        for (start, end) in same.iter().copied().filter(|_| same.len() > 1) {
            let rect = span_rect(&workbench.buffer, start, end).expand2(vec2(1.0, 0.0));
            marks.push(Shape::rect_filled(rect, 2.0, theme::ACCENT.gamma_multiply(0.22)));
        }
        if let Some(index) = block {
            let at = |index| galley.pos_from_cursor(CCursor::new(index)).translate(origin.to_vec2());
            let (here, next) = (at(index), at(index + 1));
            let wide = if next.top() == here.top() { next.left() - here.left() } else { 0.0 };
            let wide = if wide > 1.0 { wide } else { here.height() * 0.45 };
            let rect = Rect::from_min_size(here.min, vec2(wide, here.height()));
            let edge = Stroke::new(1.0_f32, theme::ACCENT);
            marks.push(match output.response.has_focus() {
                true => Shape::rect_filled(rect, 1.0, theme::ACCENT.gamma_multiply(0.75)),
                false => Shape::rect_stroke(rect, 1.0, edge, egui::StrokeKind::Inside),
            });
            if moved {
                // Clear of the line numbers.
                let around = Margin { left: GUTTER, right: 12, top: 0, bottom: 0 };
                ui.scroll_to_rect(rect + around, None);
            }
        }
        if let Some(shown) = shown.filter(|_| block.is_none() && !output.response.has_focus()) {
            let at = place(&workbench.buffer, shown);
            let bar = Rect::from_center_size(at.left_center(), vec2(1.5, at.height()));
            marks.push(Shape::rect_filled(bar, 0.0, theme::ACCENT));
        }
        ui.painter().set(under, Shape::Vec(marks));
        if let Some(row) = goal.and_then(row_rect) {
            ui.scroll_to_rect(row, Some(egui::Align::Center));
        }

        // The gutter stays in place while long lines scroll under it.
        let gutter = Rect::from_min_max(
            view.min,
            pos2(view.left() + f32::from(GUTTER) - 8.0, view.bottom()),
        );
        ui.painter().rect_filled(gutter, 0.0, theme::CANVAS);
        for line in 0..galley.rows.len() {
            let Some(row) = row_rect(line).filter(|row| row.intersects(view)) else {
                continue;
            };
            let current = cursor_line == Some(line);
            ui.painter().text(
                pos2(gutter.right() - 6.0, row.center().y),
                egui::Align2::RIGHT_CENTER,
                line + 1,
                egui::FontId::monospace(11.5),
                if current { theme::TEXT } else { theme::FAINT.gamma_multiply(0.6) },
            );
        }

        let mut told = false;
        for problem in &workbench.diagnostics {
            if problem.span.is_empty() || !workbench.is_here(problem.span) {
                continue;
            }
            let colour = match problem.severity {
                cw_lang::Severity::Error => theme::BAD,
                cw_lang::Severity::Warning => theme::WARN,
            };
            let text = &workbench.buffer;
            let (start, end) = (place(text, problem.span.start), place(text, problem.span.end));
            // Over several lines, only the first is marked.
            let right = if end.top() > start.top() { start.right() + 24.0 } else { end.left() };
            let mark =
                Rect::from_min_max(start.min, pos2(right.max(start.left() + 8.0), start.bottom()));
            wave(ui.painter(), mark, colour);
            ui.painter().circle_filled(pos2(gutter.left() + 8.0, mark.center().y), 3.0, colour);
            let row = Rect::from_x_y_ranges(gutter.left()..=mark.right(), mark.y_range());
            if ui.rect_contains_pointer(row) {
                told = true;
                output.response.clone().on_hover_text_at_pointer(&problem.message);
            }
        }

        // The name under the pointer: what it is, and with Ctrl the way to
        // where it is defined.
        let pointer = output.response.hover_pos();
        let named = pointer
            .and_then(|at| helper::byte_at(galley, origin, &workbench.buffer, at))
            .filter(|_| !told && !helper.offers());
        if let Some(offset) = named {
            let leads = ui.input(|input| input.modifiers.command);
            let definition = leads.then(|| workbench.definition(offset)).flatten();
            if let Some(definition) = definition {
                if let Some((start, end)) = workbench.name_at(offset) {
                    helper::underline(ui.painter(), span_rect(&workbench.buffer, start, end));
                }
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                if output.response.clicked() {
                    workbench.go_to_place(&definition);
                }
            } else if let Some(text) = workbench.hover(offset) {
                output.response.clone().on_hover_ui_at_pointer(|ui| {
                    ui.set_max_width(460.0);
                    rich::show(ui, &text, highlighter);
                });
            }
        }

        if output.response.has_focus() {
            helper.follow(workbench, cursor, typed.filter(|_| output.response.changed()));
        }
        if writing && let Some(start) = helper.word() {
            let at = place(&workbench.buffer, start);
            if let Some(cursor) = helper.list(ui, workbench, at) {
                workbench.pending_cursor = Some(cursor);
                ui.ctx().request_repaint();
            }
        }
    });
}

/// Puts the cursor at a byte of the text. Returns its line, from 0.
fn set_cursor(ui: &egui::Ui, id: egui::Id, text: &str, offset: usize) -> usize {
    let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
    let index = char_index(text, offset);
    state.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(index))));
    state.store(ui.ctx(), id);
    line_of(text, index)
}

/// The byte a character begins at; the end for one past it.
fn byte_index(text: &str, index: usize) -> usize {
    text.char_indices().nth(index).map_or(text.len(), |(at, _)| at)
}

fn wave(painter: &egui::Painter, over: Rect, colour: Color32) {
    let count = (over.width() / 3.0).ceil() as usize;
    let points = (0..=count).map(|i| {
        let drop = if i % 2 == 0 { 0.0 } else { 2.0 };
        over.left_bottom() + vec2(i as f32 * 3.0, drop - 1.0)
    });
    painter.add(Shape::line(points.collect(), Stroke::new(1.2_f32, colour)));
}

/// The character a byte offset is at; the end for one past it.
fn char_index(text: &str, offset: usize) -> usize {
    text.char_indices().take_while(|(at, _)| *at < offset).count()
}

/// The 0-based line of a character.
fn line_of(text: &str, index: usize) -> usize {
    text.chars().take(index).filter(|c| *c == '\n').count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_keyword_has_one_colour_wherever_it_is() {
        let highlighter = Highlighter::default();
        let ctx = egui::Context::default();
        let code = "board \"b\" {\n    place R1 at (1, 2)\n    place R2 at (3, 4)\n}\ntest \"t\" { node a = 1 }\ntest \"u\" { node b = 2 }\n";
        let mut colours = Vec::new();
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let style = ctx.style();
            let (theme, settings) = (&highlighter.theme, &highlighter.settings);
            let job = highlight_with(ctx, &style, theme, code, "ecl", settings);
            colours = ["place", "test", "board"]
                .iter()
                .flat_map(|word| code.match_indices(word))
                .map(|(at, _)| {
                    let section = job.sections.iter().find(|s| s.byte_range.contains(&at));
                    section.expect("every byte is laid out").format.color
                })
                .collect();
        });
        assert_eq!(colours.len(), 5);
        assert!(colours.windows(2).all(|pair| pair[0] == pair[1]), "{colours:?}");
        assert_ne!(colours[0], theme::TEXT);
    }

    #[test]
    fn offsets_count_characters_not_bytes() {
        let text = "µ = 1\nR1";
        assert_eq!(char_index(text, 0), 0);
        assert_eq!(char_index(text, 2), 1);
        assert_eq!(char_index(text, 999), 8);
        assert_eq!(line_of(text, 6), 1);
        assert_eq!(line_of(text, 5), 0);
    }
}
