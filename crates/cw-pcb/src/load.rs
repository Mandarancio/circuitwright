//! Reading a `.kicad_pcb` file into a [`Board`].
//!
//! The reader takes the s-expression document [`cw_kicad::sexpr`] produces
//! and pulls out the parts the board model and the view need: nets, pads
//! (with their footprint origin and rotation, so the view can place them),
//! track segments, vias, zones, and the board thickness. Anything else in
//! the file — stackup, silkscreen, keepouts — is ignored; the board model is
//! the view's contract, not a full KiCad clone.

use std::collections::HashMap;

use cw_kicad::sexpr::{self, Sexp};

use crate::board::Keepout;
use crate::stackup::{STACKUPS, Sheet, Stackup};
use crate::board::{Area, 
    Board, Finish, Footprint, Layer, Model, Net, Pad, PadShape, Segment, Text, Via, Zone,
};

/// A load failure: the file is not a `.kicad_pcb`, or it cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadError {
    pub message: String,
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for LoadError {}

/// Parses a `.kicad_pcb` document.
///
/// `input` is the file's text. The document's top level is a
/// `(kicad_pcb ...)` form; anything else is an error.
pub fn load(input: &str) -> Result<Board, LoadError> {
    let top = sexpr::parse(input)
        .map_err(|e| LoadError { message: format!("sexpr parse: {e}") })?;
    let Some(root) = top.into_iter().next() else {
        return Err(LoadError { message: "empty document".into() });
    };
    let Sexp::List(items) = root else {
        return Err(LoadError { message: "top level is not a list".into() });
    };
    let Some(Sexp::Symbol(kind)) = items.first() else {
        return Err(LoadError { message: "top level is not a kicad_pcb form".into() });
    };
    if kind != "kicad_pcb" {
        return Err(LoadError { message: format!("not a kicad_pcb document: {kind}") });
    }
    let mut items = items;
    let named = number_nets(&mut items);
    let mut board = parse_board(&items[1..]);
    if !named.is_empty() {
        board.nets = named;
    }
    Ok(board)
}

/// KiCad 10 writes only the name of a net where older ones have its number,
/// and no table of them: puts numbers in place of the names, and gives the
/// table. Empty for a file that has numbers.
fn number_nets(items: &mut [Sexp]) -> Vec<Net> {
    fn walk(items: &mut [Sexp], known: &mut HashMap<String, usize>) {
        if let [Sexp::Symbol(head), net @ (Sexp::String(_) | Sexp::Symbol(_))] = items
            && head == "net"
        {
            let name = as_string(net).or(as_symbol(net)).unwrap_or_default().to_string();
            let next = known.len();
            let index = *known.entry(name).or_insert(next);
            let text = index.to_string();
            *net = Sexp::Number(sexpr::Number { value: index as f64, unit: None, text });
            return;
        }
        for item in items {
            if let Sexp::List(inner) = item {
                walk(inner, known);
            }
        }
    }
    let mut known = HashMap::from([(String::new(), 0)]);
    walk(items, &mut known);
    if known.len() == 1 {
        return Vec::new();
    }
    let mut nets: Vec<Net> = known.into_iter().map(|(name, index)| Net { index, name }).collect();
    nets.sort_by_key(|net| net.index);
    nets
}

/// A `.kicad_mod` document: its copper pads and its 3D models.
pub(crate) fn footprint(input: &str) -> Option<Footprint> {
    let Sexp::List(items) = sexpr::parse(input).ok()?.into_iter().next()? else { return None };
    if head(&items) != Some("footprint") {
        return None;
    }
    let mut footprint = parse_footprint(&items)?;
    footprint.pads.retain(|pad| pad.drill.is_some() || !pad.layers.is_empty());
    Some(footprint)
}

/// `(model <path> (offset (xyz x y z)) (scale …) (rotate …))`, unless it is
/// hidden.
fn parse_model(fields: &[Sexp]) -> Option<Model> {
    let hidden = |item: &Sexp| {
        as_symbol(item) == Some("hide")
            || as_list(item).is_some_and(|inner| {
                head(inner) == Some("hide") && inner.get(1).and_then(as_symbol) == Some("yes")
            })
    };
    if fields.iter().any(hidden) {
        return None;
    }
    let has = |name: &str| fields.iter().filter_map(as_list).any(|inner| head(inner) == Some(name));
    let triple = |name: &str, otherwise: f64| {
        let inner = fields.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
        let xyz = inner.and_then(|inner| inner.get(1)).and_then(as_list);
        [1, 2, 3].map(|index| xyz.and_then(|v| as_number(v.get(index)?)).unwrap_or(otherwise))
    };
    Some(Model {
        path: as_string(fields.get(1)?)?.to_string(),
        offset: match has("offset") {
            true => triple("offset", 0.0),
            // Before KiCad 6 it was in inches.
            false => triple("at", 0.0).map(|inches| inches * 25.4),
        },
        scale: triple("scale", 1.0),
        rotate: triple("rotate", 0.0),
    })
}

