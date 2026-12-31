//! Changing the code of a project as someone changes its drawings: where a
//! part is, a track, a text. The code stays as it was written but for the
//! lines that this is about.

use cw_lang::Span;
use std::collections::BTreeSet;

use cw_lang::ast::{
    BoardItem, BoardText, Document, Item, Keepout, PartLabel, Plane, SheetBlock, SheetItem, SheetOf, Spot, Term, Track,
};
use cw_lang::units::Value;
use cw_pcb::Layer;

type Point = [f64; 2];

/// The sheet that something is on, as the code calls it.
#[derive(Debug, Clone, PartialEq)]
pub enum On {
    Whole,
    File(String),
    Use(String),
}

/// Changes to the code of one project, made together.
#[derive(Debug)]
pub struct Editor<'a> {
    document: &'a Document,
    texts: &'a [&'a str],
    /// What goes in place of a piece of the code.
    changes: Vec<(Span, String)>,
    /// New lines for the board.
    board: Vec<String>,
    /// New lines for the sheets.
    sheets: Vec<(On, String)>,
    /// New connections, each for the file with this number.
    connections: Vec<(u32, String)>,
    /// Whole blocks for the end of the first file.
    blocks: Vec<String>,
}

/// A number as someone would write it, to the nanometre.
pub fn number(value: f64) -> String {
    let rounded = (value * 1e6).round() / 1e6;
    // No minus before a zero.
    format!("{}", rounded + 0.0)
}

pub fn point([x, y]: Point) -> String {
    format!("{}, {}", number(x), number(y))
}

/// How the code calls a layer.
pub fn layer(layer: Layer) -> String {
    match layer {
        Layer::Fcu => "top".into(),
        Layer::Inner(number) => format!("inner{number}"),
        Layer::Bcu => "bottom".into(),
    }
}

/// An angle within a turn.
fn turn(degrees: f64) -> String {
    let degrees = degrees.rem_euclid(360.0);
    if degrees.abs() < 1e-6 { String::new() } else { format!(" rotated {}", number(degrees)) }
}

/// `place R1 at 10, 5 on bottom rotated 90`
pub fn place(part: &str, at: Point, rotation: f64, side: Layer) -> String {
    let on = if side == Layer::Bcu { " on bottom" } else { "" };
    format!("place {part} at {}{on}{}", point(at), turn(rotation))
}

/// A track through `corners`, each with the layer it goes on by and the pin
/// it is on, if any. `starts` is the layer of the first pin's pad, if it has
/// only one. The net is only named where no pin tells it.
pub fn track(
    net: &str,
    corners: &[(Point, Layer, Option<String>)],
    starts: Option<Layer>,
    width: Option<f64>,
) -> String {
    let mut line = "track ".to_string();
    if corners.iter().all(|corner| corner.2.is_none()) {
        line += &format!("{net} ");
    }
    let mut now = starts.unwrap_or(Layer::Fcu);
    for (index, (at, on, pin)) in corners.iter().enumerate() {
        if index > 0 {
            line += " to ";
        }
        line += &pin.clone().unwrap_or_else(|| point(*at));
        if *on != now && index + 1 < corners.len() {
            line += &format!(" on {}", layer(*on));
            now = *on;
        }
    }
    if let Some(width) = width {
        line += &format!(" width {}mm", number(width));
    }
    line
}

/// `keepout tracks, vias 0, 0 to 10, 10 on top`; without `what` it is free of
/// all copper, and without `on` that is so on all layers.
pub fn keepout(what: &[&str], corners: &[Point], on: &[&str]) -> String {
    let what = if what.is_empty() { String::new() } else { format!("{} ", what.join(", ")) };
    let corners: Vec<String> = corners.iter().map(|corner| point(*corner)).collect();
    let on = if on.is_empty() { String::new() } else { format!(" on {}", on.join(", ")) };
    format!("keepout {what}{}{on}", corners.join(" to "))
}

/// `plane GND on top within 0, 0 to 10, 0 to 10, 10`
pub fn plane(nets: &[&str], on: Option<&str>, within: Option<&[Point]>) -> String {
    let mut line = format!("plane {}", nets.join(", "));
    if let Some(on) = on {
        line += &format!(" on {on}");
    }
    if let Some(corners) = within {
        let corners: Vec<String> = corners.iter().map(|corner| point(*corner)).collect();
        line += &format!(" within {}", corners.join(" to "));
    }
    line
}

/// `text "v1.2" at 10, 5 on bottom rotated 90 size 1.5`
pub fn text(text: &cw_pcb::Text) -> String {
    let on = if text.layer == Layer::Bcu { " on bottom" } else { "" };
    let words = text.text.replace(['"', '\n', '\\'], " ");
    format!("text \"{words}\" at {}{on}{}{}", point(text.at), turn(text.rotation), size(text.size))
}

/// `stackup jlc04161h_7628`, or all its sheets for one of no maker.
pub fn stackup(stackup: &cw_pcb::Stackup) -> String {
    if !stackup.name.is_empty() {
        return format!("stackup {}", stackup.name);
    }
    let mut lines = "stackup {\n".to_string();
    for (index, copper) in stackup.copper.iter().enumerate() {
        lines += &format!("        copper {}um\n", number(copper * 1e3));
        if let Some(sheet) = stackup.between.get(index) {
            let kind = if sheet.core { "core" } else { "prepreg" };
            let er = (sheet.er * 1e3).round() / 1e3;
            lines += &format!("        {kind} {}mm {er}\n", number(sheet.thickness));
        }
    }
    lines + "    }"
}

