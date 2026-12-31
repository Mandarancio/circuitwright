//! The board of a KiCad project as the lines of a `board` block.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use cw_kicad::sexpr::Sexp;
use cw_pcb::{Board, Footprint, Layer, copper};

use super::circuit::{Circuit, wrapped};
use super::{BOARD_VERSION, current, library, rules, lists, number, of, some, string};
use crate::edit;

type Point = [f64; 2];

/// How far corners may be apart and still be the same, in millimetres.
const NEAR: f64 = 0.02;

/// The board as its file has it.
pub(crate) struct Layout {
    pub board: Board,
    /// The expression of each of its footprints.
    pub footprints: Vec<Vec<Sexp>>,
    pub items: Vec<Sexp>,
}

impl Layout {
    /// Reads a board, by way of a copy in the folder `copy`.
    pub fn read(file: &Path, copy: &Path) -> Result<Self, String> {
        let there = copy.join(file.file_name().unwrap_or_default());
        let failed = |error: &dyn std::fmt::Display| format!("Cannot read {}: {error}", file.display());
        std::fs::copy(file, &there).map_err(|error| failed(&error))?;
        let items = current(&there, "pcb", BOARD_VERSION).ok_or_else(|| failed(&"it is no board of KiCad"))?;
        let text = std::fs::read_to_string(&there).map_err(|error| failed(&error))?;
        let board = cw_pcb::load(&text).map_err(|error| failed(&error))?;
        let footprints: Vec<Vec<Sexp>> =
            lists(&items, "footprint").filter(|entry| string(entry, 1).is_some()).map(<[Sexp]>::to_vec).collect();
        if footprints.len() != board.footprints.len() {
            return Err(failed(&"its parts cannot be read"));
        }
        Ok(Self { board, footprints, items })
    }

    /// The parts that are only a hole, in the order of their names.
    pub fn holes(&self) -> Vec<&Footprint> {
        let hole = |part: &&Footprint| matches!(part.pads.as_slice(), [only] if only.drill.is_some() && only.net == 0);
        let mut holes: Vec<&Footprint> = self.board.footprints.iter().filter(hole).collect();
        holes.sort_by_cached_key(|hole| super::circuit::order(&hole.reference));
        holes
    }
}

/// How a board is moved so that its corner at the top left is at 0, 0.
struct Moved(Point);

impl Moved {
    fn at(&self, at: Point) -> Point {
        [0, 1].map(|axis| ((at[axis] - self.0[axis]) * 1e6).round() / 1e6)
    }

    fn all(&self, points: &[Point]) -> Vec<Point> {
        points.iter().map(|point| self.at(*point)).collect()
    }
}