fn parse_board(items: &[Sexp]) -> Board {
    let mut board = Board::default();
    let mut edges = Vec::new();
    for item in items {
        let Some(fields) = as_list(item) else { continue };
        let Some(name) = head(fields) else { continue };
        match name {
            "net" => {
                if let Some(net) = parse_net(fields) {
                    board.nets.push(net);
                }
            }
            "footprint" => {
                if let Some(footprint) = parse_footprint(fields) {
                    board.footprints.push(footprint);
                }
            }
            "segment" => {
                if let Some(segment) = parse_segment(fields) {
                    board.segments.push(segment);
                }
            }
            // A curved track, as short straight ones.
            "arc" => {
                let points = arc(fields).unwrap_or_default();
                if let Some(track) = parse_segment(fields) {
                    let pieces = points.windows(2);
                    board.segments.extend(pieces.map(|ends| Segment { start: ends[0], end: ends[1], ..track.clone() }));
                }
            }
            "via" => {
                if let Some(via) = parse_via(fields) {
                    board.vias.push(via);
                }
            }
            "zone" => {
                match fields.iter().filter_map(as_list).find(|inner| head(inner) == Some("keepout")) {
                    Some(bars) => {
                        let name = fields.iter().filter_map(as_list).find(|inner| head(inner) == Some("name"));
                        let name = name.and_then(|name| name.get(1)).and_then(as_string).unwrap_or_default();
                        if let Some(area) = parse_keepout(fields, bars) {
                            if !name.is_empty() {
                                let (layers, polygon) = (area.layers.clone(), area.polygon.clone());
                                board.areas.push(Area { name: name.to_string(), layers, polygon, clearance: None });
                            }
                            board.keepouts.extend(Some(area).filter(|area| area.tracks || area.vias || area.planes));
                        }
                    }
                    None => board.zones.extend(parse_zones(fields)),
                }
            }
            "gr_text" => board.texts.extend(parse_text(fields)),
            "gr_line" | "gr_arc" | "gr_rect" | "gr_poly" | "gr_circle" => edges.extend(parse_edge(name, fields)),
            "layers" => {
                let names = fields[1..].iter().filter_map(as_list).filter_map(|l| l.get(1));
                board.layers = names.filter_map(as_string).filter_map(Layer::from_name).collect();
                board.layers.sort();
            }
            "setup" => {
                let stackup = fields.iter().filter_map(as_list).find(|inner| head(inner) == Some("stackup"));
                board.stackup = stackup.and_then(parse_stackup);
            }
            "general" => {
                if let Some(thickness) = parse_thickness(fields) {
                    board.thickness = thickness;
                }
            }
            _ => {}
        }
    }
    board.outline = outline(edges);
    // Net indices may be sparse or unsorted; the model indexes by KiCad's
    // net number, so pad the table up to the largest index seen.
    let max_index = board.nets.iter().map(|net| net.index).max().unwrap_or(0);
    for index in 0..=max_index {
        if !board.nets.iter().any(|net| net.index == index) {
            board.nets.push(Net { index, name: String::new() });
        }
    }
    board.nets.sort_by_key(|net| net.index);
    board
}

/// A line on the layer of the board's edge, as its points.
fn parse_edge(kind: &str, fields: &[Sexp]) -> Option<Vec<[f64; 2]>> {
    let field = |name: &str| fields.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
    if field("layer").and_then(|layer| layer.get(1)).and_then(as_string) != Some("Edge.Cuts") {
        return None;
    }
    let at = |name: &str| field(name).and_then(numbers).map(|(x, y)| [x, y]);
    let turn = std::f64::consts::TAU;
    Some(match kind {
        "gr_poly" => {
            let mut corners = parse_polygon(fields);
            corners.extend(corners.first().copied());
            corners
        }
        "gr_rect" => {
            let (a, b) = (at("start")?, at("end")?);
            vec![a, [b[0], a[1]], b, [a[0], b[1]], a]
        }
        "gr_circle" => {
            let (centre, end) = (at("center")?, at("end")?);
            around(centre, (end[0] - centre[0]).hypot(end[1] - centre[1]), 0.0, turn).collect()
        }
        "gr_arc" => arc(fields)?,
        _ => vec![at("start")?, at("end")?],
    })
}

/// Points along a circle from an angle, by so much.
fn around(centre: [f64; 2], radius: f64, from: f64, by: f64) -> impl Iterator<Item = [f64; 2]> {
    let steps = ((by.abs() / std::f64::consts::FRAC_PI_2 * 8.0).ceil() as usize).max(1);
    (0..=steps).map(move |step| {
        let (sin, cos) = (from + by * step as f64 / steps as f64).sin_cos();
        [centre[0] + radius * cos, centre[1] + radius * sin]
    })
}

/// The points along an arc given by its `start`, `mid` and `end`.
fn arc(fields: &[Sexp]) -> Option<Vec<[f64; 2]>> {
    let field = |name: &str| fields.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
    let at = |name: &str| field(name).and_then(numbers).map(|(x, y)| [x, y]);
    let turn = std::f64::consts::TAU;
    let (a, m, b) = (at("start")?, at("mid")?, at("end")?);
    let square = |p: [f64; 2]| p[0] * p[0] + p[1] * p[1];
    let d = 2.0 * (a[0] * (m[1] - b[1]) + m[0] * (b[1] - a[1]) + b[0] * (a[1] - m[1]));
    if d.abs() < 1e-9 {
        return Some(vec![a, b]);
    }
    let (sa, sm, sb) = (square(a), square(m), square(b));
    let centre = [
        (sa * (m[1] - b[1]) + sm * (b[1] - a[1]) + sb * (a[1] - m[1])) / d,
        (sa * (b[0] - m[0]) + sm * (a[0] - b[0]) + sb * (m[0] - a[0])) / d,
    ];
    let angle = |p: [f64; 2]| (p[1] - centre[1]).atan2(p[0] - centre[0]);
    let (from, by) = (angle(a), (angle(b) - angle(a)).rem_euclid(turn));
    let by = if (angle(m) - from).rem_euclid(turn) <= by { by } else { by - turn };
    let mut points: Vec<[f64; 2]> =
        around(centre, (a[0] - centre[0]).hypot(a[1] - centre[1]), from, by).collect();
    // Its ends are those of the lines next to it.
    let last = points.len() - 1;
    (points[0], points[last]) = (a, b);
    Some(points)
}

