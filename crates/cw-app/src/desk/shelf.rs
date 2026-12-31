//! The catalogue of parts: categories, what is found, and the one picked
//! with its symbol, its footprint and its 3D model. [`crate::parts`] is what
//! it shows.

use eframe::egui::{
    self, Align, Align2, CursorIcon, FontId, Id, Key, Layout, Modifiers, Order, Rect, RichText,
    Sense, Ui, pos2, vec2,
};
use cw_kicad::installed::{self, Origin};
use cw_parts::easyeda::{self, CREDIT};
use cw_parts::catalogue::{PROJECT, USER};
use cw_parts::draft::{FAMILIES, Pin, as_name, pins_from};
use cw_parts::online::Offer;
use cw_parts::sites::SITES;
use cw_parts::{Draft, Entry, Filter, Sort};
use cw_pcb::Layer;
use cw_view3d::Viewer;

use super::{child, icons, icons::Icon};
use crate::highlight::Highlight;
use crate::layout::View;
use crate::nav::Nav;
use crate::parts::{Import, Job, Making, Pick, Picked, Preview, Shelf, Subject};
use crate::settings::Settings;
use crate::suggest;
use crate::view3d::Source;
use crate::workbench::Workbench;
use crate::{canvas, pcb, theme};

const ROW: f32 = 38.0;
/// From which width on the categories have a column of their own.
const WIDE: f32 = 780.0;

/// How the drawings of the part picked are looked at.
#[derive(Debug, Default)]
pub struct Look {
    symbol: Nav,
    footprint: Nav,
    viewer: Viewer,
    /// The part it was of.
    of: String,
}

impl Look {
    pub fn fit(&mut self) {
        self.symbol.fit();
        self.footprint.fit();
        self.viewer.fit();
    }

    /// Another part is looked at from the start.
    fn at(&mut self, id: &str) {
        if self.of != id {
            self.of = id.into();
            *self = Self { of: id.into(), ..Self::default() };
        }
    }
}

/// The controls in the area's header.
pub fn controls(ui: &mut Ui, shelf: &mut Shelf) {
    if ui.selectable_label(!shelf.online, "Libraries").clicked() {
        shelf.online = false;
        shelf.focus = true;
    }
    let sale = ui.selectable_label(shelf.online, "On sale");
    if sale.on_hover_text("Search the parts of JLCPCB and LCSC").clicked() {
        shelf.online = true;
        shelf.focus = true;
    }
    ui.separator();
    if ui.button("New…").on_hover_text("Make a part from a standard package").clicked() {
        shelf.making = Some(Making::fresh());
    }
    if ui.button("Import…").on_hover_text("Bring in KiCad files, or a .zip of them").clicked() {
        shelf.import = Some(Import::default());
    }
    if !shelf.online && ui.button("Reload").on_hover_text("Read the libraries on the disk again").clicked() {
        installed::changed();
    }
}

/// Draws the catalogue over all of `ui`.
pub fn show(ui: &mut Ui, shelf: &mut Shelf, look: &mut Look, workbench: &mut Workbench) {
    let rect = ui.max_rect().shrink2(vec2(8.0, 6.0));
    let wide = rect.width() >= WIDE;
    let (top, rest) = rect.split_top_bottom_at_y(rect.top() + 28.0);
    let mut bar = child(ui, "search", top, Layout::left_to_right(Align::Center));
    search(&mut bar, shelf);
    let mut rest = rest.with_min_y(rest.top() + 4.0);
    if shelf.watch.is_some() || !shelf.arrived.is_empty() {
        let (line, below) = rest.split_top_bottom_at_y(rest.top() + 28.0);
        let mut bar = child(ui, "arrivals", line, Layout::left_to_right(Align::Center));
        arrivals(&mut bar, shelf, workbench);
        rest = below.with_min_y(below.top() + 4.0);
    }
    if !shelf.online {
        // On two lines where one is too short.
        let height = if wide { 26.0 } else { 54.0 };
        let (line, below) = rest.split_top_bottom_at_y(rest.top() + height);
        let (first, second) = line.split_top_bottom_at_y(line.top() + 26.0);
        let mut bar = child(ui, "sorts", first, Layout::left_to_right(Align::Center));
        sorts(&mut bar, shelf);
        if wide {
            bar.separator();
            filters(&mut bar, shelf, false);
        } else {
            let second = second.with_min_y(second.top() + 2.0);
            let mut bar = child(ui, "filters", second, Layout::left_to_right(Align::Center));
            filters(&mut bar, shelf, true);
        }
        rest = below.with_min_y(below.top() + 4.0);
        if wide {
            let (left, right) = rest.split_left_right_at_x(rest.left() + 184.0);
            let mut side = child(ui, "groups", left.with_max_x(left.right() - 8.0), Layout::top_down(Align::Min));
            groups(&mut side, shelf);
            rest = right;
        }
    }
    // Beside the list where there is room, or else below it.
    let (list, detail) = if rest.width() >= 560.0 {
        let (list, detail) = rest.split_left_right_at_fraction(0.46);
        (list.with_max_x(list.right() - 8.0), detail)
    } else {
        let (list, detail) = rest.split_top_bottom_at_fraction(0.42);
        (list.with_max_y(list.bottom() - 6.0), detail)
    };
    let mut inner = child(ui, "list", list, Layout::top_down(Align::Min));
    match shelf.online {
        true => offers(&mut inner, shelf),
        false => entries(&mut inner, shelf),
    }
    let mut inner = child(ui, "detail", detail, Layout::top_down(Align::Min));
    // The dialog has it while that is open.
    if !shelf.large {
        self::detail(&mut inner, shelf, look, workbench);
    }
}

