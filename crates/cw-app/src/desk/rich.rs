//! Draws the Markdown of the assistant's answers and of the hovers.

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, FontId, Label, Margin, Rect, Stroke, Ui, pos2, vec2};
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use super::editor::Highlighter;
use crate::theme;

/// The size of the text.
const SIZE: f32 = 13.5;
/// How far each level of a list is to the right.
const STEP: f32 = 20.0;

/// A piece of a line in one style.
#[derive(Debug, Clone, PartialEq, Default)]
struct Span {
    text: String,
    bold: bool,
    italic: bool,
    code: bool,
    struck: bool,
    link: bool,
}

#[derive(Debug, Clone, PartialEq)]
enum Block {
    Heading(u8, Vec<Span>),
    Text(Vec<Span>),
    Code(String, String),
    Rule,
    Table(Vec<Vec<Vec<Span>>>),
}

/// A block and where it is: in how many lists, the mark before it, whether
/// it is a quote, and whether it follows close on the one before.
#[derive(Debug, Clone, PartialEq)]
struct Placed {
    block: Block,
    depth: usize,
    mark: Option<String>,
    quote: bool,
    close: bool,
}

/// Takes Markdown apart, also when its end is still to come.
fn blocks(text: &str) -> Vec<Placed> {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_MATH;
    let mut done: Vec<Placed> = Vec::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut style = Span::default();
    // The number of the next item of each list, where they are numbered.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut mark: Option<String> = None;
    let mut quotes = 0;
    let mut code: Option<(String, String)> = None;
    let mut table: Vec<Vec<Vec<Span>>> = Vec::new();
    let mut place = |block, mark: &mut Option<String>, depth: usize, quotes: usize| {
        let close = depth > 0 && done.last().is_some_and(|last: &Placed| last.depth > 0);
        done.push(Placed { block, depth, mark: mark.take(), quote: quotes > 0, close });
    };
    for event in Parser::new_ext(text, options) {
        let mut add = |text: &str, code: bool| {
            spans.push(Span { text: plain(text), code, ..style.clone() });
        };
        match event {
            Event::Text(text) => match &mut code {
                Some(code) => code.1.push_str(&text),
                None => add(&text, false),
            },
            Event::Code(text) => add(&text, true),
            Event::InlineMath(text) | Event::DisplayMath(text) => add(&formula(&text), false),
            Event::Html(text) | Event::InlineHtml(text) => match text.trim() {
                "<br>" | "<br/>" | "<br />" => add("\n", false),
                _ => add(&text, false),
            },
            Event::SoftBreak => add(" ", false),
            Event::HardBreak => add("\n", false),
            Event::Rule => place(Block::Rule, &mut mark, lists.len(), quotes),
            Event::Start(tag) => match tag {
                Tag::Strong => style.bold = true,
                Tag::Emphasis => style.italic = true,
                Tag::Strikethrough => style.struck = true,
                Tag::Link { .. } => style.link = true,
                Tag::BlockQuote(_) => quotes += 1,
                Tag::List(first) => {
                    // The text of an item ends where a list in it begins.
                    if !spans.is_empty() {
                        let text = Block::Text(std::mem::take(&mut spans));
                        place(text, &mut mark, lists.len(), quotes);
                    }
                    lists.push(first);
                }
                Tag::Item => {
                    let inner = lists.len() > 1;
                    mark = Some(match lists.last_mut() {
                        Some(Some(number)) => {
                            *number += 1;
                            format!("{}.", *number - 1)
                        }
                        _ if inner => "◦".into(),
                        _ => "•".into(),
                    });
                }
                Tag::CodeBlock(kind) => {
                    if !spans.is_empty() {
                        let text = Block::Text(std::mem::take(&mut spans));
                        place(text, &mut mark, lists.len(), quotes);
                    }
                    let language = match kind {
                        CodeBlockKind::Fenced(name) => name.to_string(),
                        CodeBlockKind::Indented => String::new(),
                    };
                    code = Some((language, String::new()));
                }
                Tag::TableHead | Tag::TableRow => table.push(Vec::new()),
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Strong => style.bold = false,
                TagEnd::Emphasis => style.italic = false,
                TagEnd::Strikethrough => style.struck = false,
                TagEnd::Link => style.link = false,
                TagEnd::BlockQuote(_) => quotes -= 1,
                TagEnd::List(_) => _ = lists.pop(),
                TagEnd::Paragraph | TagEnd::Item if !spans.is_empty() => {
                    let text = Block::Text(std::mem::take(&mut spans));
                    place(text, &mut mark, lists.len(), quotes);
                }
                TagEnd::Heading(level) => {
                    let level = match level {
                        HeadingLevel::H1 => 1,
                        HeadingLevel::H2 => 2,
                        _ => 3,
                    };
                    let block = Block::Heading(level, std::mem::take(&mut spans));
                    place(block, &mut mark, lists.len(), quotes);
                }
                TagEnd::CodeBlock => {
                    if let Some((language, text)) = code.take() {
                        let block = Block::Code(language, text.trim_end().into());
                        place(block, &mut mark, lists.len(), quotes);
                    }
                }
                TagEnd::TableCell => {
                    if let Some(row) = table.last_mut() {
                        row.push(std::mem::take(&mut spans));
                    }
                }
                TagEnd::Table => {
                    let block = Block::Table(std::mem::take(&mut table));
                    place(block, &mut mark, lists.len(), quotes);
                }
                _ => {}
            },
            _ => {}
        }
    }
    done
}