/// The largest closed line of those that make up the edge: the others are
/// cut out within it.
fn outline(mut edges: Vec<Vec<[f64; 2]>>) -> Vec<[f64; 2]> {
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 0.01;
    let mut best = Vec::new();
    while let Some(mut line) = edges.pop() {
        while !near(line[0], line[line.len() - 1]) {
            let end = line[line.len() - 1];
            let next = edges.iter().position(|edge| near(edge[0], end) || near(edge[edge.len() - 1], end));
            let Some(next) = next else { break };
            let mut next = edges.swap_remove(next);
            if !near(next[0], end) {
                next.reverse();
            }
            line.extend(next.into_iter().skip(1));
        }
        if line.len() > 3 && near(line[0], line[line.len() - 1]) {
            line.pop();
            if crate::area(&line) > crate::area(&best) {
                best = line;
            }
        }
    }
    best
}

/// `(net <index> <name>)` — the name is escaped in the file; the sexpr
/// reader already decoded it.
fn parse_net(fields: &[Sexp]) -> Option<Net> {
    let index = as_number(fields.get(1)?)? as usize;
    let name = as_string(fields.get(2)?)?.to_string();
    Some(Net { index, name })
}

/// What `(setup (stackup …))` says of the copper and what is between it.
fn parse_stackup(fields: &[Sexp]) -> Option<Stackup> {
    let mut stackup = Stackup::new(Vec::new(), Vec::new());
    let mut sheets: Vec<Sheet> = Vec::new();
    for fields in fields.iter().filter_map(as_list).filter(|inner| head(inner) == Some("layer")) {
        // A dielectric may be of several sheets, one after `addsublayer`.
        let mut parts: Vec<HashMap<&str, &Sexp>> = vec![HashMap::new()];
        for field in &fields[1..] {
            match field {
                Sexp::Symbol(word) if word == "addsublayer" => parts.push(HashMap::new()),
                _ => {
                    let inner = as_list(field).and_then(|inner| Some((head(inner)?, inner.get(1)?)));
                    if let (Some((name, value)), Some(part)) = (inner, parts.last_mut()) {
                        part.insert(name, value);
                    }
                }
            }
        }
        let number = |part: &HashMap<&str, &Sexp>, name: &str| part.get(name).and_then(|value| as_number(value));
        let kind = parts[0].get("type").and_then(|kind| as_string(kind)).unwrap_or_default().to_string();
        match kind.as_str() {
            "copper" => {
                if !stackup.copper.is_empty() {
                    stackup.between.push(Sheet::joined(&std::mem::take(&mut sheets))?);
                }
                stackup.copper.push(number(&parts[0], "thickness")?);
            }
            "core" | "prepreg" => {
                for part in &parts {
                    let (thickness, er) = (number(part, "thickness")?, number(part, "epsilon_r").unwrap_or(4.5));
                    sheets.push(Sheet { core: kind == "core", thickness, er: er.max(1.0) });
                }
            }
            "Top Solder Mask" => {
                let mask = &mut stackup.mask;
                if let Some(thickness) = number(&parts[0], "thickness") {
                    (mask.over_copper, mask.over_board) = (thickness, 2.0 * thickness);
                }
                mask.er = number(&parts[0], "epsilon_r").unwrap_or(mask.er);
            }
            _ => {}
        }
    }
    if stackup.copper.len() < 2 {
        return None;
    }
    // The file does not tell all that is known of a maker's.
    let known = STACKUPS.iter().map(|known| known.stackup()).find(|known| known.alike(&stackup));
    Some(known.unwrap_or(stackup))
}

fn parse_thickness(fields: &[Sexp]) -> Option<f64> {
    for item in fields {
        let Some(inner) = as_list(item) else { continue };
        if head(inner) == Some("thickness") {
            return inner.get(1).and_then(as_number);
        }
    }
    None
}