fn search(ui: &mut Ui, shelf: &mut Shelf) {
    let id = ui.id().with("search");
    let hint = match shelf.online {
        true => "A part number, or what it does; Enter searches",
        false => "Name, number or what it does",
    };
    let step = ui.memory(|memory| memory.has_focus(id)).then(|| {
        ui.input_mut(|input| {
            let down = input.count_and_consume_key(Modifiers::NONE, Key::ArrowDown) as isize;
            down - input.count_and_consume_key(Modifiers::NONE, Key::ArrowUp) as isize
        })
    });
    let online = shelf.online;
    let text = if online { &mut shelf.wish } else { &mut shelf.filter.text };
    let field = egui::TextEdit::singleline(text).id(id).hint_text(hint);
    let response = ui.add_sized(vec2(ui.available_width() - 28.0, 24.0), field);
    if std::mem::take(&mut shelf.focus) {
        response.request_focus();
    }
    let entered = response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
    if online {
        if shelf.searching() {
            ui.spinner();
        } else if entered {
            shelf.ask_sellers();
        }
        return;
    }
    if response.changed() {
        shelf.look();
    }
    if !shelf.filter.text.is_empty() && icons::button(ui, Icon::Close, "Clear").clicked() {
        shelf.filter.text.clear();
        shelf.focus = true;
    }
    if let Some(step) = step.filter(|step| *step != 0 && !shelf.found.is_empty()) {
        let last = shelf.found.len() as isize - 1;
        let row = shelf.row().map_or(0, |row| (row as isize + step).clamp(0, last)) as usize;
        shelf.show(shelf.found[row]);
        ui.ctx().data_mut(|data| data.insert_temp(Id::new("shelf row"), row));
    }
    if entered && !shelf.found.is_empty() {
        if shelf.row().is_none() {
            shelf.show(shelf.found[0]);
        }
        shelf.large = true;
    }
}

fn origin_name(origin: Option<Origin>) -> &'static str {
    match origin {
        None => "All libraries",
        Some(Origin::Project) => PROJECT,
        Some(Origin::User) => USER,
        Some(Origin::KiCad) => "KiCad",
    }
}

fn sorts(ui: &mut Ui, shelf: &mut Shelf) {
    let filter = &mut shelf.filter;
    let mut sort = filter.sort;
    ui.selectable_value(&mut sort, Sort::Part, "Parts");
    ui.selectable_value(&mut sort, Sort::Footprint, "Footprints");
    if sort != filter.sort {
        // The categories are others.
        *filter = Filter { sort, group: None, library: None, ..filter.clone() };
    }
}

fn filters(ui: &mut Ui, shelf: &mut Shelf, narrow: bool) {
    let filter = &mut shelf.filter;
    if narrow {
        let shown = filter.group.clone().unwrap_or_else(|| "All".into());
        egui::ComboBox::from_id_salt("group").width(120.0).selected_text(shown).show_ui(ui, |ui| {
            ui.selectable_value(&mut filter.group, None, "All");
            for group in &shelf.groups {
                let name = Some(group.name.clone());
                if ui.selectable_label(filter.group == name, &group.name).clicked() {
                    filter.group = name;
                    filter.library = None;
                }
            }
        });
    }
    egui::ComboBox::from_id_salt("origin").width(100.0).selected_text(origin_name(filter.origin)).show_ui(
        ui,
        |ui| {
            for origin in [None, Some(Origin::Project), Some(Origin::User), Some(Origin::KiCad)] {
                ui.selectable_value(&mut filter.origin, origin, origin_name(origin));
            }
        },
    );
    let what = if filter.sort == Sort::Part { "pins" } else { "pads" };
    let id = ui.id().with("pins");
    // What is typed, which is no number while it is empty.
    let mut text = filter.pins.map_or(String::new(), |pins| pins.to_string());
    if ui.add(egui::TextEdit::singleline(&mut text).id(id).hint_text("any").desired_width(34.0)).changed() {
        filter.pins = text.trim().parse().ok();
    }
    ui.weak(what);
    let complete = if filter.sort == Sort::Part { "With footprint" } else { "With 3D model" };
    ui.checkbox(&mut filter.complete, complete);
}

/// A line that can be picked, with a number at its end.
fn count_line(ui: &mut Ui, picked: bool, indent: f32, name: &str, count: usize) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 21.0), Sense::click());
    if picked || response.hovered() {
        let strength = if picked { 0.35 } else { 0.12 };
        ui.painter().rect_filled(rect, 4.0, theme::ACCENT.gamma_multiply(strength));
    }
    let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let small = FontId::proportional(11.5);
    let number = painter.text(rect.right_center() - vec2(6.0, 0.0), Align2::RIGHT_CENTER, count, small, theme::FAINT);
    let mut job = egui::text::LayoutJob::simple_singleline(name.into(), FontId::proportional(13.0), theme::TEXT);
    job.wrap = egui::text::TextWrapping::truncate_at_width((number.left() - rect.left() - indent - 12.0).max(20.0));
    let galley = painter.layout_job(job);
    painter.galley(pos2(rect.left() + 6.0 + indent, rect.center().y - galley.size().y / 2.0), galley, theme::TEXT);
    let label = name.to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::SelectableLabel, true, label.clone()));
    response.clicked()
}

fn groups(ui: &mut Ui, shelf: &mut Shelf) {
    let filter = &mut shelf.filter;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 1.0;
        let all = shelf.groups.iter().map(|group| group.count).sum();
        if count_line(ui, filter.group.is_none(), 0.0, "All", all) {
            (filter.group, filter.library) = (None, None);
        }
        for group in &shelf.groups {
            let open = filter.group.as_ref() == Some(&group.name);
            if count_line(ui, open && filter.library.is_none(), 0.0, &group.name, group.count) {
                filter.group = Some(group.name.clone());
                filter.library = None;
            }
            if !open || group.libraries.len() < 2 {
                continue;
            }
            for (library, count) in &group.libraries {
                let picked = filter.library.as_ref() == Some(library);
                if count_line(ui, picked, 14.0, &library.replace('_', " "), *count) {
                    filter.library = (!picked).then(|| library.clone());
                }
            }
        }
    });
}