fn size(size: f64) -> String {
    if (size - cw_pcb::board::LETTERS).abs() < 1e-9 { String::new() } else { format!(" size {}", number(size)) }
}

/// `via GND at 10, 5`, with its size and drill where they are its own.
pub fn via(net: &str, at: Point, size: Option<[f64; 2]>) -> String {
    let size = size.map_or(String::new(), |[size, drill]| format!(" {}mm {}mm", number(size), number(drill)));
    format!("via {net} at {}{size}", point(at))
}

/// `label R1 at 0, -2 rotated 90 size 0.8`; `None` leaves the name out.
pub fn label(part: &str, shown: Option<(Point, f64, f64)>) -> String {
    match shown {
        Some((at, rotation, high)) => format!("label {part} at {}{}{}", point(at), turn(rotation), size(high)),
        None => format!("label {part} off"),
    }
}

/// `place U1 at 20, 10 rotated 90 mirrored`, on a sheet.
pub fn put(part: &str, put: &cw_doc::Put) -> String {
    let mirrored = if put.mirrored { " mirrored" } else { "" };
    let (x, y) = put.at;
    format!("place {part} at {x}, {y}{}{mirrored}", turn(f64::from(put.turns) * 90.0))
}

impl<'a> Editor<'a> {
    /// `texts` are those of the files that `document` was read from.
    pub fn new(document: &'a Document, texts: &'a [&'a str]) -> Self {
        let (changes, board, sheets, connections, blocks) = Default::default();
        Self { document, texts, changes, board, sheets, connections, blocks }
    }

    pub(crate) fn items(&self) -> impl Iterator<Item = &'a BoardItem> + use<'a> {
        let boards = self.document.items.iter().filter_map(|item| match item {
            Item::Board(board) => Some(&board.items),
            _ => None,
        });
        boards.flatten()
    }

    /// The text of a piece of the code.
    pub fn code(&self, span: Span) -> &'a str {
        self.texts.get(span.file as usize).and_then(|text| text.get(span.start..span.end)).unwrap_or("")
    }

    // ----- pieces of it -----------------------------------------------------

    pub fn replace(&mut self, span: Span, text: String) {
        self.changes.push((span, text));
    }

    /// Takes an item away, with its line if it is alone there.
    pub fn delete(&mut self, span: Span) {
        let Some(text) = self.texts.get(span.file as usize) else { return };
        let before = text[..span.start].trim_end_matches([' ', '\t']);
        let after = text[span.end..].trim_start_matches([' ', '\t']);
        let first = before.is_empty() || before.ends_with('\n');
        let whole = match after.strip_prefix('\n') {
            Some(rest) if first => Span { start: before.len(), end: text.len() - rest.len(), ..span },
            _ if first && after.is_empty() => Span { start: before.len(), end: text.len(), ..span },
            _ => span,
        };
        self.changes.push((whole, String::new()));
    }

    /// Adds a line to the board.
    pub fn add(&mut self, line: String) {
        self.board.push(line);
    }

    /// Adds a block, or a line of its own, at the end of the first file.
    pub fn append(&mut self, block: String) {
        self.blocks.push(block);
    }

    /// Adds a connection to the file with the number `file`.
    pub fn connect(&mut self, file: u32, line: String) {
        self.connections.push((file, line));
    }

    // ----- parts and their names --------------------------------------------

    /// Puts a part somewhere on the board.
    pub fn place(&mut self, part: &str, at: Point, rotation: f64, side: Layer) {
        let line = place(part, at, rotation, side);
        match self.placed(part) {
            Some(span) => self.replace(span, line),
            None => self.add(line),
        }
    }

    /// Where the code places a part.
    pub fn placed(&self, part: &str) -> Option<Span> {
        self.items().find_map(|item| match item {
            BoardItem::Place(place) if place.part.name == part => Some(place.span),
            _ => None,
        })
    }

    /// Takes the lines that place what is in the circuit in use at `path`,
    /// and what goes with it, off the board.
    pub(crate) fn take_off(&mut self, path: &str) {
        let inside = |name: &str| name.strip_prefix(path).is_some_and(|rest| rest.starts_with('.'));
        let gone = self.items().filter_map(|item| match item {
            BoardItem::Place(place) if inside(&place.part.name) => Some(place.span),
            BoardItem::Label(label) if inside(&label.part.name) => Some(label.span),
            BoardItem::Via(via) if inside(&via.net.name) => Some(via.span),
            BoardItem::Track(track) => {
                let mut pins = track.corners.iter().filter_map(|corner| match &corner.at {
                    Spot::Pin(pin) => Some(inside(&pin.name)),
                    Spot::Point(_) => None,
                });
                let net = track.net.as_ref().is_some_and(|net| inside(&net.name));
                let foreign = track.net.as_ref().is_some_and(|net| net.name.contains('.')) && !net;
                let first = pins.next();
                let own = first.unwrap_or(net) && pins.all(|inside| inside) && !foreign;
                own.then_some(track.span)
            }
            _ => None,
        });
        gone.collect::<Vec<_>>().into_iter().for_each(|span| self.delete(span));
    }

    /// Writes a layout into the circuit at `circuit`.
    pub(crate) fn lay_out(&mut self, circuit: Span, lines: &[String]) {
        let Some(text) = self.texts.get(circuit.file as usize) else { return };
        let Some(end) = closing(text, circuit.start) else { return };
        let start = text[..end].trim_end_matches([' ', '\t']).len();
        let open = if text[..start].ends_with('\n') { "" } else { "\n" };
        let lines: String = lines.iter().map(|line| format!("        {line}\n")).collect();
        let at = Span { start, end: start, file: circuit.file };
        self.changes.push((at, format!("{open}    board {{\n{lines}    }}\n")));
    }