/// `(footprint <lib_id> ...)` with `(at x y rot)`, `(layer)`, `(property
/// "Reference" ...)`, and `(pad ...)` children.
fn parse_footprint(fields: &[Sexp]) -> Option<Footprint> {
    let library_id = as_string(fields.get(1)?)?.to_string();

    let mut reference = String::new();
    let mut uuid = String::new();
    let mut at = [0.0_f64; 2];
    let mut rotation = 0.0;
    let mut layer = Layer::Fcu;
    let mut pads = Vec::new();
    let mut windows = Vec::new();
    let mut models = Vec::new();
    let mut keepouts = Vec::new();

    for item in &fields[1..] {
        let Some(inner) = as_list(item) else { continue };
        let Some(name) = head(inner) else { continue };
        match name {
            "model" => models.extend(parse_model(inner)),
            "zone" => {
                let bars = inner.iter().filter_map(as_list).find(|field| head(field) == Some("keepout"));
                let area = bars.and_then(|bars| parse_keepout(inner, bars));
                keepouts.extend(area.filter(|area| area.tracks || area.vias || area.planes));
            }
            "at" => {
                if let Some(values) = point(inner) {
                    at = values;
                    rotation = inner.get(3).and_then(as_number).unwrap_or(0.0);
                }
            }
            "uuid" => {
                if let Some(value) = inner.get(1).and_then(as_string) {
                    uuid = value.to_string();
                }
            }
            "layer" => {
                if let Some(l) = inner.get(1).and_then(as_string).and_then(Layer::from_name) {
                    layer = l;
                }
            }
            "property" => {
                if inner.get(1).and_then(as_string) == Some("Reference")
                    && let Some(value) = inner.get(2).and_then(as_string)
                {
                    reference = value.to_string();
                }
            }
            "pad" => {
                if let Some(mut pad) = parse_pad(inner) {
                    pad.footprint = uuid.clone();
                    let window = pad.layers.is_empty() && pad.drill.is_none() && pad.finish.is_some();
                    if window { windows.push(pad) } else { pads.push(pad) }
                }
            }
            _ => {}
        }
    }

    Some(Footprint {
        library_id,
        reference,
        uuid,
        at,
        rotation,
        layer,
        pads,
        windows,
        models,
        keepouts,
    })
}

/// `(gr_text "v1.2" (at 10 5 90) (layer "F.SilkS") …)`, if it is on the
/// silkscreen.
fn parse_text(fields: &[Sexp]) -> Option<Text> {
    let of = |name: &str| fields.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
    let layer = match of("layer")?.get(1).and_then(as_string)? {
        "F.SilkS" => Layer::Fcu,
        "B.SilkS" => Layer::Bcu,
        _ => return None,
    };
    let at = of("at")?;
    let number = |index: usize| at.get(index).and_then(as_number);
    let font = of("effects").and_then(|all| all.iter().filter_map(as_list).find(|i| head(i) == Some("font")));
    let size = font.and_then(|all| all.iter().filter_map(as_list).find(|i| head(i) == Some("size")));
    let justify = of("effects").and_then(|all| all.iter().filter_map(as_list).find(|i| head(i) == Some("justify")));
    let is = |word: &str| justify.is_some_and(|all| all.iter().any(|item| as_symbol(item) == Some(word)));
    let mut text = Text {
        text: fields.get(1).and_then(as_string)?.to_string(),
        at: [number(1)?, number(2)?],
        rotation: number(3).unwrap_or(0.0),
        size: size.and_then(|size| size.get(1).and_then(as_number)).unwrap_or(crate::board::LETTERS),
        layer,
    };
    // The place in the file is that of an edge of the text, if it says so.
    let towards = |after: &str, before: &str| f64::from(i8::from(is(after)) - i8::from(is(before))) / 2.0;
    let [width, height] = text.extent();
    let across = towards("left", "right") * width * if is("mirror") { -1.0 } else { 1.0 };
    let [x, y] = crate::board::rotated([across, towards("top", "bottom") * height], text.rotation);
    text.at = [text.at[0] + x, text.at[1] + y];
    Some(text)
}

/// The sides that `F.Mask` or `*.Paste` is on.
fn sides(name: &str) -> &'static [Layer] {
    match name.split('.').next() {
        Some("F") => &[Layer::Fcu],
        Some("B") => &[Layer::Bcu],
        _ => &[Layer::Fcu, Layer::Bcu],
    }
}

/// A piece of the copper of a pad of its own shape, as polygons.
fn primitive(fields: &[Sexp]) -> Vec<Vec<[f64; 2]>> {
    let field = |name: &str| fields.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
    let at = |name: &str| field(name).and_then(point);
    let width = field("width").and_then(|width| width.get(1)).and_then(as_number).unwrap_or(0.0);
    let filled = field("fill").and_then(|fill| fill.get(1)).and_then(as_symbol).is_some_and(|fill| !["no", "none"].contains(&fill));
    // A closed line is filled or not, and a line has a width.
    let (line, closed) = match head(fields) {
        Some("gr_poly") => {
            let points = field("pts").into_iter().flatten().filter_map(as_list).flat_map(|inner| match head(inner) {
                Some("arc") => arc(inner).unwrap_or_default(),
                _ => point(inner).into_iter().collect(),
            });
            (points.collect::<Vec<_>>(), true)
        }
        Some("gr_rect") => match (at("start"), at("end")) {
            (Some(a), Some(b)) => (vec![a, [b[0], a[1]], b, [a[0], b[1]]], true),
            _ => return Vec::new(),
        },
        Some("gr_circle") => match (at("center"), at("end")) {
            (Some(centre), Some(end)) => {
                let radius = (end[0] - centre[0]).hypot(end[1] - centre[1]);
                let mut round: Vec<[f64; 2]> = around(centre, radius, 0.0, std::f64::consts::TAU).collect();
                round.pop();
                (round, true)
            }
            _ => return Vec::new(),
        },
        Some("gr_line") => (at("start").into_iter().chain(at("end")).collect(), false),
        Some("gr_arc") => (arc(fields).unwrap_or_default(), false),
        _ => return Vec::new(),
    };
    let mut shapes = Vec::new();
    if width > 0.0 {
        let next = line.iter().skip(1).chain(line.first().filter(|_| closed));
        shapes.extend(line.iter().zip(next).filter(|(a, b)| a != b).map(|(a, b)| {
            let long = (b[0] - a[0]).hypot(b[1] - a[1]);
            let along = [(b[0] - a[0]) / long, (b[1] - a[1]) / long].map(|part| part * width / 2.0);
            // Its ends are round; square ones cover them.
            let corner = |at: &[f64; 2], on: f64, off: f64| {
                [at[0] + on * along[0] - off * along[1], at[1] + on * along[1] + off * along[0]]
            };
            vec![corner(a, -1.0, -1.0), corner(b, 1.0, -1.0), corner(b, 1.0, 1.0), corner(a, -1.0, 1.0)]
        }));
    }
    if closed && filled && line.len() > 2 {
        shapes.push(line);
    }
    shapes
}