/// A row of a list: a name, what it is and something short at the right.
fn row(ui: &mut Ui, rect: Rect, picked: bool, texts: [&str; 3], sense: Sense) -> egui::Response {
    let id = ui.id().with(("row", texts[0], rect.top().to_bits()));
    // Told here, for one that can be dragged too is not just a button.
    let response = ui.interact(rect, id, sense).on_hover_cursor(egui::CursorIcon::PointingHand);
    if picked || response.hovered() {
        let strength = if picked { 0.35 } else { 0.12 };
        ui.painter().rect_filled(rect, 4.0, theme::ACCENT.gamma_multiply(strength));
    }
    let painter = ui.painter().with_clip_rect(rect.shrink2(vec2(6.0, 0.0)).intersect(ui.clip_rect()));
    let small = FontId::proportional(11.5);
    let [name, about, end] = texts;
    let end = painter.text(pos2(rect.right() - 7.0, rect.top() + 11.0), Align2::RIGHT_CENTER, end, small.clone(), theme::FAINT);
    let line = |text: &str, font, colour, y: f32, width: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(20.0));
        let galley = painter.layout_job(job);
        painter.galley(pos2(rect.left() + 8.0, rect.top() + y - galley.size().y / 2.0), galley, colour);
    };
    line(name, FontId::proportional(13.5), theme::TEXT, 11.0, end.left() - rect.left() - 14.0);
    line(about, small, theme::FAINT, 27.0, rect.width() - 14.0);
    let label = name.to_string();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::SelectableLabel, true, label.clone()));
    response
}

/// What is being waited for from another site, or has come from there.
fn arrivals(ui: &mut Ui, shelf: &mut Shelf, workbench: &Workbench) {
    let name = |path: &std::path::PathBuf| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match shelf.arrived.as_slice() {
        [] => {
            let Some(watch) = &shelf.watch else { return };
            ui.spinner();
            let label = egui::Label::new(RichText::new("Download the part for KiCad: it will be offered here").color(theme::FAINT));
            ui.add(label.truncate()).on_hover_text(format!("Waiting for a file in {}", watch.folder.display()));
            if ui.button("Stop").clicked() {
                shelf.watch = None;
            }
        }
        arrived => {
            let told = match arrived {
                [only] => format!("{} was downloaded", name(only)),
                all => format!("{} parts were downloaded", all.len()),
            };
            let all = arrived.iter().map(name).collect::<Vec<_>>().join("\n");
            ui.add_enabled_ui(shelf.import.is_none(), |ui| {
                if ui.button("Import").on_hover_text("Into this project").clicked() {
                    shelf.accept(workbench);
                }
            });
            if ui.button("Leave it").clicked() {
                shelf.arrived.clear();
            }
            ui.add(egui::Label::new(told).truncate()).on_hover_text(all);
        }
    }
}

/// The menu of the sites that may have a part that is not here.
fn elsewhere(ui: &mut Ui, shelf: &mut Shelf, words: &str) {
    ui.menu_button("Other sites", |ui| {
        ui.weak("Opens in the browser; most ask for an account");
        for site in &SITES {
            if ui.button(site.name).on_hover_text(site.about).clicked() {
                let page = shelf.elsewhere(site, words);
                ui.ctx().open_url(egui::OpenUrl::new_tab(page));
                ui.close();
            }
        }
    });
}

/// What a line of text says when there is nothing to list.
fn nothing(ui: &mut Ui, title: &str, hint: &str) {
    ui.add_space(ui.available_height() * 0.3);
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(title).size(15.0));
        ui.add(egui::Label::new(RichText::new(hint).color(theme::FAINT)).wrap());
    });
}

/// [`elsewhere`] in the middle, under [`nothing`].
fn seek(ui: &mut Ui, shelf: &mut Shelf, words: &str) {
    if !words.trim().is_empty() {
        ui.add_space(6.0);
        ui.vertical_centered(|ui| elsewhere(ui, shelf, words));
    }
}

fn entries(ui: &mut Ui, shelf: &mut Shelf) {
    let Some(catalogue) = shelf.catalogue.clone() else {
        nothing(ui, "Reading the libraries", "This takes a second");
        return;
    };
    if shelf.found.is_empty() {
        if catalogue.entries.is_empty() {
            nothing(ui, "No libraries", "Install KiCad's libraries, or import a part");
        } else {
            nothing(ui, "Nothing like that", "Try fewer words or another category, look among the parts on sale, or make a new part");
            let words = shelf.filter.text.clone();
            seek(ui, shelf, &words);
        }
        return;
    }
    let current = shelf.row();
    let mut area = egui::ScrollArea::vertical().auto_shrink(false);
    if let Some(row) = ui.ctx().data_mut(|data| data.remove_temp::<usize>(Id::new("shelf row"))) {
        // The arrow keys keep what they pick in view.
        area = area.vertical_scroll_offset((row as f32 * ROW - ui.available_height() / 2.0).max(0.0));
    }
    // Another list begins at its top.
    let state = Id::new("shelf list");
    let asked = shelf.filter.clone();
    let changed = ui.ctx().data_mut(|data| {
        let last: &mut Option<Filter> = data.get_temp_mut_or_default(state);
        let changed = last.as_ref() != Some(&asked);
        *last = Some(asked);
        changed
    });
    if changed {
        area = area.vertical_scroll_offset(current.map_or(0.0, |row| (row as f32 - 2.0).max(0.0) * ROW));
    }
    ui.spacing_mut().item_spacing.y = 0.0;
    let (mut show, mut large) = (None, false);
    area.show_rows(ui, ROW, shelf.found.len(), |ui, rows| {
        for row in rows {
            let index = shelf.found[row];
            let entry = &catalogue.entries[index];
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let what = if entry.sort == Sort::Part { "pins" } else { "pads" };
            let end = format!("{}, {} {what}", entry.library().replace('_', " "), entry.pins);
            let texts = [entry.name(), &entry.description, &end];
            let part = entry.sort == Sort::Part;
            let sense = if part { Sense::click_and_drag() } else { Sense::click() };
            let response = self::row(ui, rect, current == Some(row), texts, sense);
            if part && response.drag_started() {
                egui::DragAndDrop::set_payload(ui.ctx(), Pick::of_entry(entry, &chosen(shelf, entry)));
            }
            if response.clicked() {
                show = Some(index);
            }
            large |= response.double_clicked();
        }
    });
    if let Some(index) = show {
        shelf.show(index);
        shelf.large |= large;
    }
}