/// The text with the letters that no font here has replaced by their like.
fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}' | '\u{fe0e}' | '\u{fe0f}'))
        .map(|c| match c {
            '✓' => '✔',
            '✗' | '✘' => '✖',
            '∥' => '‖',
            '\u{2010}' | '\u{2011}' => '-',
            '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}' => '\u{a0}',
            other => other,
        })
        .collect()
}

/// A formula as a line of text: models write simple ones as LaTeX.
fn formula(tex: &str) -> String {
    const SIGNS: [(&str, &str); 34] = [
        ("cdot", "·"), ("times", "×"), ("approx", "≈"), ("leq", "≤"), ("geq", "≥"), ("neq", "≠"),
        ("le", "≤"), ("ge", "≥"), ("ne", "≠"), ("pm", "±"), ("sim", "~"), ("propto", "∝"),
        ("infty", "∞"), ("to", "→"), ("rightarrow", "→"), ("Rightarrow", "⇒"), ("implies", "⇒"),
        ("sqrt", "√"), ("Omega", "Ω"), ("omega", "ω"), ("mu", "µ"), ("pi", "π"), ("tau", "τ"),
        ("alpha", "α"), ("beta", "β"), ("theta", "θ"), ("Delta", "Δ"), ("eta", "η"),
        ("lambda", "λ"), ("phi", "φ"), ("quad", "  "), ("ln", "ln"), ("log", "log"),
        ("parallel", "‖"),
    ];
    let mut out = String::new();
    let mut rest = tex;
    while let Some(first) = rest.chars().next() {
        rest = &rest[first.len_utf8()..];
        match first {
            '\\' => {
                let end = rest.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(rest.len());
                let (name, after) = rest.split_at(end);
                rest = after;
                if matches!(name, "frac" | "dfrac" | "tfrac") {
                    let over = group(&mut rest);
                    let under = group(&mut rest);
                    out.push_str(&format!("{}/{}", bracketed(&over), bracketed(&under)));
                } else if let Some((_, sign)) = SIGNS.iter().find(|sign| sign.0 == name) {
                    out.push_str(sign);
                    // The space after a name only ends it.
                    if !out.ends_with(['×', '·', '≈']) {
                        rest = rest.trim_start_matches(' ');
                    }
                } else if name.is_empty() {
                    // `\,` and the like are spaces, `\%` is itself.
                    let sign = rest.chars().next();
                    rest = &rest[sign.map_or(0, char::len_utf8)..];
                    out.extend(sign.map(|c| if ",;:! \\".contains(c) { ' ' } else { c }));
                }
            }
            '_' | '^' if rest.starts_with(['{', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9']) => {
                let text = group(&mut rest);
                let signs = if first == '_' { "₀₁₂₃₄₅₆₇₈₉" } else { "⁰¹²³⁴⁵⁶⁷⁸⁹" };
                let small = |c: char| signs.chars().nth(c.to_digit(10)? as usize);
                match text.chars().map(small).collect::<Option<String>>() {
                    Some(small) => out.push_str(&small),
                    None => out.extend([first.to_string(), text]),
                }
            }
            '{' | '}' => {}
            other => out.push(other),
        }
    }
    out.trim().to_string()
}

/// What is in the braces that `rest` begins with, as text, or its first
/// letter.
fn group(rest: &mut &str) -> String {
    let text = rest.trim_start();
    let mut depth = 0;
    for (at, letter) in text.char_indices() {
        depth += i32::from(letter == '{') - i32::from(letter == '}');
        if depth <= 0 {
            let (inside, after) = text.split_at(at + letter.len_utf8());
            *rest = after;
            return formula(inside);
        }
    }
    *rest = "";
    formula(text)
}

fn bracketed(text: &str) -> String {
    let simple = text.chars().all(|c| c.is_alphanumeric() || "_.,".contains(c));
    if simple { text.into() } else { format!("({text})") }
}

/// Draws `text` over the width of `ui`.
pub fn show(ui: &mut Ui, text: &str, highlighter: &Highlighter) {
    let all = blocks(text);
    ui.spacing_mut().item_spacing.y = 0.0;
    for (index, placed) in all.iter().enumerate() {
        ui.add_space(match &placed.block {
            _ if index == 0 => 0.0,
            Block::Heading(..) => 14.0,
            _ if placed.close => 4.0,
            _ => 8.0,
        });
        let depth = placed.depth as f32 * STEP + if placed.quote { 12.0 } else { 0.0 };
        let top = ui.cursor().top();
        let left = ui.max_rect().left();
        ui.push_id(index, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                ui.add_space(depth);
                if let Some(mark) = &placed.mark {
                    // Numbers end where the text begins, points are nearer
                    // to the middle.
                    let font = FontId::proportional(SIZE);
                    let galley = ui.painter().layout_no_wrap(mark.clone(), font, theme::FAINT);
                    let line = line_height(SIZE);
                    let y = top + (line - galley.size().y) / 2.0;
                    let x = left + depth - 6.0 - galley.size().x;
                    ui.painter().galley(pos2(x, y), galley, theme::FAINT);
                }
                let width = ui.available_width();
                ui.vertical(|ui| {
                    ui.set_width(width);
                    draw(ui, &placed.block, placed.quote, highlighter);
                });
            });
        });
        if placed.quote {
            let bar = Rect::from_min_max(pos2(left, top), pos2(left + 3.0, ui.cursor().top()));
            ui.painter().rect_filled(bar, 1.0, theme::GRID);
        }
    }
}