    /// Says where the name of a part is; its usual place with no `line`.
    pub fn label(&mut self, part: &str, line: Option<String>) {
        let old = self.items().find_map(|item| match item {
            BoardItem::Label(PartLabel { part: named, span, .. }) if named.name == part => Some(*span),
            _ => None,
        });
        match (old, line) {
            (Some(span), Some(line)) => self.replace(span, line),
            (Some(span), None) => self.delete(span),
            (None, line) => self.board.extend(line),
        }
    }

    /// Says what the board is made of, which tells its layers too.
    pub fn stackup(&mut self, stackup: &cw_pcb::Stackup) {
        let line = self::stackup(stackup);
        let mut old = None;
        for item in self.items() {
            match item {
                BoardItem::Layers(layers) => self.delete(layers.span),
                BoardItem::Stackup(said) => {
                    let text = self.texts.get(said.span.file as usize).copied().unwrap_or("");
                    let short = said.sheets.is_empty() && said.layers.is_empty() && said.name.is_some();
                    let end = closing(text, said.span.start).filter(|_| !short).map(|end| end + 1);
                    let whole = Span { end: end.unwrap_or(said.span.end), ..said.span };
                    match old {
                        None => old = Some(whole),
                        Some(_) => self.delete(whole),
                    }
                }
                _ => {}
            }
        }
        match old {
            Some(span) => self.replace(span, line),
            None => self.add(line),
        }
    }

    // ----- copper -----------------------------------------------------------