/// The lines of the block, that of its beginning and its end included.
pub(crate) fn code(
    layout: &Layout,
    circuit: &Circuit,
    name: &str,
    class: &serde_json::Value,
    classes: &[rules::Class],
    notes: &mut Vec<String>,
) -> Vec<String> {
    let board = &layout.board;
    let low = |axis: usize| board.outline.iter().map(|corner| corner[axis]).fold(f64::INFINITY, f64::min);
    let moved = Moved(if board.outline.is_empty() { [0.0; 2] } else { [low(0), low(1)] });
    let nets = circuit.on_board(board);
    let mut lines = vec![format!("board \"{}\" {{", name.replace(['"', '\\'], "_"))];
    let mut add = |line: String| lines.push(format!("    {line}"));

    match shape(&moved.all(&board.outline)) {
        Some(shape) => add(shape),
        None => notes.push("The board has no edge in KiCad: here it is a rectangle around the parts".into()),
    }
    match &board.stackup {
        Some(stackup) if !stackup.name.is_empty() => add(edit::stackup(stackup)),
        Some(stackup) if own_stackup(stackup).is_some() => add(own_stackup(stackup).unwrap_or_default()),
        _ if board.copper().len() > 2 => add(format!("layers {}", board.copper().len())),
        _ => {}
    }
    let (clearance, width, via) = design_rules(board, class, &mut add, notes);
    add(String::new());

    holes(layout, circuit, &moved, &mut add, notes);
    let mut parts: Vec<(&str, &Footprint, &Vec<Sexp>)> = Vec::new();
    for (there, entry) in board.footprints.iter().zip(&layout.footprints) {
        let part = circuit.parts.iter().find(|part| !part.left_out && part.reference == there.reference);
        if let Some(part) = part.filter(|part| parts.iter().all(|other| other.0 != part.name)) {
            parts.push((&part.name, there, entry));
        }
    }
    for (name, there, _) in &parts {
        let id = circuit.parts.iter().find(|part| part.name == *name).map(|part| part.footprint.as_str()).unwrap_or_default();
        let fitting = cw_pcb::library::footprint(id).ok().and_then(|known| library::fit(&known, there));
        let usual = if there.layer == Layer::Bcu { there.rotation + 180.0 } else { there.rotation };
        add(edit::place(name, moved.at(there.at), fitting.unwrap_or(usual), there.layer));
    }
    let placed: Vec<&str> = parts.iter().map(|part| part.0).collect();
    let absent: Vec<&str> = circuit
        .parts
        .iter()
        .filter(|part| !part.left_out && !placed.contains(&part.name.as_str()))
        .map(|part| part.name.as_str())
        .collect();
    if !absent.is_empty() {
        notes.push(format!("Not on the board in KiCad either: {}", some(&absent)));
    }
    add(String::new());
    for (name, there, entry) in &parts {
        add(edit::label(name, label(entry, there)));
    }
    for text in &board.texts {
        add(edit::text(&cw_pcb::Text { at: moved.at(text.at), ..text.clone() }));
    }
    add(String::new());

    planes(board, circuit, &nets, &moved, &mut add);
    for area in &board.keepouts {
        let bars = [("tracks", area.tracks), ("vias", area.vias), ("planes", area.planes)];
        let all = bars.iter().all(|(_, bars)| *bars);
        let what: Vec<&str> = bars.iter().filter(|(_, bars)| *bars && !all).map(|(what, _)| *what).collect();
        let what = if what.is_empty() { String::new() } else { format!("{} ", what.join(", ")) };
        add(corners(&format!("keepout {what}"), &moved.all(&area.polygon), &on_layers(board, &area.layers)));
    }
    for area in &board.areas {
        let name = match area.name.chars().all(|one| one.is_ascii_alphanumeric() || one == '_') && !area.name.starts_with(|one: char| one.is_ascii_digit()) {
            true => area.name.clone(),
            false => format!("\"{}\"", area.name.replace(['"', '\\'], "_")),
        };
        add(corners(&format!("area {name} "), &moved.all(&area.polygon), &on_layers(board, &area.layers)));
    }
    add(String::new());
    let laid = !board.segments.is_empty() || !board.vias.is_empty();
    rules::lines(classes, board, circuit, &nets, laid, (clearance, via), notes).into_iter().for_each(&mut add);
    // The width of a net in a class is that of the class, so it is told.
    let classed: Vec<usize> = classes.iter().flat_map(|class| &class.nets).copied().collect();
    tracks(board, circuit, &nets, &moved, (width, &classed), &mut add, notes);
    if !laid {
        add("# There are no tracks in KiCad yet. This line has them laid:".into());
        add("# route all".into());
    }
    let only_parts = |bars: &[Sexp]| {
        let bars = |what: &str| lists(bars, what).any(|bar| string(bar, 1) == Some("not_allowed"));
        (bars("pads") || bars("footprints")) && !(bars("tracks") || bars("vias") || bars("copperpour"))
    };
    let left = lists(&layout.items, "zone").filter(|zone| lists(zone, "keepout").any(only_parts)).count();
    if left > 0 {
        notes.push(format!("Areas to keep free of parts or pads, which the language has not: {left}"));
    }
    lines.push("}".into());
    // An empty line has no indent, and there are no two of them.
    let mut lines: Vec<String> = lines.into_iter().map(|line| line.trim_end().to_string()).collect();
    lines.dedup_by(|a, b| a.is_empty() && b.is_empty());
    lines
}

/// The end of a line for what is not on all layers.
fn on_layers(board: &Board, layers: &[Layer]) -> String {
    let copper = board.copper();
    let on: Vec<String> = copper.iter().filter(|layer| layers.is_empty() || layers.contains(layer)).map(|layer| edit::layer(*layer)).collect();
    if on.len() == copper.len() { String::new() } else { format!(" on {}", on.join(", ")) }
}

/// The line for one that the user has for all projects.
fn own_stackup(stackup: &cw_pcb::Stackup) -> Option<String> {
    let own = cw_doc::stackups::all(None).into_iter().filter_map(|own| Some(own.read.ok()?.1));
    own.into_iter().find(|own| own.alike(stackup)).map(|own| edit::stackup(&own))
}