/// The footprint chosen for an entry, when that is the one picked.
fn chosen(shelf: &Shelf, entry: &Entry) -> String {
    let picked = shelf.picked.as_ref().filter(|picked| picked.id() == entry.id);
    picked.map_or(entry.footprint.clone(), |picked| picked.footprint.clone())
}

fn price(offer: &Offer) -> String {
    offer.price.map_or(String::new(), |price| format!("${price:.4}, "))
}

fn offers(ui: &mut Ui, shelf: &mut Shelf) {
    if let Some(trouble) = &shelf.trouble {
        nothing(ui, "The search failed", trouble);
        return;
    }
    let Some(offers) = shelf.offers.take() else {
        let (title, hint) = match shelf.searching() {
            true => ("Searching", "This takes a second"),
            false => (
                "Parts on sale at JLCPCB and LCSC",
                "Search by part number or by words, such as \"ldo 3.3v sot-23\". What you type is sent to jlcsearch.tscircuit.com",
            ),
        };
        nothing(ui, title, hint);
        return;
    };
    if offers.is_empty() {
        nothing(ui, "Nothing like that", "Try the beginning of the part number");
        let words = shelf.wish.clone();
        seek(ui, shelf, &words);
    }
    let mut show = None;
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for offer in &offers {
            let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
            let subject = shelf.picked.as_ref().map(|picked| &picked.subject);
            let current = matches!(subject, Some(Subject::Offer { offer: other, .. }) if other.lcsc == offer.lcsc);
            let stock = format!("{}{} in stock", price(offer), offer.stock);
            let name = format!("{}  {}", offer.name, offer.package);
            if row(ui, rect, current, [&name, &offer.description, &stock], Sense::click()).clicked() {
                show = Some(offer.clone());
            }
        }
    });
    shelf.offers = Some(offers);
    if let Some(offer) = show {
        shelf.show_offer(&offer);
    }
}

/// Everything about the one picked.
fn detail(ui: &mut Ui, shelf: &mut Shelf, look: &mut Look, workbench: &mut Workbench) {
    let Some(mut picked) = shelf.picked.take() else {
        nothing(ui, "Pick a part", "Drag it onto the schematic to use it");
        return;
    };
    look.at(picked.id());
    let mut act = None;
    let draw = about(ui, shelf, &mut picked, workbench, &mut act);
    if let Some(problem) = &picked.preview.problem {
        ui.colored_label(theme::WARN, problem);
    }
    ui.add_space(4.0);
    previews(ui, &mut picked.preview, look);
    shelf.picked = Some(picked);
    if draw {
        shelf.draw(workbench);
    }
    if let Some(pick) = act
        && shelf.put(pick, workbench)
    {
        shelf.large = false;
    }
}