/// `(pad <number> <smd|thru_hole> <shape> ...)` — one pad of a footprint.
fn parse_pad(fields: &[Sexp]) -> Option<Pad> {
    // SnapEDA calls a hole without copper `None`.
    let hole = fields.iter().any(|field| as_symbol(field) == Some("np_thru_hole"));
    let number = as_string(fields.get(1)?)?;
    let number = if hole && number == "None" { String::new() } else { number.to_string() };
    let mut smd = true;
    let mut shape = PadShape::Roundrect;
    let mut at = [0.0_f64; 2];
    let mut rotation = 0.0;
    let mut size = [0.0_f64; 2];
    let mut layers = Vec::new();
    let mut finish = Finish::default();
    let mut slot = None;
    let mut round = None;
    let mut own = Vec::new();
    let mut drill = None;
    let mut net = 0usize;

    for field in &fields[1..] {
        let Some(inner) = as_list(field) else {
            // Bare tokens: the pad type and shape.
            let Some(token) = as_symbol(field) else { continue };
            match token {
                "smd" => smd = true,
                "thru_hole" | "np_thru_hole" => smd = false,
                other => {
                    if let Some(p) = PadShape::from_token(other) {
                        shape = p;
                    }
                }
            }
            continue;
        };
        let Some(name) = head(inner) else { continue };
        match name {
            "at" => {
                if let Some(values) = point(inner) {
                    at = values;
                    rotation = inner.get(3).and_then(as_number).unwrap_or(0.0);
                }
            }
            "size" => {
                if let Some((w, h)) = numbers(inner) {
                    size = [w, h];
                }
            }
            "layers" => {
                for item in &inner[1..] {
                    match as_string(item) {
                        Some("*.Cu" | "F&B.Cu") => layers.extend([Layer::Fcu, Layer::Bcu]),
                        Some(name) if name.ends_with(".Mask") => finish.mask.extend(sides(name)),
                        Some(name) if name.ends_with(".Paste") => finish.paste.extend(sides(name)),
                        name => layers.extend(name.and_then(Layer::from_name)),
                    }
                }
            }
            "primitives" => own = inner.iter().filter_map(as_list).flat_map(primitive).collect(),
            "roundrect_rratio" => round = inner.get(1).and_then(as_number),
            "drill" => {
                // `(drill <x>)` or `(drill oval <x> <y>)`.
                let sizes: Vec<f64> = inner.iter().filter_map(as_number).collect();
                drill = sizes.iter().copied().reduce(f64::min);
                slot = match sizes[..] {
                    [x, y] if x != y => Some([x, y]),
                    _ => None,
                };
            }
            "net" => {
                net = inner.get(1).and_then(as_number).map(|v| v as usize).unwrap_or(0);
            }
            _ => {}
        }
    }

    Some(Pad {
        number,
        smd,
        shape,
        at,
        rotation,
        size,
        layers,
        drill,
        slot,
        round,
        own,
        // One that names neither is a board of ours of old, or a bare hole.
        finish: (finish != Finish::default()).then_some(finish),
        net,
        footprint: String::new(),
    })
}

fn parse_segment(fields: &[Sexp]) -> Option<Segment> {
    let mut start = None;
    let mut end = None;
    let mut width = 0.0;
    let mut layer = Layer::Fcu;
    let mut net = 0usize;
    for item in fields {
        let Some(inner) = as_list(item) else { continue };
        let Some(name) = head(inner) else { continue };
        match name {
            "start" => start = point(inner),
            "end" => end = point(inner),
            "width" => {
                width = inner.get(1).and_then(as_number).unwrap_or(0.0);
            }
            "layer" => {
                if let Some(l) = inner.get(1).and_then(as_string).and_then(Layer::from_name) {
                    layer = l;
                }
            }
            "net" => {
                net = inner.get(1).and_then(as_number).map(|v| v as usize).unwrap_or(0);
            }
            _ => {}
        }
    }
    Some(Segment {
        start: start?,
        end: end?,
        width,
        layer,
        net,
    })
}

fn parse_via(fields: &[Sexp]) -> Option<Via> {
    let mut at = None;
    let mut size = 0.0;
    let mut drill = 0.0;
    let mut layers = Vec::new();
    let mut net = 0usize;
    for item in fields {
        let Some(inner) = as_list(item) else { continue };
        let Some(name) = head(inner) else { continue };
        match name {
            "at" => at = point(inner),
            "size" => {
                size = inner.get(1).and_then(as_number).unwrap_or(0.0);
            }
            "drill" => {
                drill = inner.get(1).and_then(as_number).unwrap_or(0.0);
            }
            "layers" => {
                for item in &inner[1..] {
                    if let Some(l) = as_string(item).and_then(Layer::from_name) {
                        layers.push(l);
                    }
                }
            }
            "net" => {
                net = inner.get(1).and_then(as_number).map(|v| v as usize).unwrap_or(0);
            }
            _ => {}
        }
    }
    Some(Via {
        at: at?,
        size,
        drill,
        layers,
        net,
    })
}