/// The edge as `size` where it is a rectangle, round corners or not.
fn shape(outline: &[Point]) -> Option<String> {
    if outline.len() < 3 {
        return None;
    }
    let high = [0, 1].map(|axis| outline.iter().map(|corner| corner[axis]).fold(0.0, f64::max));
    // The corners are as round as the edge at the top is short of the whole.
    let top = outline.iter().filter(|corner| corner[1] < 1e-3).map(|corner| corner[0]).fold(f64::INFINITY, f64::min);
    let round = if top.is_finite() { (top * 1e3).round() / 1e3 } else { 0.0 };
    let known = cw_pcb::format::rectangle(high, round);
    let on = |points: &[Point], others: &[Point]| {
        points.iter().all(|point| {
            let sides = others.iter().zip(others.iter().cycle().skip(1));
            sides.map(|(a, b)| away(*point, *a, *b)).fold(f64::INFINITY, f64::min) < NEAR
        })
    };
    if on(outline, &known) && on(&known, outline) {
        let corner = if round > 0.0 { format!(" corner {}", edit::number(round)) } else { String::new() };
        return Some(format!("size {}{corner}", edit::point(high)));
    }
    Some(corners("outline ", outline, ""))
}

/// How far a point is from a line between two others.
fn away(at: Point, a: Point, b: Point) -> f64 {
    let (way, to) = ([b[0] - a[0], b[1] - a[1]], [at[0] - a[0], at[1] - a[1]]);
    let along = (to[0] * way[0] + to[1] * way[1]) / (way[0] * way[0] + way[1] * way[1]).max(1e-12);
    let along = along.clamp(0.0, 1.0);
    (to[0] - along * way[0]).hypot(to[1] - along * way[1])
}

/// Corners with `to` between them, which a line may end with.
fn corners(start: &str, corners: &[Point], end: &str) -> String {
    let corners: Vec<String> = corners.iter().map(|corner| edit::point(*corner)).collect();
    wrapped(start, &corners, " to ", end).replace("\n    ", "\n        ")
}

/// The size and drill that most vias have.
fn usual_via(board: &Board) -> Option<Point> {
    let mut sizes: BTreeMap<[i64; 2], usize> = BTreeMap::new();
    for via in &board.vias {
        *sizes.entry([via.size, via.drill].map(|v| (v * 1e4).round() as i64)).or_default() += 1;
    }
    sizes.iter().max_by_key(|size| size.1).map(|size| size.0.map(|v| v as f64 / 1e4))
}

/// The rules, by the default class of nets and by the vias there are.
/// Returns the usual distance between nets, width of a track and via.
fn design_rules(board: &Board, class: &serde_json::Value, add: &mut impl FnMut(String), notes: &mut Vec<String>) -> (f64, f64, Point) {
    let said = |name: &str| class[name].as_f64().filter(|size| *size > 0.0);
    let usual = cw_pcb::Rules::default();
    let via = usual_via(board).unwrap_or([said("via_diameter").unwrap_or(usual.via_size), said("via_drill").unwrap_or(usual.via_drill)]);
    let through = |via: &&cw_pcb::Via| via.on(Layer::Fcu) && via.on(Layer::Bcu);
    let blind = board.vias.iter().filter(|via| !through(via)).count();
    if blind > 0 {
        notes.push(format!("All vias go through all layers here; in KiCad these do not: {blind}"));
    }
    let (clearance, width) = (said("clearance").unwrap_or(usual.clearance), said("track_width").unwrap_or(0.2));
    add("rules {".into());
    add(format!("    clearance   {}mm", edit::number(clearance)));
    add(format!("    track_width {}mm", edit::number(width)));
    add(format!("    via         {}mm {}mm", edit::number(via[0]), edit::number(via[1])));
    add("}".into());
    (clearance, width, via)
}