fn about(ui: &mut Ui, shelf: &mut Shelf, picked: &mut Picked, workbench: &Workbench, act: &mut Option<Pick>) -> bool {
    let mut draw = false;
    let pick = picked.pick();
    let Picked { subject, footprints, footprint, .. } = picked;
    let mut changed = false;
    match subject {
        Subject::Entry(entry) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(entry.name()).size(17.0).strong());
                ui.weak(format!("{} · {}", entry.group, entry.library()));
            });
            if !entry.description.is_empty() {
                ui.add(egui::Label::new(&entry.description).wrap());
            }
            if !entry.keywords.is_empty() {
                ui.add(egui::Label::new(RichText::new(&entry.keywords).small().color(theme::FAINT)).wrap());
            }
            ui.add_space(2.0);
            ui.horizontal_wrapped(|ui| {
                match &pick {
                    Some(pick) => use_button(ui, pick, "Add to the code", act),
                    None => {
                        if ui.button("New part with this…").clicked() {
                            let mut draft = Draft { footprint: entry.id.clone(), ..Draft::default() };
                            draft.with_pins(entry.pins);
                            shelf.making = Some(Making::new(draft));
                            shelf.large = false;
                        }
                    }
                }
                if entry.datasheet.starts_with("http")
                    && ui.button("Data sheet").on_hover_text(&entry.datasheet).clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&entry.datasheet));
                }
                if entry.sort == Sort::Part && entry.datasheet.starts_with("http") {
                    learn_button(ui, shelf, Some(&entry.id), || suggest::Source::Address(entry.datasheet.clone()));
                }
                if entry.sort == Sort::Part
                    && ui.button("Name it…").on_hover_text("Make a kind of part of your own from this").clicked()
                {
                    let draft = Draft {
                        name: as_name(entry.name()),
                        about: entry.description.clone(),
                        datasheet: if entry.datasheet.starts_with("http") { entry.datasheet.clone() } else { String::new() },
                        symbol: Some(entry.id.clone()),
                        footprint: footprint.clone(),
                        ..Draft::default()
                    };
                    shelf.making = Some(Making::new(draft));
                    shelf.large = false;
                }
                if entry.sort == Sort::Part {
                    elsewhere(ui, shelf, entry.name());
                }
                let what = if entry.sort == Sort::Part { "pins" } else { "pads" };
                ui.weak(format!("{} {what}", entry.pins));
            });
            if entry.sort == Sort::Part {
                ui.horizontal(|ui| {
                    ui.weak("Footprint");
                    let shown = if footprint.is_empty() { "The usual one" } else { footprint.as_str() };
                    let combo = egui::ComboBox::from_id_salt("footprint").selected_text(shown);
                    combo.width(ui.available_width() - 10.0).truncate().show_ui(ui, |ui| {
                        for id in footprints.iter() {
                            changed |= ui.selectable_value(footprint, id.clone(), id).changed();
                        }
                        if footprints.is_empty() {
                            ui.weak("The library names none that fits");
                        }
                    });
                });
            }
        }
        Subject::Offer { offer, draft } => {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(&offer.name).size(17.0).strong());
                ui.weak(format!("{} · LCSC C{}", offer.package, offer.lcsc));
            });
            ui.add(egui::Label::new(&offer.description).wrap());
            let basic = if offer.is_basic { ", placed by JLCPCB without a fee" } else { "" };
            ui.weak(format!("{}{} in stock{basic}", price(offer), offer.stock));
            ui.horizontal_wrapped(|ui| {
                if let Some(pick) = &pick {
                    let word = match draft.symbol {
                        _ if workbench.has_kind(&draft.name) => "Add another",
                        Some(_) => "Add to the code",
                        None => "Name its pins…",
                    };
                    use_button(ui, pick, word, act);
                }
                if ui.button("Change…").on_hover_text("Its name, symbol and footprint").clicked() {
                    shelf.making = Some(Making::new((**draft).clone()));
                    shelf.large = false;
                }
                let theirs = draft.symbol.as_deref().is_some_and(is_easyeda);
                if shelf.drawing() {
                    ui.spinner();
                } else if !theirs {
                    let button = ui.button("Drawings from EasyEDA");
                    let hint = "Fetch its symbol, footprint and 3D model into this project, under EasyEDA's licence";
                    draw = button.on_hover_text(hint).clicked();
                }
                if shelf.finding_sheet() {
                    ui.spinner();
                } else if ui.button("Data sheet").clicked() {
                    shelf.find_sheet(offer);
                }
                learn_button(ui, shelf, draft.symbol.as_deref(), || suggest::Source::Offer((**offer).clone()));
                if ui.button("Shop").on_hover_text(offer.page()).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(offer.page()));
                }
                elsewhere(ui, shelf, &offer.name);
            });
            if let Some(problem) = &shelf.undrawn {
                ui.colored_label(theme::WARN, problem);
            }
            let told = match &draft.symbol {
                Some(id) if is_easyeda(id) => format!("Drawn as {id}: check it with the data sheet"),
                Some(id) => format!("Drawn as {id}: check its pins with the data sheet"),
                None => "No library has a symbol for it".into(),
            };
            ui.weak(told);
            if draft.symbol.as_deref().is_some_and(is_easyeda) {
                credit(ui);
            }
        }
    }
    if changed {
        picked.look();
    }
    draw
}

/// The button that has a part's data sheet read for rules.
fn learn_button(ui: &mut Ui, shelf: &mut Shelf, symbol: Option<&str>, source: impl Fn() -> suggest::Source) {
    if shelf.learning {
        if ui.button("Stop reading").clicked() {
            shelf.learn = Some((String::new(), source()));
        }
        return;
    }
    let button = ui.add_enabled(symbol.is_some(), egui::Button::new("Learn rules"));
    let button = button.on_hover_text(
        "Fetch the data sheet into the project and have the assistant's model suggest rules of it, \
         for you to approve in Problems",
    );
    let button = button.on_disabled_hover_text("Rules are about pins: name them first");
    if let Some(symbol) = symbol
        && button.clicked()
    {
        shelf.learn = Some((symbol.to_string(), source()));
    }
}

/// The button that puts a part in the code; it can be dragged too.
fn use_button(ui: &mut Ui, pick: &Pick, word: &str, act: &mut Option<Pick>) {
    let button = egui::Button::new(RichText::new(word).color(egui::Color32::WHITE)).fill(theme::ACCENT.gamma_multiply(0.75));
    let response = ui.add(button.sense(Sense::click_and_drag()));
    if response.drag_started() {
        egui::DragAndDrop::set_payload(ui.ctx(), pick.clone());
    }
    if response.on_hover_text("Or drag it onto the schematic").clicked() {
        *act = Some(pick.clone());
    }
}

