//! Reading a `.kicad_pcb` file into a [`Board`].
//!
//! The reader takes the s-expression document [`cw_kicad::sexpr`] produces
//! and pulls out the parts the board model and the view need: nets, pads
//! (with their footprint origin and rotation, so the view can place them),
//! track segments, vias, zones, and the board thickness. Anything else in
//! the file — stackup, silkscreen, keepouts — is ignored; the board model is
//! the view's contract, not a full KiCad clone.

use cw_kicad::sexpr::{self, Sexp};

use crate::board::{
    Board, Footprint, Layer, Model, Net, Pad, PadShape, Segment, Via, Zone,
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
    Ok(parse_board(&items[1..]))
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
            "via" => {
                if let Some(via) = parse_via(fields) {
                    board.vias.push(via);
                }
            }
            "zone" => {
                board.zones.extend(parse_zones(fields));
            }
            "layers" => {
                let names = fields[1..].iter().filter_map(as_list).filter_map(|l| l.get(1));
                board.layers = names.filter_map(as_string).filter_map(Layer::from_name).collect();
                board.layers.sort();
            }
            "general" => {
                if let Some(thickness) = parse_thickness(fields) {
                    board.thickness = thickness;
                }
            }
            _ => {}
        }
    }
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

/// `(net <index> <name>)` — the name is escaped in the file; the sexpr
/// reader already decoded it.
fn parse_net(fields: &[Sexp]) -> Option<Net> {
    let index = as_number(fields.get(1)?)? as usize;
    let name = as_string(fields.get(2)?)?.to_string();
    Some(Net { index, name })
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
    let mut models = Vec::new();

    for item in &fields[1..] {
        let Some(inner) = as_list(item) else { continue };
        let Some(name) = head(inner) else { continue };
        match name {
            "model" => models.extend(parse_model(inner)),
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
                if inner.get(1).and_then(as_string) == Some("Reference") {
                    if let Some(value) = inner.get(2).and_then(as_string) {
                        reference = value.to_string();
                    }
                }
            }
            "pad" => {
                if let Some(mut pad) = parse_pad(inner) {
                    pad.footprint = uuid.clone();
                    pads.push(pad);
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
        models,
    })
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
                        name => layers.extend(name.and_then(Layer::from_name)),
                    }
                }
            }
            "drill" => {
                // `(drill <x> <y>)` or `(drill <x>)`.
                drill = inner.iter().filter_map(as_number).next();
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