fn draw(ui: &mut Ui, block: &Block, quote: bool, highlighter: &Highlighter) {
    match block {
        Block::Heading(level, spans) => {
            let size = [18.0, 16.0, 14.5][usize::from(*level - 1).min(2)];
            let spans: Vec<Span> =
                spans.iter().map(|span| Span { bold: true, ..span.clone() }).collect();
            line(ui, &spans, size, Color32::WHITE);
        }
        Block::Text(spans) => {
            line(ui, spans, SIZE, if quote { theme::FAINT } else { theme::TEXT });
        }
        Block::Code(language, text) => code(ui, text, language, highlighter),
        Block::Rule => {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 5.0), egui::Sense::hover());
            ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, theme::GRID));
        }
        Block::Table(rows) => {
            egui::ScrollArea::horizontal().show(ui, |ui| {
                let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                // A long cell wraps, a short one keeps to itself.
                let widest = (ui.available_width() / columns as f32 * 1.4).max(90.0);
                let grid = egui::Grid::new("table").striped(true).spacing(vec2(16.0, 6.0));
                grid.max_col_width(widest).show(ui, |ui| {
                    for (index, row) in rows.iter().enumerate() {
                        for cell in row {
                            let bold = |span: &Span| Span {
                                bold: span.bold || index == 0,
                                ..span.clone()
                            };
                            let cell: Vec<Span> = cell.iter().map(bold).collect();
                            line(ui, &cell, SIZE - 0.5, theme::TEXT);
                        }
                        ui.end_row();
                    }
                });
            });
        }
    }
}