/// The symbol, the footprint and the 3D model in what room there is.
fn previews(ui: &mut Ui, preview: &mut Preview, look: &mut Look) {
    let room = ui.available_rect_before_wrap();
    if room.height() < 60.0 {
        return;
    }
    let gap = 6.0;
    let (upper, lower) = match preview.board.is_some() {
        true => {
            let (upper, lower) = room.split_top_bottom_at_fraction(0.5);
            (upper.with_max_y(upper.bottom() - gap), Some(lower))
        }
        false => (room, None),
    };
    let half = |rect: Rect| {
        let (left, right) = rect.split_left_right_at_fraction(0.5);
        (left.with_max_x(left.right() - gap / 2.0), right.with_min_x(right.left() + gap / 2.0))
    };
    // A footprint has no symbol, and is large then.
    let (sheet, footprint, model) = match (&preview.sheet, lower) {
        (Some(_), Some(lower)) => {
            let (left, right) = half(lower);
            (Some(upper), Some(left), Some(right))
        }
        (Some(_), None) => (Some(upper), None, None),
        (None, Some(lower)) => (None, Some(upper), Some(lower)),
        (None, None) => (None, None, None),
    };
    let nothing_lit = Highlight::default();
    if let (Some(rect), Some((schematic, drawing))) = (sheet, &preview.sheet) {
        let mut inner = framed(ui, "symbol", rect);
        let scene = canvas::Scene { schematic, drawing, thermal: None, lit: &nothing_lit, live: None, clickable: false };
        canvas::show(&mut inner, rect, &scene, &mut look.symbol);
        caption(&inner, rect, "Symbol");
    }
    if let (Some(rect), Some(board)) = (footprint, &preview.board) {
        let mut inner = framed(ui, "pads", rect);
        let scene = pcb::Scene { board, layer: Layer::Fcu, rats: &[], thermal: None, lit: &nothing_lit, body: true, clickable: false };
        pcb::show(&mut inner, rect, &scene, &mut look.footprint);
        caption(&inner, rect, "Footprint");
    }
    if let (Some(rect), Some(board)) = (model, &preview.board) {
        let has_model = preview.has_model();
        let mut inner = framed(ui, "model", rect);
        if !has_model {
            word(&inner, rect, "No 3D model");
            return;
        }
        let again = preview.view3d.update(|| Some(Source::Board(Box::new(board.clone()))));
        if let Some(again) = again {
            ui.ctx().request_repaint_after(again);
        }
        match preview.view3d.model() {
            Some(model) => {
                look.viewer.set_model(model);
                look.viewer.show(&mut inner, rect, &|_| false);
            }
            None => match preview.view3d.error() {
                Some(error) => word(&inner, rect, error),
                None => {
                    let size = vec2(18.0, 18.0);
                    egui::Spinner::new().paint_at(&inner, Rect::from_center_size(rect.center(), size));
                }
            },
        }
        caption(&inner, rect, &preview.model_of());
    }
}

fn framed(ui: &mut Ui, id: &str, rect: Rect) -> Ui {
    ui.painter().rect_filled(rect, 4.0, theme::CANVAS);
    child(ui, id, rect, Layout::top_down(Align::Min))
}

fn caption(ui: &Ui, rect: Rect, text: &str) {
    let at = rect.left_top() + vec2(8.0, 6.0);
    let width = (rect.width() - 16.0).max(40.0);
    let galley = ui.painter().layout(text.into(), FontId::proportional(11.5), theme::FAINT, width);
    ui.painter().galley(at, galley, theme::FAINT);
}

fn word(ui: &Ui, rect: Rect, text: &str) {
    let width = (rect.width() - 20.0).max(40.0);
    let galley = ui.painter().layout(text.into(), FontId::proportional(12.5), theme::FAINT, width);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, theme::FAINT);
}

// ---------------------------------------------------------------- dialogs

/// Draws the dialogs that are open: the part in full, a new one, an import.
pub fn dialogs(
    ctx: &egui::Context,
    shelf: &mut Shelf,
    look: &mut Look,
    workbench: &mut Workbench,
    settings: &mut Settings,
) {
    shelf.easyeda = settings.easyeda;
    if let Some(address) = shelf.open.take() {
        ctx.open_url(egui::OpenUrl::new_tab(address));
    }
    if shelf.large && shelf.picked.is_some() {
        let screen = ctx.screen_rect().size();
        let size = vec2((screen.x - 120.0).min(940.0), (screen.y - 100.0).min(720.0));
        let modal = egui::Modal::new(Id::new("part")).show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let mut inner = child(ui, "part", rect, Layout::top_down(Align::Min));
            detail(&mut inner, shelf, look, workbench);
        });
        if modal.should_close() {
            shelf.large = false;
        }
    }
    making(ctx, shelf, look, workbench);
    importing(ctx, shelf, workbench);
    if shelf.licence
        && let Some(accepted) = licence(ctx)
    {
        shelf.licence = false;
        if accepted {
            (settings.easyeda, shelf.easyeda) = (true, true);
            shelf.draw(workbench);
        }
    }
}

/// Shows the licence of EasyEDA's library, and returns what the user
/// answers.
pub fn licence(ctx: &egui::Context) -> Option<bool> {
    let mut answer = None;
    let modal = egui::Modal::new(Id::new("licence")).show(ctx, |ui| {
        ui.set_width(520.0);
        ui.heading("The licence of EasyEDA's library");
        ui.add_space(4.0);
        ui.label(format!("The drawings are of the {CREDIT}:"));
        ui.horizontal(|ui| {
            for page in easyeda::HOMEPAGES {
                ui.hyperlink(page);
            }
        });
        ui.add_space(8.0);
        for term in easyeda::TERMS {
            ui.add(egui::Label::new(term).wrap());
            ui.add_space(8.0);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let accept = RichText::new("I accept these terms").color(egui::Color32::WHITE);
            if ui.add(egui::Button::new(accept).fill(theme::ACCENT.gamma_multiply(0.75))).clicked() {
                answer = Some(true);
            }
            if ui.button("Cancel").clicked() {
                answer = Some(false);
            }
        });
    });
    answer.or(modal.should_close().then_some(false))
}

/// Whether a part or a footprint is of EasyEDA's library.
fn is_easyeda(id: &str) -> bool {
    id.split(':').next() == Some(easyeda::LIBRARY)
}

/// Says whose a drawing is, wherever one is used.
fn credit(ui: &mut Ui) {
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!("Copyright {CREDIT}. Commercial use is only allowed within EasyEDA."));
        ui.hyperlink_to("easyeda.com", easyeda::HOMEPAGES[0]);
    });
}