/// A zone, one for each layer it is on.
/// An area that `bars` keeps free, maybe of nothing. What it says of pads
/// and parts is left out.
fn parse_keepout(fields: &[Sexp], bars: &[Sexp]) -> Option<Keepout> {
    let bars = |name: &str| {
        let field = bars.iter().filter_map(as_list).find(|inner| head(inner) == Some(name));
        field.and_then(|field| field.get(1)).is_some_and(|word| matches!(word, Sexp::Symbol(word) if word == "not_allowed"))
    };
    let mut area = Keepout {
        tracks: bars("tracks"),
        vias: bars("vias"),
        planes: bars("copperpour"),
        ..Keepout::default()
    };
    let mut all = false;
    for inner in fields.iter().filter_map(as_list) {
        match head(inner) {
            Some("layer" | "layers") => {
                for name in inner[1..].iter().filter_map(as_string) {
                    match name {
                        "*.Cu" => all = true,
                        "F&B.Cu" => area.layers.extend([Layer::Fcu, Layer::Bcu]),
                        name => area.layers.extend(Layer::from_name(name)),
                    }
                }
            }
            Some("polygon") => area.polygon = parse_polygon(inner),
            _ => {}
        }
    }
    if area.polygon.len() < 3 || area.layers.is_empty() && !all {
        return None;
    }
    if all {
        area.layers.clear();
    }
    Some(area)
}

fn parse_zones(fields: &[Sexp]) -> Vec<Zone> {
    let mut zone = Zone::default();
    let mut layers = Vec::new();
    let mut fills: Vec<(Layer, Vec<[f64; 2]>)> = Vec::new();
    let layer_of = |fields: &[Sexp]| fields.get(1).and_then(as_string).and_then(Layer::from_name);
    for item in fields {
        let Some(inner) = as_list(item) else { continue };
        let number = |fields: &[Sexp]| fields.get(1).and_then(as_number).unwrap_or(0.0);
        match head(inner) {
            Some("net") => zone.net = number(inner) as usize,
            Some("layer" | "layers") => {
                for name in inner[1..].iter().filter_map(as_string) {
                    match name {
                        "F&B.Cu" => layers.extend([Layer::Fcu, Layer::Bcu]),
                        name => layers.extend(Layer::from_name(name)),
                    }
                }
            }
            Some("priority") => zone.priority = number(inner) as u32,
            Some("min_thickness") => zone.min_thickness = number(inner),
            Some("connect_pads") => {
                let clearance = inner.iter().filter_map(as_list);
                let clearance = clearance.filter(|field| head(field) == Some("clearance"));
                zone.clearance = clearance.map(number).next().unwrap_or(0.0);
            }
            Some("polygon") => zone.polygon = parse_polygon(inner),
            Some("filled_polygon") => {
                let layer = inner.iter().filter_map(as_list);
                let layer = layer.filter(|field| head(field) == Some("layer")).find_map(layer_of);
                fills.extend(layer.map(|layer| (layer, parse_polygon(inner))));
            }
            _ => {}
        }
    }
    if zone.polygon.is_empty() {
        return Vec::new();
    }
    let on = |layer: Layer| {
        let fill = fills.iter().filter(|fill| fill.0 == layer).map(|fill| fill.1.clone());
        Zone { layer, fill: fill.collect(), ..zone.clone() }
    };
    layers.into_iter().map(on).collect()
}

/// `(polygon (pts (xy x y) ...))` — the corners of a zone.
fn parse_polygon(fields: &[Sexp]) -> Vec<[f64; 2]> {
    let mut corners = Vec::new();
    for item in fields {
        let Some(inner) = as_list(item) else { continue };
        if head(inner) != Some("pts") {
            continue;
        }
        for pt in &inner[1..] {
            let Some(xy) = as_list(pt) else { continue };
            if head(xy) == Some("arc") {
                corners.extend(arc(xy).unwrap_or_default());
            }
            if head(xy) != Some("xy") {
                continue;
            }
            if let Some((x, y)) = numbers(xy) {
                corners.push([x, y]);
            }
        }
    }
    corners
}

/// `(at x y rot?)` or `(start x y)` / `(end x y)` — two numbers, optionally
/// followed by a rotation.
fn point(fields: &[Sexp]) -> Option<[f64; 2]> {
    let (x, y) = numbers(fields)?;
    Some([x, y])
}

/// The first two numbers among `fields`.
fn numbers(fields: &[Sexp]) -> Option<(f64, f64)> {
    let mut values = fields.iter().filter_map(as_number);
    let first = values.next()?;
    let second = values.next()?;
    Some((first, second))
}

/// The symbol of a list's head, if the list starts with a symbol.
fn head(fields: &[Sexp]) -> Option<&str> {
    fields.first().and_then(as_symbol)
}