/// The holes of the board, and what else of it is no part of the circuit.
fn holes(layout: &Layout, circuit: &Circuit, moved: &Moved, add: &mut impl FnMut(String), notes: &mut Vec<String>) {
    let placed = |there: &&Footprint| {
        circuit.parts.iter().any(|part| !part.left_out && part.reference == there.reference)
    };
    let holes = layout.holes();
    for hole in holes.iter().filter(|hole| !placed(hole)) {
        let only = &hole.pads[0];
        let size = only.drill.unwrap_or_default();
        add(format!("hole {} {}mm", edit::point(moved.at(hole.pad_centre(only))), edit::number(size)));
    }
    let others = layout.board.footprints.iter().filter(|there| !placed(there) && !holes.iter().any(|hole| std::ptr::eq(*hole, *there)));
    let others: Vec<&str> =
        others.map(|there| if there.reference.is_empty() { &there.library_id } else { &there.reference }).map(String::as_str).collect();
    if !others.is_empty() {
        notes.push(format!("On the board, but not in the schematic, so left out: {}", some(&others)));
    }
    // A circle cut out of the board is a hole too, another shape is not.
    let edge = |item: &[Sexp]| of(item, "layer") == Some("Edge.Cuts");
    let mut cut = 0;
    for circle in lists(&layout.items, "gr_circle").filter(|circle| edge(circle)) {
        let at = |name: &str| {
            let point = lists(circle, name).next()?;
            Some([number(point, 1)?, number(point, 2)?])
        };
        let (Some(centre), Some(end)) = (at("center"), at("end")) else { continue };
        let radius = (end[0] - centre[0]).hypot(end[1] - centre[1]);
        // Or it is the board itself.
        let round = layout.board.outline.iter().all(|corner| {
            ((corner[0] - centre[0]).hypot(corner[1] - centre[1]) - radius).abs() < NEAR
        });
        if !round {
            add(format!("hole {} {}mm", edit::point(moved.at(centre)), edit::number(2.0 * radius)));
        }
    }
    for shape in lists(&layout.items, "gr_rect").chain(lists(&layout.items, "gr_poly")).filter(|shape| edge(shape)) {
        let corner = lists(shape, "start").next().or_else(|| lists(lists(shape, "pts").next()?, "xy").next());
        let corner = corner.and_then(|corner| Some([number(corner, 1)?, number(corner, 2)?]));
        let outer = corner.is_some_and(|corner| {
            let outline = &layout.board.outline;
            outline.iter().any(|other| (other[0] - corner[0]).hypot(other[1] - corner[1]) < NEAR)
        });
        cut += usize::from(!outer);
    }
    if cut > 0 {
        notes.push(format!("Openings cut out of the board: {cut}"));
    }
}

/// Where the reference of a part is on the silkscreen: from the part, along
/// the axes of the board, with its angle and its size.
fn label(entry: &[Sexp], there: &Footprint) -> Option<(Point, f64, f64)> {
    let property = lists(entry, "property").find(|property| string(property, 1) == Some("Reference"))?;
    let hidden = lists(property, "hide").any(|hide| string(hide, 1) != Some("no"))
        || property.iter().any(|item| matches!(item, Sexp::Symbol(word) if word == "hide"));
    if hidden || !of(property, "layer").is_some_and(|layer| layer.ends_with(".SilkS") || layer.ends_with(".Silkscreen")) {
        return None;
    }
    let at = lists(property, "at").next()?;
    let place = cw_pcb::rotated([number(at, 1)?, number(at, 2)?], there.rotation);
    let font = lists(property, "effects").flat_map(|effects| lists(effects, "font")).next();
    let size = font.and_then(|font| number(lists(font, "size").next()?, 1)).unwrap_or(cw_pcb::board::LETTERS);
    Some((place.map(|v| (v * 1e3).round() / 1e3), number(at, 3).unwrap_or(0.0), size))
}

fn planes(board: &Board, circuit: &Circuit, nets: &HashMap<usize, usize>, moved: &Moved, add: &mut impl FnMut(String)) {
    let extent = |points: &[Point]| {
        let end = |pick: fn(f64, f64) -> f64, from: f64| {
            [0, 1].map(|axis| points.iter().map(|point| point[axis]).fold(from, pick))
        };
        [end(f64::min, f64::INFINITY), end(f64::max, f64::NEG_INFINITY)]
    };
    let [low, high] = extent(&board.outline);
    let mut whole: Vec<Layer> = Vec::new();
    // The one that fills the board is the one below, so it goes first.
    let mut zones: Vec<&cw_pcb::Zone> = board.zones.iter().filter(|zone| zone.net != 0).collect();
    zones.sort_by_key(|zone| (zone.layer, zone.priority));
    for zone in zones {
        let Some(net) = nets.get(&zone.net).and_then(|net| circuit.net_name(*net)) else { continue };
        let [from, to] = extent(&zone.polygon);
        // Up to a margin, which the copper keeps from the edge anyway.
        let all = zone.polygon.len() <= 5
            && !board.outline.is_empty()
            && (0..2).all(|axis| from[axis] <= low[axis] + cw_pcb::EDGE + 0.1 && to[axis] >= high[axis] - cw_pcb::EDGE - 0.1);
        let start = format!("plane {net} on {}", edit::layer(zone.layer));
        if all && !whole.contains(&zone.layer) {
            whole.push(zone.layer);
            add(start);
        } else {
            add(corners(&format!("{start} within "), &moved.all(&zone.polygon), ""));
        }
    }
}