fn line_height(size: f32) -> f32 {
    (size * 1.42).round()
}

/// One text that wraps. The fonts have no bold letters, so those are drawn
/// twice, the second time a little to the right.
fn line(ui: &mut Ui, spans: &[Span], size: f32, colour: Color32) {
    let job = |only_bold: bool| {
        let mut job = LayoutJob::default();
        for span in spans {
            let colour = match span {
                _ if only_bold && !span.bold => Color32::TRANSPARENT,
                Span { link: true, .. } => theme::ACCENT,
                Span { bold: true, .. } | Span { code: true, .. } => Color32::WHITE,
                _ => colour,
            };
            let font_id = match span.code {
                true => FontId::monospace(size - 1.0),
                false => FontId::proportional(size),
            };
            let filled = span.code && !only_bold;
            let struck = Stroke::new(if span.struck { 1.0 } else { 0.0_f32 }, colour);
            let format = TextFormat {
                font_id,
                color: colour,
                italics: span.italic,
                strikethrough: struck,
                background: if filled { theme::CANVAS } else { Color32::TRANSPARENT },
                // The letters of code sit higher; this brings them down.
                line_height: Some(line_height(size) - if span.code { 4.0 } else { 0.0 }),
                valign: egui::Align::BOTTOM,
                ..Default::default()
            };
            job.append(&span.text, 0.0, format);
        }
        job
    };
    let shown = ui.add(Label::new(job(false)).selectable(true).wrap());
    if spans.iter().any(|span| span.bold) {
        let mut job = job(true);
        job.wrap.max_width = ui.available_width();
        let galley = ui.fonts(|fonts| fonts.layout_job(job));
        ui.painter().galley(shown.rect.min + vec2(0.45, 0.0), galley, Color32::TRANSPARENT);
    }
}