/// The text of an item, which older files have without quotes, also where it
/// looks like a number: the `1` of a pad.
fn as_string(item: &Sexp) -> Option<&str> {
    match item {
        Sexp::String(text) | Sexp::Symbol(text) => Some(text),
        Sexp::Number(number) => Some(&number.text),
        Sexp::List(_) => None,
    }
}

/// The number of an item, if it is one.
fn as_number(item: &Sexp) -> Option<f64> {
    match item {
        Sexp::Number(n) => Some(n.value),
        _ => None,
    }
}

/// The symbol of an item, if it is one.
fn as_symbol(item: &Sexp) -> Option<&str> {
    match item {
        Sexp::Symbol(s) => Some(s),
        _ => None,
    }
}

/// The list of an item, if it is one.
fn as_list(item: &Sexp) -> Option<&[Sexp]> {
    match item {
        Sexp::List(items) => Some(items),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ratsnest;

    const BOARD: &str = include_str!("../../cw-kicad/fixtures/board.kicad_pcb");

    /// As SnapEDA and SamacSys write them: in KiCad 5's manner.
    #[test]
    fn a_footprint_needs_no_quotes() {
        let text = "(footprint 1710-A (layer F.Cu) (tedit 6899B4A) (attr smd)
            (pad 1 thru_hole rect (at 0.000 -0) (size 1.5 2) (drill 1.2) (layers *.Cu *.Mask))
            (pad J1_2 smd rect (at 2.54 1) (size 1 1) (layers F.Cu F.Mask F.Paste))
            (pad None np_thru_hole circle (at 5 1) (size 1 1) (drill 1) (layers *.Cu))
            (model A_0.6.stp (at (xyz -0.5 0.25 0.01)) (scale (xyz 1 1 1)) (rotate (xyz -90 0 0))))";
        let found = footprint(text).unwrap();
        assert_eq!(found.library_id, "1710-A");
        let pads: Vec<_> = found.pads.iter().map(|pad| (pad.number.as_str(), pad.layers.len(), pad.smd)).collect();
        assert_eq!(pads, [("1", 2, false), ("J1_2", 1, true), ("", 2, false)]);
        // `at` is in inches.
        assert_eq!((found.models[0].path.as_str(), found.models[0].offset), ("A_0.6.stp", [-12.7, 6.35, 0.254]));
    }

    /// As KiCad 10 writes them: a net is its name.
    #[test]
    fn a_pad_may_have_a_shape_of_its_own() {
        let pad = r#"(pad "2" smd custom (at 1 0) (size 1 1) (layers "F.Cu") (options (clearance outline) (anchor rect))
            (primitives (gr_poly (pts (xy 0 -1) (xy 3 -1) (xy 3 1) (xy 0 1)) (width 0) (fill yes))
                (gr_line (start 0 0) (end 0 2) (width 0.2)) (gr_circle (center 0 0) (end 1 0) (width 0) (fill no))))"#;
        let board = load(&format!("(kicad_pcb (footprint \"a:b\" (layer \"F.Cu\") (at 0 0) {pad}))")).unwrap();
        let own = &board.footprints[0].pads[0].own;
        assert_eq!(own[0], [[0.0, -1.0], [3.0, -1.0], [3.0, 1.0], [0.0, 1.0]]);
        assert_eq!((own.len(), own[1].len()), (2, 4));
        // It is written as it was read.
        let again = load(&crate::write_board(&board)).unwrap();
        assert_eq!(again.footprints[0].pads[0].own, *own);
    }

    #[test]
    fn nets_may_go_by_their_names_alone() {
        let text = r#"(kicad_pcb (version 20260206)
            (footprint "A:B" (layer "F.Cu") (at 1 2)
                (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu") (net "GND"))
                (pad "2" smd rect (at 2 0) (size 1 1) (layers "F.Cu") (net "/net")))
            (segment (start 0 0) (end 1 0) (width 0.2) (layer "F.Cu") (net "/net"))
            (arc (start 1 0) (mid 1.70710678 0.29289322) (end 2 1) (width 0.3) (layer "B.Cu") (net "GND"))
            (via (at 1 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND"))
            (zone (net "GND") (layer "B.Cu") (polygon (pts (xy 0 0) (xy 9 0) (xy 9 9)))))"#;
        let board = load(text).unwrap();
        let names: Vec<&str> = board.nets.iter().map(|net| net.name.as_str()).collect();
        assert_eq!(names, ["", "GND", "/net"]);
        let pads: Vec<usize> = board.footprints[0].pads.iter().map(|pad| pad.net).collect();
        assert_eq!((pads, board.segments[0].net, board.vias[0].net, board.zones[0].net), (vec![1, 2], 2, 1, 1));
        // The curved track is a quarter of a circle around 1, 1.
        let curve = &board.segments[1..];
        assert_eq!((curve[0].start, curve[curve.len() - 1].end), ([1.0, 0.0], [2.0, 1.0]));
        assert!(curve.iter().all(|s| s.width == 0.3 && s.layer == Layer::Bcu && s.net == 1));
        assert!(curve.iter().all(|s| ((s.end[0] - 1.0).hypot(s.end[1] - 1.0) - 1.0).abs() < 1e-6));
    }

    #[test]
    fn a_text_is_where_its_middle_is() {
        let text = |justify: &str| {
            let text = format!(
                "(kicad_pcb (gr_text \"abcd\" (at 10 5 90) (layer \"F.SilkS\") (effects (font (size 1 1)) {justify})))"
            );
            load(&text).unwrap().texts[0].at
        };
        assert_eq!(text(""), [10.0, 5.0]);
        // It reads upwards, so its middle is above its beginning.
        let [x, y] = text("(justify left bottom)");
        assert!((x - 9.4).abs() < 1e-9 && (y - 3.2).abs() < 1e-9, "{x} {y}");
    }

    #[test]
    fn the_edge_is_put_together_from_its_lines_and_arcs() {
        let line = |from: &str, to: &str| {
            format!("(gr_line (start {from}) (end {to}) (layer \"Edge.Cuts\"))")
        };
        // Not in order, one the other way around; one corner is round.
        let text = format!(
            "(kicad_pcb (version 20241229) (net 0 \"\") {} {} {} {} (gr_arc (start 48 0) (mid 49.4142 0.5858) (end 50 2) (layer \"Edge.Cuts\")) (gr_circle (center 10 10) (end 12 10) (layer \"Edge.Cuts\")))",
            line("0 0", "48 0"), line("0 30", "0 0"), line("50 2", "50 30"), line("0 30", "50 30"),
        );
        let board = load(&text).unwrap();
        let (min, max) = crate::body(&board).unwrap();
        for (is, want) in [min[0], min[1], max[0], max[1]].into_iter().zip([0.0, 0.0, 50.0, 30.0]) {
            assert!((is - want).abs() < 1e-6, "{min:?} {max:?}");
        }
        assert!(crate::geometry::inside([49.0, 1.2], &board.outline));
        assert!(!crate::geometry::inside([49.8, 0.2], &board.outline));
    }

    #[test]
    fn loads_the_fixture_board() {
        let board = load(BOARD).expect("fixture board loads");
        assert_eq!(board.thickness, 1.6);
        // Nets: 0 "", 1 GND, 2 V{r \ out}, 3 /Ω.
        assert_eq!(board.nets.len(), 4);
        assert_eq!(board.net_name(1), "GND");
        // One R_0805 footprint with two pads, on net 2 and net 1.
        assert_eq!(board.footprints.len(), 1);
        let footprint = &board.footprints[0];
        assert_eq!(footprint.reference, "R1");
        assert_eq!(footprint.at, [100.0, 100.0]);
        assert_eq!(footprint.rotation, 90.0);
        assert_eq!(footprint.pads.len(), 2);
        assert_eq!(footprint.pads[0].net, 2);
        assert_eq!(footprint.pads[1].net, 1);
        // Tracks, vias, zones.
        assert_eq!(board.segments.len(), 1);
        assert_eq!(board.segments[0].net, 1);
        assert_eq!(board.vias.len(), 1);
        assert_eq!(board.vias[0].net, 1);
        assert_eq!(board.zones.len(), 1);
        assert_eq!(board.zones[0].net, 1);
        assert_eq!(board.zones[0].polygon.len(), 4);
    }

    #[test]
    fn rejects_non_kicad_pcb() {
        let err = load("(kicad_sch)").unwrap_err();
        assert!(err.message.contains("not a kicad_pcb"));
        assert!(load("").is_err());
        assert!(load("not sexpr at all (").is_err());
    }

    #[test]
    fn pads_inherit_footprint_uuid() {
        let board = load(BOARD).unwrap();
        let footprint = &board.footprints[0];
        for pad in &footprint.pads {
            assert_eq!(pad.footprint, footprint.uuid);
        }
    }

    #[test]
    fn through_hole_and_shapes() {
        let board = load(
            r#"(kicad_pcb
  (net 0 "")
  (footprint "Connector:Pin" (at 0 0) (layer "F.Cu")
    (property "Reference" "J1")
    (pad "1" thru_hole circle (at 1 2 90) (size 1.6 1.6) (drill 0.8) (layers "F.Cu" "B.Cu") (net 0))
  )
)"#,
        )
        .unwrap();
        let pad = &board.footprints[0].pads[0];
        assert!(!pad.smd);
        assert_eq!(pad.shape, PadShape::Round);
        assert_eq!(pad.at, [1.0, 2.0]);
        assert_eq!(pad.rotation, 90.0);
        assert_eq!(pad.drill, Some(0.8));
        assert_eq!(pad.layers, vec![Layer::Fcu, Layer::Bcu]);
    }

    #[test]
    fn demo_board_loads_with_ratsnest_and_clean_drc() {
        let text = include_str!("../../cw-kicad/fixtures/demo_board.kicad_pcb");
        let board = load(text).expect("demo board loads");
        assert_eq!(board.footprints.len(), 3);
        assert_eq!(board.footprints[0].reference, "R1");
        assert_eq!(board.segments.len(), 1);
        assert_eq!(board.vias.len(), 1);
        // Vout (net 3) has three pads and no copper: two ratsnest edges.
        // The copper of GND (net 1) does not reach C1, which is one more.
        let rats = ratsnest(&board);
        assert_eq!(rats.iter().filter(|rat| rat.net == 3).count(), 2);
        assert_eq!(rats.iter().filter(|rat| rat.net == 1).count(), 1);
        assert_eq!(rats.len(), 3);
        assert!(board.segments.iter().any(|s| s.net == 1));
        assert!(board.vias.iter().any(|v| v.net == 1));
        let drc = crate::drc::run_drc(&board, 0.2, 0.2);
        assert!(drc.iter().all(|c| c.clean()), "demo board DRC clean");
    }
}