fn making(ctx: &egui::Context, shelf: &mut Shelf, look: &mut Look, workbench: &mut Workbench) {
    let Some(mut making) = shelf.making.take() else { return };
    let mut go = false;
    let mut close = false;
    let modal = egui::Modal::new(Id::new("making")).show(ctx, |ui| {
        let screen = ui.ctx().screen_rect().size();
        let size = vec2((screen.x - 120.0).min(900.0), (screen.y - 100.0).min(620.0));
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let (top, bottom) = rect.split_top_bottom_at_y(rect.bottom() - 34.0);
        let (left, right) = top.split_left_right_at_fraction(0.48);
        let mut form = child(ui, "form", left.with_max_x(left.right() - 12.0), Layout::top_down(Align::Min));
        self::form(&mut form, &mut making, shelf);
        let mut side = child(ui, "side", right, Layout::top_down(Align::Min));
        look.at("part being made");
        if making.preview.sheet.is_some() || making.preview.board.is_some() {
            previews(&mut side, &mut making.preview, look);
        } else {
            nothing(&mut side, "Nothing to draw yet", "Choose a package and name the pins");
        }
        let mut bar = child(ui, "buttons", bottom, Layout::right_to_left(Align::Center));
        let problem = making.draft.problem();
        let ready = problem.is_none();
        if bar.add_enabled(ready, egui::Button::new("Create")).clicked() {
            go = true;
        }
        if bar.button("Cancel").clicked() {
            close = true;
        }
        bar.checkbox(&mut making.place, "Use one right away");
        bar.with_layout(Layout::left_to_right(Align::Center), |ui| {
            let told = making.problem.clone().map(|text| (text, theme::BAD));
            let told = told.or(making.preview.problem.clone().filter(|_| ready).map(|text| (text, theme::WARN)));
            if let Some((text, colour)) = told.or(problem.map(|text| (text, theme::FAINT))) {
                ui.add(egui::Label::new(RichText::new(text).color(colour)).truncate());
            }
        });
    });
    if go {
        match workbench.add_kind(&making.draft.name, &making.draft.code()) {
            Ok(()) => {
                if making.place && let Pick::Draft { letters, draft } = making.pick()
                    && let Err(problem) = workbench.add_part(&letters, &draft.name)
                {
                    workbench.message = Some(problem);
                }
                return;
            }
            Err(problem) => making.problem = Some(problem),
        }
    }
    if !close && !modal.should_close() {
        shelf.making = Some(making);
    }
}

fn form(ui: &mut Ui, making: &mut Making, shelf: &Shelf) {
    ui.heading("New part");
    ui.add_space(6.0);
    let mut changed = false;
    let mut package = false;
    let field = |ui: &mut Ui, label: &str, text: &mut String, hint: &str| {
        ui.label(label);
        let field = egui::TextEdit::singleline(text).hint_text(hint).desired_width(f32::INFINITY);
        let changed = ui.add(field).changed();
        ui.end_row();
        changed
    };
    egui::Grid::new("fields").num_columns(2).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
        ui.label("Name");
        let name = egui::TextEdit::singleline(&mut making.draft.name).hint_text("ne555, as the code will call it");
        let name = ui.add(name.desired_width(f32::INFINITY));
        ui.end_row();
        changed |= name.changed();
        if std::mem::take(&mut making.focus) {
            name.request_focus();
        }
        field(ui, "What it is", &mut making.draft.about, "Precision timer");
        field(ui, "Data sheet", &mut making.draft.datasheet, "https://…");
        if making.draft.symbol.is_some() {
            ui.label("Symbol");
            ui.horizontal(|ui| {
                ui.monospace(making.draft.symbol.as_deref().unwrap_or_default());
                if ui.small_button("Use pins instead").clicked() {
                    let id = making.draft.symbol.take().unwrap_or_default();
                    let pins = cw_doc::kind_pins(&id, None).unwrap_or_default();
                    making.draft.pins = pins.into_iter().map(|(number, name)| Pin { number, name }).collect();
                    making.count = making.draft.pins.len();
                    changed = true;
                }
            });
            ui.end_row();
        }
        ui.label("Package");
        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("family").width(110.0).selected_text(FAMILIES[making.family].name).show_ui(ui, |ui| {
                for (index, family) in FAMILIES.iter().enumerate() {
                    package |= ui.selectable_value(&mut making.family, index, family.name).changed();
                }
            });
            egui::ComboBox::from_id_salt("count").width(60.0).selected_text(making.count.to_string()).show_ui(ui, |ui| {
                for count in FAMILIES[making.family].pins {
                    package |= ui.selectable_value(&mut making.count, *count, count.to_string()).changed();
                }
            });
            ui.weak("pins");
        });
        ui.end_row();
        ui.label("Footprint");
        let shown = if making.draft.footprint.is_empty() { "None: simple pads" } else { &making.draft.footprint };
        let shown = shown.to_string();
        egui::ComboBox::from_id_salt("which").width(ui.available_width() - 10.0).selected_text(shown).truncate().show_ui(ui, |ui| {
            changed |= ui.selectable_value(&mut making.draft.footprint, String::new(), "None: simple pads").changed();
            let found = shelf.catalogue.as_ref().map(|c| FAMILIES[making.family].footprints(c, making.count));
            for entry in found.unwrap_or_default().into_iter().take(80) {
                let picked = making.draft.footprint == entry.id;
                if ui.selectable_label(picked, entry.name()).on_hover_text(&entry.description).clicked() {
                    making.draft.footprint = entry.id.clone();
                    changed = true;
                }
            }
        });
        ui.end_row();
    });
    if package && let Some(catalogue) = &shelf.catalogue {
        making.repackage(catalogue);
    }
    if making.draft.symbol.is_none() {
        changed |= pins(ui, making);
    }
    if changed {
        making.look();
    }
}