/// Code in a box of its own, which scrolls when it is wide.
pub fn code(ui: &mut Ui, text: &str, language: &str, highlighter: &Highlighter) {
    let frame = egui::Frame::NONE.fill(theme::CANVAS).corner_radius(4);
    frame.inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::horizontal().show(ui, |ui| {
            let named = cw_code::Language::named(language).map_or("", |language| language.id);
            let language = if language.is_empty() { "ecl" } else { named };
            let mut job = highlighter.job(text.trim_end(), language);
            job.wrap.max_width = f32::INFINITY;
            ui.add(Label::new(job).selectable(true).extend());
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(text: &str) -> Span {
        Span { text: text.into(), ..Default::default() }
    }

    /// The blocks in short: the mark, the depth and the text.
    fn short(text: &str) -> Vec<(String, usize, String)> {
        let text_of = |spans: &[Span]| spans.iter().map(|span| span.text.as_str()).collect();
        blocks(text)
            .into_iter()
            .map(|placed| {
                let text: String = match &placed.block {
                    Block::Heading(level, spans) => format!("h{level} {}", text_of(spans) as String),
                    Block::Text(spans) => text_of(spans),
                    Block::Code(language, text) => format!("{language}: {text}"),
                    Block::Rule => "---".into(),
                    Block::Table(rows) => format!("{} x {}", rows.len(), rows[0].len()),
                };
                (placed.mark.unwrap_or_default(), placed.depth, text)
            })
            .collect()
    }

    #[test]
    fn the_styles_of_a_line_are_told_apart() {
        let all = blocks("Set **R1** to `10k`, *not* 2 * 3 * 4.");
        let Block::Text(spans) = &all[0].block else { panic!("{all:?}") };
        assert_eq!(spans[1], Span { bold: true, ..span("R1") });
        assert_eq!(spans[3], Span { code: true, ..span("10k") });
        assert_eq!(spans[5], Span { italic: true, ..span("not") });
        let rest: String = spans[6..].iter().map(|span| span.text.as_str()).collect();
        assert_eq!(rest, " 2 * 3 * 4.");
    }

    #[test]
    fn lists_keep_their_marks_and_depth() {
        let text = "## Parts\n\n- **R1**: a\n  long one\n  - inner\n- C1\n\n3. three\n4. four\n\nEnd\nof it";
        let of = |mark: &str, depth, text: &str| (mark.to_string(), depth, text.to_string());
        assert_eq!(short(text), [
            of("", 0, "h2 Parts"),
            of("•", 1, "R1: a long one"),
            of("◦", 2, "inner"),
            of("•", 1, "C1"),
            of("3.", 1, "three"),
            of("4.", 1, "four"),
            of("", 0, "End of it"),
        ]);
    }

    #[test]
    fn code_tables_and_rules_are_blocks() {
        let text = "a\n```ecl\nR1 = 1\n```\n---\n\n| a | b |\n|---|---|\n| 1 | 2 |\n";
        let texts: Vec<String> = short(text).into_iter().map(|block| block.2).collect();
        assert_eq!(texts, ["a", "ecl: R1 = 1", "---", "2 x 2"]);
    }

    #[test]
    fn an_answer_that_is_being_written_is_no_trouble() {
        let text = "# A\n- **b `c` d\n  1. x\n```ecl\nR1\n```\n| a | b |\n|--|--|\n| $\\frac{1}{2}$ |";
        for end in (0..=text.len()).filter(|end| text.is_char_boundary(*end)) {
            blocks(&text[..end]);
        }
    }

    #[test]
    fn formulas_become_text() {
        for (tex, text) in [
            (r"f = \frac{1.44}{(R_1 + 2R_2) \cdot C}", "f = 1.44/((R₁ + 2R₂) · C)"),
            (r"10\,\text{k}\Omega", "10 kΩ"),
            (r"R_{th} = 10^{3}", "R_th = 10³"),
            (r"V \approx 5\%", "V ≈ 5%"),
        ] {
            assert_eq!(formula(tex), text);
        }
        assert_eq!(short("It costs $5 and $6.")[0].2, "It costs $5 and $6.");
    }

    /// What models like to write must not come out as empty boxes.
    #[test]
    fn there_is_a_letter_for_every_sign() {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |ctx| {
            let signs = "‑–—‐→←↔⇒⇐⇔↑↓≈≠≤≥±×·÷−√∞∝∥Ωµμπτωαβθλφη°²³⁰¹⁴⁵⁶⁷⁸⁹₀₁₂₃₄₅₆₇₈₉½•◦…“”‘’„\u{202f}\u{2009}✓✗✅❌⚠️▏";
            for font in [FontId::proportional(13.5), FontId::monospace(12.5)] {
                let lacks: String = plain(signs)
                    .chars()
                    .filter(|c| !c.is_whitespace() && !ctx.fonts(|f| f.has_glyph(&font, *c)))
                    .collect();
                assert_eq!(lacks, "", "{font:?}");
            }
        });
    }
}