    pub fn track_at(&self, span: Span) -> Option<&'a Track> {
        self.items().find_map(|item| match item {
            BoardItem::Track(track) if track.span == span => Some(track),
            _ => None,
        })
    }

    pub fn plane_at(&self, span: Span) -> Option<&'a Plane> {
        self.items().find_map(|item| match item {
            BoardItem::Plane(plane) if plane.span == span => Some(plane),
            _ => None,
        })
    }

    pub fn keepout_at(&self, span: Span) -> Option<&'a Keepout> {
        self.items().find_map(|item| match item {
            BoardItem::Keepout(area) if area.span == span => Some(area),
            _ => None,
        })
    }

    pub fn text_at(&self, span: Span) -> Option<&'a BoardText> {
        self.items().find_map(|item| match item {
            BoardItem::Text(text) if text.span == span => Some(text),
            _ => None,
        })
    }

    /// Moves a corner of a track that is laid by hand. One on a pin stays:
    /// returns whether it could.
    pub fn move_corner(&mut self, track: Span, corner: usize, to: Point) -> bool {
        let Some(corner) = self.track_at(track).and_then(|track| track.corners.get(corner)) else {
            return false;
        };
        let Spot::Point([x, y]) = &corner.at else { return false };
        self.replace(x.span.to(y.span.end), point(to));
        true
    }

    /// Gives a track a new corner, after the one with this number.
    pub fn bend(&mut self, track: Span, after: usize, to: Point) {
        if let Some(corner) = self.track_at(track).and_then(|track| track.corners.get(after)) {
            let end = Span { start: corner.span.end, ..corner.span };
            self.replace(end, format!(" to {}", point(to)));
        }
    }

    /// The width of a track; that of its net with none.
    pub fn set_width(&mut self, track: Span, width: Option<f64>) {
        let Some(track) = self.track_at(track) else { return };
        let end = track.corners.last().map_or(track.span.end, |corner| corner.span.end);
        let width = width.map(|width| format!(" width {}mm", number(width))).unwrap_or_default();
        self.replace(Span { start: end, ..track.span }, width);
    }

    /// Whether the code says that the router leaves a net alone.
    pub fn is_off(&self, net: &str) -> bool {
        self.offs().any(|(_, nets)| nets.contains(&net))
    }

    /// The `route … off` lines, with their nets.
    fn offs(&self) -> impl Iterator<Item = (Span, Vec<&'a str>)> + use<'a> {
        self.items().filter_map(|item| match item {
            BoardItem::Route(route) if route.entries.iter().all(|entry| entry.off) => {
                Some((route.span, route.entries.iter().map(|entry| entry.net.name.as_str()).collect()))
            }
            _ => None,
        })
    }

    /// Leaves a net to the router, or not.
    pub fn set_off(&mut self, net: &str, off: bool) {
        if off == self.is_off(net) {
            return;
        }
        if off {
            self.add(format!("route {net} off"));
            return;
        }
        let lines: Vec<(Span, Vec<&str>)> = self.offs().filter(|(_, nets)| nets.contains(&net)).collect();
        for (span, mut nets) in lines {
            nets.retain(|other| *other != net);
            match nets.is_empty() {
                true => self.delete(span),
                false => self.replace(span, format!("route {} off", nets.join(", "))),
            }
        }
    }

    // ----- sheets -----------------------------------------------------------

    fn sheet_blocks(&self, on: &On) -> impl Iterator<Item = &'a SheetBlock> + use<'a> {
        let on = on.clone();
        self.document.items.iter().filter_map(move |item| match item {
            Item::Sheet(sheet) => match (&sheet.of, &on) {
                (SheetOf::Whole, On::Whole) => Some(sheet),
                (SheetOf::File { name, .. }, On::File(file)) => {
                    let short = |name: &str| name.trim_end_matches(".ecl").to_string();
                    (short(name) == short(file)).then_some(sheet)
                }
                (SheetOf::Use(name), On::Use(used)) => (name.name == *used).then_some(sheet),
                _ => None,
            },
            _ => None,
        })
    }

    /// Puts a part somewhere on a sheet; `None` leaves it to the program.
    pub fn put(&mut self, on: &On, part: &str, to: Option<&cw_doc::Put>) {
        let places = self.sheet_blocks(on).flat_map(|sheet| &sheet.items).filter_map(|item| match item {
            SheetItem::Place(place) if place.part.name == part => Some(place.span),
            _ => None,
        });
        // The last one counts.
        match (places.last(), to) {
            (Some(span), Some(to)) => self.replace(span, put(part, to)),
            (Some(span), None) => self.delete(span),
            (None, Some(to)) => self.sheets.push((on.clone(), put(part, to))),
            (None, None) => {}
        }
    }

    /// The parts that the code puts somewhere on a sheet.
    pub fn puts(&self, on: &On) -> Vec<&'a str> {
        let items = self.sheet_blocks(on).flat_map(|sheet| &sheet.items);
        let parts = items.filter_map(|item| match item {
            SheetItem::Place(place) => Some(place.part.name.as_str()),
            _ => None,
        });
        parts.collect()
    }

    /// How a net is drawn on a sheet.
    pub fn draw(&mut self, on: &On, net: &str, way: cw_doc::Way) {
        for item in self.sheet_blocks(on).flat_map(|sheet| &sheet.items) {
            let (word, nets, span) = match item {
                SheetItem::Tag(nets, span) => ("tag", nets, span),
                SheetItem::Wire(nets, span) => ("wire", nets, span),
                SheetItem::Place(_) => continue,
            };
            let rest: Vec<&str> = nets.iter().map(|name| name.name.as_str()).filter(|name| *name != net).collect();
            if rest.len() == nets.len() {
                continue;
            }
            match rest.is_empty() {
                true => self.delete(*span),
                false => self.replace(*span, format!("{word} {}", rest.join(", "))),
            }
        }
        match way {
            cw_doc::Way::Usual => {}
            cw_doc::Way::Tags => self.sheets.push((on.clone(), format!("tag {net}"))),
            cw_doc::Way::Wires => self.sheets.push((on.clone(), format!("wire {net}"))),
        }
    }

    // ----- connections ------------------------------------------------------

    /// Takes pins of a part off their net, wherever a connection of the
    /// circuit's own names them. `pins` are the numbers and names of all of
    /// the part's, and `off` which of them: it gets those that the code only
    /// names together with them, such as `U1.GND`. What the code connects in
    /// other ways stays, so the caller is to look at the nets after it.
    pub fn disconnect(&mut self, part: &str, pins: &[(String, String)], off: &mut BTreeSet<usize>) {
        let document = self.document;
        for item in &document.items {
            match item {
                Item::Connect(connect) => {
                    let mut loose = Loose { part, pins, off, more: Vec::new(), cut: false };
                    let pieces = loose.chain(self, &connect.chain);
                    if !loose.cut {
                        continue;
                    }
                    let mut chains = loose.more;
                    chains.splice(0..0, pieces);
                    let lines = chains.into_iter().map(|chain| chain.join(" -- "));
                    // One member alone connects nothing.
                    let lines: Vec<String> = lines.filter(|line| line.contains(" -- ")).collect();
                    let span = self.with_bracket(connect.span);
                    // Comments between its lines are to stay.
                    let remarks = self.code(span).lines().filter_map(|line| {
                        let at = [line.find('#'), line.find("//")].into_iter().flatten().min()?;
                        Some(line[at..].trim_end().to_string())
                    });
                    let lines: Vec<String> = remarks.chain(lines).collect();
                    match lines.is_empty() {
                        true => self.delete(span),
                        false => self.replace(span, lines.join("\n")),
                    }
                }
                Item::NetDecl(net) => {
                    for term in &net.terms {
                        let mut loose = Loose { part, pins, off, more: Vec::new(), cut: false };
                        // A part alone is there by the pin it is entered by.
                        let first = loose.chain(self, std::slice::from_ref(term)).swap_remove(0);
                        if loose.cut && first.is_empty() {
                            self.delete(term.span());
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// A statement whose first or last member is a group has that one's
    /// bracket at its end, which is not in its span.
    fn with_bracket(&self, span: Span) -> Span {
        let Some(text) = self.texts.get(span.file as usize) else { return span };
        let mut start = span.start;
        while let Some(before) = text[..start].trim_end().strip_suffix('(') {
            start = before.len();
        }
        let mut end = span.end;
        let count = |end: usize, bracket: char| text[start..end].matches(bracket).count();
        while count(end, '(') > count(end, ')') {
            let rest = text[end..].trim_start();
            if !rest.starts_with(')') {
                break;
            }
            end = text.len() - rest.len() + 1;
        }
        Span { start, end, ..span }
    }

    // ----- the result -------------------------------------------------------

    /// Where a new line goes in a block: after `last`, the item in it to go
    /// behind, or else at its start. With what goes before and after it.
    fn room(&self, block: Span, last: Option<Span>) -> (Span, bool) {
        let text = self.texts.get(block.file as usize).copied().unwrap_or("");
        let after = match last {
            Some(last) => last.end,
            None => block.start + text[block.start..].find('{').map_or(0, |at| at + 1),
        };
        let line = text[after..].find('\n').map_or(text.len(), |end| after + end);
        let rest = text[after..line].trim();
        // Something else may be on the line, such as the end of the block.
        let free = rest.is_empty() || rest.starts_with('#') || rest.starts_with("//");
        let at = if free { line } else { after };
        (Span { start: at, end: at, file: block.file }, free)
    }

    fn insert(&mut self, block: Span, last: Option<Span>, lines: &[String]) {
        if lines.is_empty() {
            return;
        }
        let (at, free) = self.room(block, last);
        let mut text: String = lines.iter().map(|line| format!("\n    {line}")).collect();
        if !free {
            text += "\n";
        }
        self.changes.push((at, text));
    }

    /// The files that are another now, by their numbers, with their texts.
    pub fn finish(mut self) -> Vec<(usize, String)> {
        let mut ends = std::mem::take(&mut self.blocks);
        self.finish_board(&mut ends);
        self.finish_sheets(&mut ends);
        for (file, line) in std::mem::take(&mut self.connections) {
            let here = |span: &Span| span.file == file;
            let lasts = self.document.items.iter().filter_map(|item| match item {
                Item::Connect(connect) => Some((1, connect.span)),
                Item::Assign(assign) => Some((0, assign.span)),
                _ => None,
            });
            let last = lasts.filter(|last| here(&last.1)).max_by_key(|last| (last.0, last.1.end));
            match last {
                Some((_, last)) => {
                    let (at, free) = self.room(last, Some(last));
                    let end = if free { "" } else { "\n" };
                    self.changes.push((at, format!("\n{line}{end}")));
                }
                None => ends.push(line),
            }
        }
        // From the last to the first, for the places to stay right.
        let mut changes = std::mem::take(&mut self.changes);
        changes.reverse();
        changes.sort_by_key(|(span, _)| std::cmp::Reverse((span.file, span.start, span.end)));
        let mut files: Vec<(usize, String)> = Vec::new();
        for (span, new) in changes {
            let file = span.file as usize;
            let Some(old) = self.texts.get(file) else { continue };
            let at = files.iter().position(|one| one.0 == file).unwrap_or_else(|| {
                files.push((file, old.to_string()));
                files.len() - 1
            });
            files[at].1.replace_range(span.start..span.end, &new);
        }
        if !ends.is_empty() {
            let at = files.iter().position(|one| one.0 == 0).unwrap_or_else(|| {
                files.push((0, self.texts.first().map_or(String::new(), |text| text.to_string())));
                files.len() - 1
            });
            for block in ends {
                let text = files[at].1.trim_end();
                let gap = if text.is_empty() { "" } else { "\n\n" };
                files[at].1 = format!("{text}{gap}{block}\n");
            }
        }
        files.retain(|(file, text)| self.texts.get(*file) != Some(&text.as_str()));
        files
    }

    fn finish_board(&mut self, ends: &mut Vec<String>) {
        let lines = std::mem::take(&mut self.board);
        if lines.is_empty() {
            return;
        }
        let boards: Vec<_> = self.document.items.iter().filter_map(|item| match item {
            Item::Board(board) => Some(board),
            _ => None,
        }).collect();
        let Some(first) = boards.first() else {
            let lines: Vec<String> = lines.iter().map(|line| format!("    {line}\n")).collect();
            ends.push(format!("board {{\n{}}}", lines.concat()));
            return;
        };
        let word = |line: &str| line.split(' ').next().unwrap_or("").to_string();
        let mut by_word: Vec<(String, Vec<String>)> = Vec::new();
        for line in lines {
            let word = word(&line);
            match by_word.iter_mut().find(|group| group.0 == word) {
                Some(group) => group.1.push(line),
                None => by_word.push((word, vec![line])),
            }
        }
        for (kind, lines) in by_word {
            // With others of its kind, or else at the end.
            let spans = |board: &&cw_lang::ast::BoardBlock| -> Vec<Span> { board.items.iter().map(span_of).collect() };
            let alike = boards.iter().rev().find_map(|board| {
                let like = spans(board).into_iter().rfind(|span| word(self.code(*span)) == kind);
                like.map(|like| (board.span, Some(like)))
            });
            let (block, last) = alike.unwrap_or_else(|| (first.span, spans(first).last().copied()));
            self.insert(block, last, &lines);
        }
    }

    fn finish_sheets(&mut self, ends: &mut Vec<String>) {
        let mut all = std::mem::take(&mut self.sheets);
        while let Some((on, _)) = all.first() {
            let on = on.clone();
            let (here, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|line| line.0 == on);
            all = rest;
            let lines: Vec<String> = here.into_iter().map(|line| line.1).collect();
            let block = self.sheet_blocks(&on).last();
            if let Some(block) = block {
                let last = block.items.last().map(|item| match item {
                    SheetItem::Place(place) => place.span,
                    SheetItem::Tag(_, span) | SheetItem::Wire(_, span) => *span,
                });
                self.insert(block.span, last, &lines);
                continue;
            }
            let name = match &on {
                On::Whole => String::new(),
                On::File(name) => format!("\"{name}\" "),
                On::Use(name) => format!("{name} "),
            };
            let lines: Vec<String> = lines.iter().map(|line| format!("    {line}\n")).collect();
            ends.push(format!("sheet {name}{{\n{}}}", lines.concat()));
        }
    }
}

/// Pins on their way off the nets.
struct Loose<'a> {
    part: &'a str,
    pins: &'a [(String, String)],
    off: &'a mut BTreeSet<usize>,
    /// Chains that are new beside those there were.
    more: Vec<Vec<String>>,
    /// Whether anything was cut.
    cut: bool,
}

impl Loose<'_> {
    /// Whether a member is one of the pins by its name.
    fn is_pin(&mut self, term: &Term) -> bool {
        let Term::Pin { owner, pin, .. } = term else { return false };
        if owner.name != self.part {
            return false;
        }
        let called = cw_doc::pin_called(self.pins, &pin.name);
        let hit = called.iter().any(|pin| self.off.contains(pin));
        if hit {
            self.off.extend(called);
        }
        hit
    }

    /// The members of a chain, in pieces where it was cut: the first still
    /// has what is before the chain, and the last what is after it. Either
    /// may be empty.
    fn chain(&mut self, code: &Editor, chain: &[Term]) -> Vec<Vec<String>> {
        let mut pieces: Vec<Vec<String>> = vec![Vec::new()];
        for (index, term) in chain.iter().enumerate() {
            let here = |pieces: &mut Vec<Vec<String>>, text: String| {
                if let Some(last) = pieces.last_mut() {
                    last.push(text);
                }
            };
            match term {
                _ if self.is_pin(term) => self.cut = true,
                // Through the part, from one of its pins to the other.
                Term::Net(name) if name.name == self.part && self.pins.len() == 2 => {
                    let enter = cw_doc::enters_by(&self.pins[1]);
                    let [before, after] = [enter, 1 - enter].map(|pin| self.off.contains(&pin));
                    if before {
                        pieces.push(Vec::new());
                    }
                    here(&mut pieces, name.name.clone());
                    if after {
                        pieces.push(Vec::new());
                    }
                    self.cut |= before || after;
                }
                Term::Group { branches, .. } => {
                    let mut left = Vec::new();
                    for branch in branches {
                        let mut parts = self.chain(code, branch);
                        if parts.len() == 1 {
                            left.extend(parts.pop().filter(|part| !part.is_empty()));
                            continue;
                        }
                        // What is left of it goes on by itself, on the side
                        // that it is still connected on.
                        let before = pieces.last().and_then(|piece| piece.last()).cloned();
                        let after = chain[index + 1..].iter().find(|next| !self.is_pin(next));
                        let after = after.map(|next| text_of(code, next));
                        if let Some(first) = parts.first_mut().filter(|part| !part.is_empty()) {
                            first.splice(0..0, before);
                        }
                        if let Some(last) = parts.last_mut().filter(|part| !part.is_empty()) {
                            last.extend(after);
                        }
                        self.more.extend(parts);
                    }
                    let mut left: Vec<String> = left.into_iter().map(|branch| branch.join(" -- ")).collect();
                    match left.len() {
                        0 => pieces.push(Vec::new()),
                        1 => here(&mut pieces, left.remove(0)),
                        _ => here(&mut pieces, format!("({})", left.join(", "))),
                    }
                }
                _ => here(&mut pieces, code.code(term.span()).to_string()),
            }
        }
        pieces
    }
}

/// A member of a chain as it is written.
fn text_of(code: &Editor, term: &Term) -> String {
    let Term::Group { branches, .. } = term else { return code.code(term.span()).to_string() };
    let chain = |branch: &Vec<Term>| {
        let members: Vec<String> = branch.iter().map(|term| text_of(code, term)).collect();
        members.join(" -- ")
    };
    format!("({})", branches.iter().map(chain).collect::<Vec<_>>().join(", "))
}

/// Where the block that opens first after `from` ends.
fn closing(text: &str, from: usize) -> Option<usize> {
    let mut depth = 0;
    let mut rest = text[from..].char_indices().peekable();
    while let Some((at, c)) = rest.next() {
        match c {
            '{' => depth += 1,
            '}' if depth == 1 => return Some(from + at),
            '}' => depth -= 1,
            '#' => while rest.next_if(|next| next.1 != '\n').is_some() {},
            '/' if rest.peek().is_some_and(|next| next.1 == '/') => {
                while rest.next_if(|next| next.1 != '\n').is_some() {}
            }
            '"' => _ = rest.find(|next| next.1 == '"'),
            _ => {}
        }
    }
    None
}

fn span_of(item: &BoardItem) -> Span {
    match item {
        BoardItem::Stackup(item) => item.span,
        BoardItem::Rules(item) => item.span,
        BoardItem::Place(item) => item.span,
        BoardItem::Route(item) => item.span,
        BoardItem::Layers(item) => item.span,
        BoardItem::Plane(item) => item.span,
        BoardItem::Keepout(item) => item.span,
        BoardItem::Area(item) => item.span,
        BoardItem::Pair(item) => item.span,
        BoardItem::Match(item) => item.span,
        BoardItem::Shape(item) => item.span,
        BoardItem::Holes(item) => item.span,
        BoardItem::Track(item) => item.span,
        BoardItem::Via(item) => item.span,
        BoardItem::Text(item) => item.span,
        BoardItem::Label(item) => item.span,
    }
}

/// The corners of a plane's region, four of a rectangle that the code gives
/// by two.
pub fn region(within: &[[Value; 2]]) -> Vec<Point> {
    let corners: Vec<Point> = within.iter().map(|at| at.each_ref().map(|v| v.length_mm())).collect();
    match corners.as_slice() {
        [a, b] => vec![*a, [b[0], a[1]], *b, [a[0], b[1]]],
        _ => corners,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_doc::{Put, Way};

    /// The code after some edits, which has to be sound.
    fn edited(code: &str, by: impl FnOnce(&mut Editor)) -> String {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}\n{code}");
        let texts = [code];
        let mut editor = Editor::new(&document, &texts);
        by(&mut editor);
        let files = editor.finish();
        assert!(files.len() < 2);
        let text = files.into_iter().next().map_or(code.to_string(), |file| file.1);
        let (_, problems, _) = cw_lang::parse(&text);
        assert!(problems.is_empty(), "{problems:?}\n{text}");
        text
    }

    const CODE: &str = "R1, R2 = 1k\nR1 -- out -- R2\n\nboard {\n    place R1 at 1, 2   # here\n    route all 0.2mm\n    track R1.2 to 15, 8 on bottom to R2.1 width 0.5mm\n}\n";

    fn track_span(code: &str) -> Span {
        let start = code.find("track").unwrap();
        Span::new(start, start + code[start..].find('\n').unwrap())
    }

    #[test]
    fn a_part_moves_in_its_line_and_a_new_one_comes_after_it() {
        let moved = edited(CODE, |e| e.place("R1", [3.5, -4.0], 90.0, Layer::Bcu));
        assert_eq!(moved, CODE.replace("place R1 at 1, 2", "place R1 at 3.5, -4 on bottom rotated 90"));
        let two = edited(CODE, |e| e.place("R2", [3.0, 4.0], 360.0, Layer::Fcu));
        assert_eq!(two, CODE.replace("# here\n", "# here\n    place R2 at 3, 4\n"));
        // The comment stays, for it may be about more than the part.
        let gone = edited(CODE, |e| { let at = e.placed("R1").unwrap(); e.delete(at) });
        assert!(!gone.contains("place") && gone.contains("# here"));
    }

    #[test]
    fn a_layout_is_written_at_the_end_of_its_circuit() {
        let code = "circuit f {\n    # not here }\n    R1 = 1k value=\"}\"\n    board { route all 1mm }\n}\nR2 = 1k\n";
        let at = Span::new(0, 40);
        let after = edited(code, |e| e.lay_out(at, &["place R1 at 0, 0".into()]));
        assert_eq!(after, code.replace("1mm }\n", "1mm }\n    board {\n        place R1 at 0, 0\n    }\n"));
        let short = edited("circuit f { R1 = 1k }\n", |e| e.lay_out(at.to(0), &["place R1 at 0, 0".into()]));
        assert_eq!(short, "circuit f { R1 = 1k\n    board {\n        place R1 at 0, 0\n    }\n }\n");
    }

    #[test]
    fn an_area_without_copper_is_written() {
        assert_eq!(keepout(&[], &[[0.0, 0.0], [5.0, 5.5]], &[]), "keepout 0, 0 to 5, 5.5");
        assert_eq!(keepout(&["tracks", "vias"], &[[1.0, 2.0], [5.0, 5.0]], &["top"]), "keepout tracks, vias 1, 2 to 5, 5 on top");
    }

    #[test]
    fn a_stackup_is_chosen_and_written_down() {
        let known = |name: &str| cw_pcb::stackup::known(name).unwrap().stackup();
        let code = "board {\n    size 50, 30\n    layers 4\n    plane GND\n}\n";
        let one = edited(code, |e| e.stackup(&known("jlc04161h_7628")));
        assert_eq!(one, "board {\n    size 50, 30\n    plane GND\n    stackup jlc04161h_7628\n}\n");
        let mut own = known("fr4_2");
        own.name.clear();
        let own = edited(&one, |e| e.stackup(&own));
        let sheets = "stackup {\n        copper 35um\n        core 1.5mm 4.5\n        copper 35um\n    }";
        assert_eq!(own, one.replace("stackup jlc04161h_7628", sheets));
        assert_eq!(edited(&own, |e| e.stackup(&known("jlc04161h_7628"))), one);
    }

    #[test]
    fn a_board_is_made_when_there_is_none() {
        let code = "R1 = 1k\n";
        assert_eq!(edited(code, |e| e.place("R1", [1.0, 2.0], 0.0, Layer::Fcu)), "R1 = 1k\n\nboard {\n    place R1 at 1, 2\n}\n");
        let short = edited("R1 = 1k\nboard { layers 4 }\n", |e| e.add("via GND at 1, 2".into()));
        assert_eq!(short, "R1 = 1k\nboard { layers 4\n    via GND at 1, 2\n }\n");
        let empty = edited("R1 = 1k\nboard {\n}\n", |e| e.add("via GND at 1, 2".into()));
        assert_eq!(empty, "R1 = 1k\nboard {\n    via GND at 1, 2\n}\n");
    }

    #[test]
    fn a_track_is_bent_and_widened() {
        let track = track_span(CODE);
        assert_eq!(
            edited(CODE, |e| assert!(e.move_corner(track, 1, [16.0, 9.5]))),
            CODE.replace("15, 8", "16, 9.5")
        );
        assert_eq!(edited(CODE, |e| assert!(!e.move_corner(track, 0, [16.0, 9.5]))), CODE);
        assert_eq!(
            edited(CODE, |e| e.bend(track, 1, [20.0, 8.0])),
            CODE.replace("on bottom", "on bottom to 20, 8")
        );
        assert_eq!(edited(CODE, |e| e.set_width(track, None)), CODE.replace(" width 0.5mm", ""));
        assert_eq!(edited(CODE, |e| e.set_width(track, Some(0.3))), CODE.replace("0.5mm", "0.3mm"));
        assert_eq!(edited(CODE, |e| e.delete(track)), CODE.replace("    track R1.2 to 15, 8 on bottom to R2.1 width 0.5mm\n", ""));
    }

    #[test]
    fn lines_say_what_is_drawn() {
        let pin = |name: &str| Some(name.to_string());
        let corners =
            [([0.0, 0.0], Layer::Fcu, pin("R1.2")), ([5.0, 0.123_456_7], Layer::Bcu, None), ([9.0, 1.0], Layer::Bcu, pin("R2.1"))];
        assert_eq!(track("out", &corners, Some(Layer::Fcu), None), "track R1.2 to 5, 0.123457 on bottom to R2.1");
        assert_eq!(track("GND", &[corners[1].clone(), corners[1].clone()], None, Some(0.4)), "track GND 5, 0.123457 on bottom to 5, 0.123457 width 0.4mm");
        assert_eq!(label("R1", None), "label R1 off");
        assert_eq!(label("R1", Some(([0.0, -2.0], 90.0, 1.0))), "label R1 at 0, -2 rotated 90");
        assert_eq!(plane(&["GND"], Some("top"), Some(&[[0.0, 0.0], [5.0, 5.0]])), "plane GND on top within 0, 0 to 5, 5");
    }

    #[test]
    fn the_router_is_told_to_leave_a_net_alone() {
        let off = edited(CODE, |e| e.set_off("out", true));
        assert_eq!(off, CODE.replace("0.2mm\n", "0.2mm\n    route out off\n"));
        assert_eq!(edited(&off, |e| e.set_off("out", false)), CODE);
        let two = CODE.replace("route all 0.2mm", "route out, GND off");
        assert_eq!(edited(&two, |e| e.set_off("out", false)), CODE.replace("all 0.2mm", "GND off"));
    }

    #[test]
    fn names_of_parts_come_and_go() {
        let there = edited(CODE, |e| e.label("R1", Some(label("R1", None))));
        assert!(there.contains("width 0.5mm\n    label R1 off\n}"), "{there}");
        assert_eq!(edited(&there, |e| e.label("R1", None)), CODE);
    }

    #[test]
    fn sheets_are_written_for_what_is_moved() {
        let to = Put { at: (20, -3), turns: 1, mirrored: true };
        let one = edited(CODE, |e| e.put(&On::Whole, "R1", Some(&to)));
        assert_eq!(one, format!("{CODE}\nsheet {{\n    place R1 at 20, -3 rotated 90 mirrored\n}}\n"));
        let two = edited(&one, |e| {
            e.put(&On::Whole, "R2", Some(&Put { at: (1, 2), turns: 0, mirrored: false }));
            e.draw(&On::Whole, "out", Way::Tags);
        });
        assert!(two.ends_with("mirrored\n    place R2 at 1, 2\n    tag out\n}\n"), "{two}");
        assert_eq!(edited(&two, |e| {
            e.put(&On::Whole, "R2", None);
            e.draw(&On::Whole, "out", Way::Usual);
        }), one);
        let wires = edited(&two, |e| e.draw(&On::Whole, "out", Way::Wires));
        assert!(wires.contains("wire out") && !wires.contains("tag"), "{wires}");
        let other = edited(CODE, |e| e.put(&On::File("power.ecl".into()), "R1", Some(&to)));
        assert!(other.contains("sheet \"power.ecl\" {"));
    }

    /// The connections of a circuit after pin `off` of `R1` is taken off.
    fn without(code: &str, off: usize) -> String {
        let pins = ["1", "2"].map(|pin| (pin.to_string(), String::new()));
        edited(code, |e| e.disconnect("R1", &pins, &mut BTreeSet::from([off])))
    }

    #[test]
    fn a_pin_is_taken_out_of_the_connections() {
        for (code, first, second) in [
            ("A -- R1 -- B\n", "R1 -- B\n", "A -- R1\n"),
            ("A -- C1 -- R1 -- B -- C\n", "A -- C1\nR1 -- B -- C\n", "A -- C1 -- R1\nB -- C\n"),
            ("A -- R1.1 -- B # why\n", "A -- B # why\n", "A -- R1.1 -- B # why\n"),
            ("R1.pin2 -- B\nX -- Y\n", "R1.pin2 -- B\nX -- Y\n", "X -- Y\n"),
            ("B -- (R1.1, C1.1, C2.1)\n", "B -- (C1.1, C2.1)\n", "B -- (R1.1, C1.1, C2.1)\n"),
            ("B -- (C2.1, (R1.1, C1.1))\n", "B -- (C2.1, C1.1)\n", "B -- (C2.1, (R1.1, C1.1))\n"),
            ("A -- (R1, C1) -- B\n", "A -- C1 -- B\nR1 -- B\n", "A -- C1 -- B\nA -- R1\n"),
            ("(R1.1, C1, C2) -- B\n", "(C1, C2) -- B\n", "(R1.1, C1, C2) -- B\n"),
            (
                "A -- (C2 -- R1, C1) -- B\n",
                "A -- C1 -- B\nA -- C2\nR1 -- B\n",
                "A -- C1 -- B\nA -- C2 -- R1\n",
            ),
            ("A -- # one\n  R1 -- B\n", "# one\nR1 -- B\n", "# one\nA -- R1\n"),
            ("net out { R1.1  C1.2 }\n", "net out {   C1.2 }\n", "net out { R1.1  C1.2 }\n"),
        ] {
            assert_eq!(without(code, 0), first, "{code}");
            assert_eq!(without(code, 1), second, "{code}");
        }
    }

    #[test]
    fn a_connection_comes_after_the_others() {
        let code = edited(CODE, |e| e.connect(0, "R1.1 -- VCC".into()));
        assert_eq!(code, CODE.replace("out -- R2\n", "out -- R2\nR1.1 -- VCC\n"));
    }
}