fn pins(ui: &mut Ui, making: &mut Making) -> bool {
    let mut changed = false;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Pins").strong());
        if making.list.is_some() {
            if ui.small_button("Take the list").clicked() {
                let read = pins_from(&making.list.take().unwrap_or_default());
                if !read.is_empty() {
                    making.draft.pins = read;
                    changed = true;
                }
            }
            if ui.small_button("Cancel").clicked() {
                making.list = None;
            }
            return;
        }
        if ui.small_button("Paste a list…").on_hover_text("A pin in each line, such as 1 VCC").clicked() {
            making.list = Some(String::new());
        }
        if ui.small_button("Add a pin").clicked() {
            let count = making.draft.pins.len() + 1;
            making.draft.with_pins(count);
            changed = true;
        }
    });
    if let Some(list) = &mut making.list {
        let height = ui.available_height() - 6.0;
        egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
            let field = egui::TextEdit::multiline(list).hint_text("1 GND\n2 TRIG\n3 OUT\n…");
            ui.add(field.desired_width(f32::INFINITY).desired_rows(12).font(egui::TextStyle::Monospace));
        });
        return changed;
    }
    let mut gone = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for (index, pin) in making.draft.pins.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                let number = egui::TextEdit::singleline(&mut pin.number).desired_width(38.0);
                changed |= ui.add(number).changed();
                let name = egui::TextEdit::singleline(&mut pin.name).hint_text("name").desired_width(ui.available_width() - 34.0);
                changed |= ui.add(name).changed();
                if icons::button(ui, Icon::Close, "Remove the pin").clicked() {
                    gone = Some(index);
                }
            });
        }
    });
    if let Some(index) = gone {
        making.draft.pins.remove(index);
        changed = true;
    }
    changed
}

fn importing(ctx: &egui::Context, shelf: &mut Shelf, workbench: &Workbench) {
    let Some(import) = &mut shelf.import else { return };
    let (mut close, mut download) = (false, false);
    let modal = egui::Modal::new(Id::new("import")).show(ctx, |ui| {
        ui.set_width(460.0);
        ui.heading("Import parts");
        ui.add_space(4.0);
        ui.weak("KiCad symbols, footprints and 3D models, or a .zip of them as makers and part sites offer. Files can also be dropped on the catalogue.");
        ui.add_space(8.0);
        let busy = import.job.is_some() || import.picker.is_some();
        ui.add_enabled_ui(!busy, |ui| {
            ui.horizontal(|ui| {
                ui.label("For");
                ui.radio_value(&mut import.mine, false, "this project")
                    .on_hover_text("Kept in its folder library, with the code");
                ui.radio_value(&mut import.mine, true, "all my projects")
                    .on_hover_text(installed::user_folder().display().to_string());
            });
            ui.add_space(6.0);
            if ui.button("Choose files…").clicked() {
                let dialog = rfd::FileDialog::new()
                    .set_title("Import parts")
                    .add_filter("KiCad parts", &["kicad_sym", "kicad_mod", "zip", "step", "stp", "wrl"]);
                import.picker = Some(Job::start(move || dialog.pick_files()));
            }
            ui.add_space(6.0);
            ui.label("Or from an address");
            ui.horizontal(|ui| {
                let field = egui::TextEdit::singleline(&mut import.address)
                    .hint_text("https://github.com/…/Part.kicad_sym")
                    .desired_width(ui.available_width() - 90.0);
                let entered = ui.add(field).lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
                let ready = !import.address.trim().is_empty();
                download = ui.add_enabled(ready, egui::Button::new("Download")).clicked() || entered && ready;
            });
        });
        if let Some(problem) = &import.problem {
            ui.add_space(6.0);
            ui.colored_label(theme::BAD, problem);
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            close = ui.button("Close").clicked();
            if busy {
                ui.spinner();
            }
        });
    });
    if download {
        shelf.download(workbench);
    } else if close || modal.should_close() {
        shelf.import = None;
    }
}

// ---------------------------------------------------------------- dragging

/// The part dragged from the catalogue: draws it at the pointer and marks
/// where it can go. Returns it when it is let go there.
pub fn dropping(ui: &Ui, areas: &[(crate::layout::AreaId, View, Rect)]) -> Option<Pick> {
    let pick = egui::DragAndDrop::payload::<Pick>(ui.ctx())?;
    let at = ui.input(|input| input.pointer.latest_pos())?;
    let takes = |view: &View| matches!(view, View::Schematic | View::Editor | View::Pcb);
    let over = areas.iter().find(|area| area.2.contains(at) && takes(&area.1));
    if ui.input(|input| input.pointer.any_released()) {
        egui::DragAndDrop::clear_payload(ui.ctx());
        return over.map(|_| (*pick).clone());
    }
    let painter = ui.ctx().layer_painter(egui::LayerId::new(Order::Foreground, Id::new("dragged part")));
    if let Some(area) = over {
        painter.rect_filled(area.2, 5.0, theme::ACCENT.gamma_multiply(0.18));
        let edge = egui::Stroke::new(2.0_f32, theme::ACCENT);
        painter.rect_stroke(area.2, 5.0, edge, egui::StrokeKind::Inside);
    }
    ui.ctx().set_cursor_icon(if over.is_some() { CursorIcon::Copy } else { CursorIcon::Grabbing });
    let galley = painter.layout_no_wrap(pick.name().into(), FontId::proportional(13.0), egui::Color32::WHITE);
    let plate = Rect::from_min_size(at + vec2(14.0, 10.0), galley.size()).expand2(vec2(8.0, 4.0));
    painter.rect_filled(plate, 5.0, theme::ACCENT.gamma_multiply(0.9));
    painter.galley(plate.min + vec2(8.0, 4.0), galley, egui::Color32::WHITE);
    None
}

/// Files of parts that were dropped on the window.
pub fn dropped_files(ctx: &egui::Context) -> Vec<std::path::PathBuf> {
    let paths = ctx.input(|input| input.raw.dropped_files.iter().filter_map(|file| file.path.clone()).collect::<Vec<_>>());
    let ours = |path: &std::path::PathBuf| {
        let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase());
        path.is_dir() || ending.is_some_and(|e| ["zip", "kicad_sym", "kicad_mod"].contains(&e.as_str()))
    };
    if paths.iter().any(ours) { paths } else { Vec::new() }
}