fn tracks(
    board: &Board,
    circuit: &Circuit,
    nets: &HashMap<usize, usize>,
    moved: &Moved,
    // The usual width, and the nets whose class has one of its own.
    (usual, classed): (f64, &[usize]),
    add: &mut impl FnMut(String),
    notes: &mut Vec<String>,
) {
    let mut moved_board = board.clone();
    for track in &mut moved_board.segments {
        (track.start, track.end) = (moved.at(track.start), moved.at(track.end));
    }
    for via in &mut moved_board.vias {
        via.at = moved.at(via.at);
    }
    for part in &mut moved_board.footprints {
        part.at = moved.at(part.at);
    }
    // One without a length is nothing.
    moved_board.segments.retain(|track| track.start != track.end);
    let mut order: Vec<(&str, usize)> = Vec::new();
    let mut lost = 0;
    for net in &board.nets {
        match nets.get(&net.index).and_then(|net| circuit.net_name(*net)) {
            Some(name) => order.push((name, net.index)),
            None => {
                lost += board.segments.iter().filter(|track| track.net == net.index).count();
                lost += board.vias.iter().filter(|via| via.net == net.index).count();
            }
        }
    }
    if lost > 0 {
        notes.push(format!("Pieces of copper on nets that are not in the schematic, left out: {lost}"));
    }
    order.sort();
    let common = usual_via(board);
    for (name, net) in order {
        let mut runs: Vec<copper::Run> = Vec::new();
        for run in copper::runs(&moved_board, net, 0) {
            // Where the layer changes the language puts a via.
            let there = |at: Point| {
                moved_board.vias.iter().any(|via| via.net == net && (via.at[0] - at[0]).hypot(via.at[1] - at[1]) < 1e-6)
            };
            let bare = run.corners.windows(2).any(|two| two[0].1 != two[1].1 && !there(two[1].0));
            match bare {
                false => runs.push(run),
                true => runs.extend(run.segments.iter().map(|index| {
                    let track = &moved_board.segments[*index];
                    let corners = vec![(track.start, track.layer), (track.end, track.layer)];
                    copper::Run { corners, segments: vec![*index], ..run.clone() }
                })),
            }
        }
        for run in &runs {
            let corners: Vec<_> = run.corners.iter().map(|(at, layer)| (*at, *layer, None)).collect();
            let width = Some(run.width).filter(|width| classed.contains(&net) || (width - usual).abs() > 1e-6);
            let line = edit::track(name, &corners, None, width);
            let steps: Vec<String> = line.split(" to ").map(String::from).collect();
            add(wrapped("", &steps, " to ", "").replace("\n    ", "\n        "));
        }
        // Those of another size are told even where a track has them anyway.
        let loose = copper::loose_vias(&moved_board, net, 0, &runs);
        for via in moved_board.vias.iter().filter(|via| via.net == net) {
            let size = [via.size, via.drill];
            let own = common.is_some_and(|common| (0..2).any(|at| (common[at] - size[at]).abs() > 1e-4));
            if own || loose.contains(&via.at) {
                add(edit::via(name, via.at, own.then_some(size)));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edge_is_told_in_short_where_it_can_be() {
        let round = cw_pcb::format::rectangle([80.0, 50.0], 3.0);
        assert_eq!(shape(&round).unwrap(), "size 80, 50 corner 3");
        assert_eq!(shape(&[[80.0, 0.0], [80.0, 50.0], [0.0, 50.0], [0.0, 0.0]]).unwrap(), "size 80, 50");
        let other = [[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 30.0]];
        assert_eq!(shape(&other).unwrap(), "outline 0, 0 to 40, 0 to 40, 20 to 0, 30");
        assert_eq!(shape(&[]), None);
    }
}
