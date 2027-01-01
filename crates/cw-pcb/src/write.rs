//! The KiCad `.kicad_pcb` writer: a [`Board`] back to the file format
//! [`load`] reads. Gerber export runs on this output via
//! `kicad-cli pcb export gerbers`.

use crate::board::Keepout;
use crate::board::{Area, Board, Finish, Footprint, Layer, Model, Pad, PadShape, Segment, Text, Via, Zone};
use crate::stackup::Stackup;
use cw_kicad::sexpr::{self, Number, Sexp};

/// The KiCad file format version this writer emits. KiCad boards carry a
/// date-stamped version (`20241229` for the 10.0 line); `load` ignores it.
pub const PCB_VERSION: u32 = 20241229;

/// `(stackup (layer "F.Mask" …) (layer "F.Cu" …) (layer "dielectric 1" …) …)`
fn stackup_sexp(stackup: &Stackup, copper: &[Layer]) -> Sexp {
    let word = |name: &str, value: Sexp| Sexp::List(vec![Sexp::Symbol(name.into()), value]);
    let layer = |name: &str, kind: &str, thickness: Option<f64>, er: Option<f64>| {
        let mut layer = vec![Sexp::Symbol("layer".into()), Sexp::String(name.into())];
        layer.push(word("type", Sexp::String(kind.into())));
        layer.extend(thickness.map(|thickness| word("thickness", num(thickness))));
        layer.extend(er.map(|er| word("epsilon_r", num((er * 1e4).round() / 1e4))));
        Sexp::List(layer)
    };
    let mask = |name, kind| layer(name, kind, Some(stackup.mask.over_copper), Some(stackup.mask.er));
    let mut all = vec![Sexp::Symbol("stackup".into())];
    all.push(layer("F.SilkS", "Top Silk Screen", None, None));
    all.push(mask("F.Mask", "Top Solder Mask"));
    for (index, (on, thickness)) in copper.iter().zip(&stackup.copper).enumerate() {
        all.push(layer(on.name(), "copper", Some(*thickness), None));
        all.extend(stackup.between.get(index).map(|sheet| {
            let kind = if sheet.core { "core" } else { "prepreg" };
            layer(&format!("dielectric {}", index + 1), kind, Some(sheet.thickness), Some(sheet.er))
        }));
    }
    all.push(mask("B.Mask", "Bottom Solder Mask"));
    all.push(layer("B.SilkS", "Bottom Silk Screen", None, None));
    let asks = if stackup.name.is_empty() { "no" } else { "yes" };
    all.push(word("dielectric_constraints", Sexp::Symbol(asks.into())));
    Sexp::List(all)
}

/// Writes `board` as KiCad PCB text. Coordinates are millimetres.
pub fn write_board(board: &Board) -> String {
    write(board, None)
}

/// Writes `board` with a rectangular outline from `min` to `max` if it states
/// none itself: KiCad cannot build a 3D body without one.
pub fn write_board_outlined(board: &Board, min: [f64; 2], max: [f64; 2]) -> String {
    write(board, Some((min, max)))
}

fn write(board: &Board, outline: Option<([f64; 2], [f64; 2])>) -> String {
    let mut doc = vec![Sexp::Symbol("kicad_pcb".into())];
    doc.push(Sexp::List(vec![
        Sexp::Symbol("version".into()),
        num(PCB_VERSION as f64),
    ]));
    doc.push(Sexp::List(vec![
        Sexp::Symbol("generator".into()),
        Sexp::String("circuitwright".into()),
    ]));
    doc.push(Sexp::List(vec![
        Sexp::Symbol("generator_version".into()),
        Sexp::String("9.0".into()),
    ]));
    doc.push(Sexp::List(vec![
        Sexp::Symbol("general".into()),
        Sexp::List(vec![Sexp::Symbol("thickness".into()), num(board.thickness)]),
    ]));
    doc.push(Sexp::List(vec![
        Sexp::Symbol("paper".into()),
        Sexp::String("A4".into()),
    ]));
    // The KiCad plotter requires an explicit layer table; emit the two
    // copper layers plus the drawing layers a board references.
    doc.push(layer_table(&board.copper()));
    let mut setup = vec![Sexp::Symbol("setup".into())];
    setup.extend(board.stackup.as_ref().map(|stackup| stackup_sexp(stackup, &board.copper())));
    setup.extend([
        Sexp::List(vec![
            Sexp::Symbol("pad_to_mask_clearance".into()),
            num(0.0),
        ]),
        Sexp::List(vec![
            Sexp::Symbol("allow_soldermask_bridges_in_footprints".into()),
            Sexp::Symbol("no".into()),
        ]),
    ]);
    doc.push(Sexp::List(setup));
    for net in &board.nets {
        doc.push(Sexp::List(vec![
            Sexp::Symbol("net".into()),
            num(net.index as f64),
            Sexp::String(net.name.clone()),
        ]));
    }
    let nets = &board.nets;
    if board.outline.len() >= 3 {
        doc.push(edge_sexp("gr_poly", vec![corners(&board.outline)]));
    } else if let Some((min, max)) = outline {
        doc.push(edge_sexp("gr_rect", vec![point("start", min), point("end", max)]));
    }
    for footprint in &board.footprints {
        doc.push(footprint_sexp(footprint, board.label(footprint), nets, !board.unfitted.contains(&footprint.reference)));
    }
    for text in &board.texts {
        doc.push(Sexp::List(vec![
            Sexp::Symbol("gr_text".into()),
            Sexp::String(text.text.clone()),
            Sexp::List(vec![Sexp::Symbol("at".into()), num(text.at[0]), num(text.at[1]), num(text.rotation)]),
            Sexp::List(vec![Sexp::Symbol("layer".into()), Sexp::String(silk(text.layer).into())]),
            effects(text),
        ]));
    }
    for segment in &board.segments {
        doc.push(segment_sexp(segment));
    }
    for via in &board.vias {
        doc.push(via_sexp(via));
    }
    for zone in &board.zones {
        doc.push(zone_sexp(zone, nets));
    }
    for area in &board.keepouts {
        doc.push(keepout_sexp(area, None, &board.copper()));
    }
    // One that keeps nothing away is what KiCad's rules go by.
    for Area { name, layers, polygon, .. } in &board.areas {
        let area = Keepout { layers: layers.clone(), polygon: polygon.clone(), ..Keepout::default() };
        doc.push(keepout_sexp(&area, Some(name), &board.copper()));
    }
    doc.push(Sexp::List(vec![
        Sexp::Symbol("embedded_fonts".into()),
        Sexp::Symbol("no".into()),
    ]));
    sexpr::write(&[Sexp::List(doc)])
}

/// The KiCad layer table the plotter requires. KiCad enforces a fixed set of
/// layer ids and names (a custom name is rejected at load), so this mirrors
/// the canonical table from a KiCad board file.
fn layer_table(copper: &[Layer]) -> Sexp {
    let mut layers = vec![
        Sexp::List(vec![num(0.0), Sexp::String("F.Cu".into()), Sexp::Symbol("signal".into())]),
        Sexp::List(vec![num(2.0), Sexp::String("B.Cu".into()), Sexp::Symbol("signal".into())]),
        Sexp::List(vec![num(9.0), Sexp::String("F.Adhes".into()), Sexp::Symbol("user".into()), Sexp::String("F.Adhesive".into())]),
        Sexp::List(vec![num(11.0), Sexp::String("B.Adhes".into()), Sexp::Symbol("user".into()), Sexp::String("B.Adhesive".into())]),
        Sexp::List(vec![num(13.0), Sexp::String("F.Paste".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(15.0), Sexp::String("B.Paste".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(5.0), Sexp::String("F.SilkS".into()), Sexp::Symbol("user".into()), Sexp::String("F.Silkscreen".into())]),
        Sexp::List(vec![num(7.0), Sexp::String("B.SilkS".into()), Sexp::Symbol("user".into()), Sexp::String("B.Silkscreen".into())]),
        Sexp::List(vec![num(1.0), Sexp::String("F.Mask".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(3.0), Sexp::String("B.Mask".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(17.0), Sexp::String("Dwgs.User".into()), Sexp::Symbol("user".into()), Sexp::String("User.Drawings".into())]),
        Sexp::List(vec![num(19.0), Sexp::String("Cmts.User".into()), Sexp::Symbol("user".into()), Sexp::String("User.Comments".into())]),
        Sexp::List(vec![num(21.0), Sexp::String("Eco1.User".into()), Sexp::Symbol("user".into()), Sexp::String("User.Eco1".into())]),
        Sexp::List(vec![num(23.0), Sexp::String("Eco2.User".into()), Sexp::Symbol("user".into()), Sexp::String("User.Eco2".into())]),
        Sexp::List(vec![num(25.0), Sexp::String("Edge.Cuts".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(27.0), Sexp::String("Margin".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(31.0), Sexp::String("F.CrtYd".into()), Sexp::Symbol("user".into()), Sexp::String("F.Courtyard".into())]),
        Sexp::List(vec![num(29.0), Sexp::String("B.CrtYd".into()), Sexp::Symbol("user".into()), Sexp::String("B.Courtyard".into())]),
        Sexp::List(vec![num(35.0), Sexp::String("F.Fab".into()), Sexp::Symbol("user".into())]),
        Sexp::List(vec![num(33.0), Sexp::String("B.Fab".into()), Sexp::Symbol("user".into())]),
    ];
    let inner = copper.iter().filter_map(|layer| match layer {
        Layer::Inner(number) => Some(Sexp::List(vec![
            num(f64::from(2 * number + 2)),
            Sexp::String(layer.name().into()),
            Sexp::Symbol("signal".into()),
        ])),
        _ => None,
    });
    layers.splice(1..1, inner);
    Sexp::List({
        let mut v = vec![Sexp::Symbol("layers".into())];
        v.extend(layers);
        v
    })
}

/// KiCad pad/segment/via/zone net references carry the net name alongside
/// the index: `(net 2 "VCC")`. Look the name up; fall back to "" when the
/// index is unknown (e.g. the unconnected net 0).
fn net_name(nets: &[crate::board::Net], index: usize) -> String {
    nets.iter()
        .find(|n| n.index == index)
        .map(|n| n.name.clone())
        .unwrap_or_default()
}


/// The silkscreen of a side.
fn silk(side: Layer) -> &'static str {
    if side == Layer::Bcu { "B.SilkS" } else { "F.SilkS" }
}

/// How a text of the silkscreen is written. On the bottom it is mirrored, to
/// be read from there.
fn effects(text: &Text) -> Sexp {
    let list = |name: &str, rest: Vec<Sexp>| Sexp::List(layer_list(name, rest));
    let font = vec![
        list("size", vec![num(text.size), num(text.size)]),
        list("thickness", vec![num((text.size * 0.15 * 1000.0).round() / 1000.0)]),
    ];
    let mut all = vec![list("font", font)];
    if text.layer == Layer::Bcu {
        all.push(list("justify", vec![Sexp::Symbol("mirror".into())]));
    }
    list("effects", all)
}

/// The reference of a part. Its place is from the part and turned with it,
/// its angle is not.
fn reference(fp: &Footprint, label: Option<Text>) -> Sexp {
    let list = |name: &str, rest: Vec<Sexp>| Sexp::List(layer_list(name, rest));
    let shown = label.is_some();
    let label = label.unwrap_or(Text {
        text: String::new(),
        at: fp.at,
        rotation: 0.0,
        size: crate::board::LETTERS,
        layer: fp.layer,
    });
    let at = [label.at[0] - fp.at[0], label.at[1] - fp.at[1]];
    let at = crate::board::rotated(at, -fp.rotation).map(|v| (v * 1e6).round() / 1e6);
    let mut body = vec![
        Sexp::String("Reference".into()),
        Sexp::String(fp.reference.clone()),
        list("at", vec![num(at[0]), num(at[1]), num(label.rotation)]),
        list("layer", vec![Sexp::String(silk(label.layer).into())]),
    ];
    if !shown {
        body.push(list("hide", vec![Sexp::Symbol("yes".into())]));
    }
    body.push(effects(&label));
    list("property", body)
}

/// A part on the bottom as KiCad has it: turned over the level axis, where
/// here it is turned over the upright one. The pads stay where they are, and
/// the 3D model lies on them.
pub fn as_kicad(fp: &Footprint) -> Footprint {
    let mut fp = fp.clone();
    if fp.layer == Layer::Bcu {
        fp.rotation = (fp.rotation + 180.0).rem_euclid(360.0);
        for pad in fp.pads.iter_mut().chain(&mut fp.windows) {
            pad.at = pad.at.map(|v| 0.0 - v);
        }
    }
    fp
}

fn footprint_sexp(fp: &Footprint, label: Option<Text>, nets: &[crate::board::Net], fitted: bool) -> Sexp {
    let fp = &as_kicad(fp);
    let mut body = vec![
        Sexp::Symbol("footprint".into()),
        Sexp::String(fp.library_id.clone()),
        Sexp::List(vec![
            Sexp::Symbol("layer".into()),
            Sexp::String(fp.layer.name().into()),
        ]),
        Sexp::List(vec![Sexp::Symbol("uuid".into()), Sexp::String(fp.uuid.clone())]),
        Sexp::List(vec![
            Sexp::Symbol("at".into()),
            num(fp.at[0]),
            num(fp.at[1]),
            num(fp.rotation),
        ]),
        reference(fp, label),
        property("Value", &fp.reference, "F.Fab", 2.5),
        Sexp::List(vec![
            Sexp::Symbol("attr".into()),
            Sexp::Symbol(if fp.pads.iter().all(|pad| pad.smd) { "smd" } else { "through_hole" }.into()),
        ]),
    ];
    if let (false, Some(Sexp::List(attr))) = (fitted, body.last_mut()) {
        attr.push(Sexp::Symbol("dnp".into()));
    }
    for pad in fp.pads.iter().chain(&fp.windows) {
        body.push(pad_sexp(pad, nets));
    }
    for model in &fp.models {
        body.push(self::model(model));
    }
    Sexp::List(body)
}

/// A 3D model, as a footprint names it.
pub fn model(model: &Model) -> Sexp {
    let triple = |name: &str, values: [f64; 3]| {
        let mut xyz = vec![Sexp::Symbol("xyz".into())];
        xyz.extend(values.map(num));
        Sexp::List(vec![Sexp::Symbol(name.into()), Sexp::List(xyz)])
    };
    Sexp::List(vec![
        Sexp::Symbol("model".into()),
        Sexp::String(model.path.clone()),
        triple("offset", model.offset),
        triple("scale", model.scale),
        triple("rotate", model.rotate),
    ])
}

fn property(name: &str, value: &str, layer: &str, dy: f64) -> Sexp {
    Sexp::List(vec![
        Sexp::Symbol("property".into()),
        Sexp::String(name.into()),
        Sexp::String(value.into()),
        Sexp::List(vec![Sexp::Symbol("at".into()), num(0.0), num(dy), num(0.0)]),
        Sexp::List(vec![Sexp::Symbol("layer".into()), Sexp::String(layer.into())]),
    ])
}

fn pad_sexp(pad: &Pad, nets: &[crate::board::Net]) -> Sexp {
    let shape = match pad.shape {
        PadShape::Roundrect => "roundrect",
        PadShape::Round => "circle",
        PadShape::Oval => "oval",
        PadShape::Rect => "rect",
        PadShape::Trapezoid => "trapezoid",
        PadShape::Custom => "custom",
    };
    // A hole with no copper around it.
    let bare = pad.number.is_empty() && pad.drill.is_some_and(|drill| drill >= pad.size[0].min(pad.size[1]));
    let mut body = vec![
        Sexp::Symbol("pad".into()),
        Sexp::String(pad.number.clone()),
        Sexp::Symbol(if pad.smd { "smd" } else if bare { "np_thru_hole" } else { "thru_hole" }.into()),
        Sexp::Symbol(shape.into()),
        Sexp::List(vec![
            Sexp::Symbol("at".into()),
            num(pad.at[0]),
            num(pad.at[1]),
            num(pad.rotation),
        ]),
        Sexp::List(vec![
            Sexp::Symbol("size".into()),
            num(pad.size[0]),
            num(pad.size[1]),
        ]),
    ];
    if let Some(round) = pad.round.filter(|_| pad.shape == PadShape::Roundrect) {
        body.push(Sexp::List(vec![Sexp::Symbol("roundrect_rratio".into()), num(round)]));
    }
    if !pad.own.is_empty() {
        let list = |name: &str, rest: Vec<Sexp>| Sexp::List(layer_list(name, rest));
        let word = |word: &str| Sexp::Symbol(word.into());
        let shape = |shape: &Vec<[f64; 2]>| {
            list("gr_poly", vec![corners(shape), list("width", vec![num(0.0)]), list("fill", vec![word("yes")])])
        };
        body.push(list("options", vec![list("clearance", vec![word("outline")]), list("anchor", vec![word("rect")])]));
        body.push(list("primitives", pad.own.iter().map(shape).collect()));
    }
    let outer = |layer: &&Layer| matches!(layer, Layer::Fcu | Layer::Bcu);
    let usual = || Finish {
        mask: pad.layers.iter().filter(outer).copied().collect(),
        paste: pad.layers.iter().filter(outer).filter(|_| pad.smd).copied().collect(),
    };
    let finish = pad.finish.clone().unwrap_or_else(usual);
    let side = |layer: &Layer| if *layer == Layer::Bcu { "B" } else { "F" };
    let mut layers: Vec<String> = pad.layers.iter().map(|layer| layer.name().into()).collect();
    layers.extend(finish.mask.iter().map(|layer| format!("{}.Mask", side(layer))));
    layers.extend(finish.paste.iter().map(|layer| format!("{}.Paste", side(layer))));
    if !layers.is_empty() {
        body.push(Sexp::List(layer_list("layers", layers.into_iter().map(Sexp::String).collect())));
    }
    if let Some(drill) = pad.drill {
        let mut hole = vec![Sexp::Symbol("drill".into())];
        match pad.slot {
            Some([x, y]) => hole.extend([Sexp::Symbol("oval".into()), num(x), num(y)]),
            None => hole.push(num(drill)),
        }
        body.push(Sexp::List(hole));
    }
    body.push(Sexp::List(vec![
        Sexp::Symbol("net".into()),
        num(pad.net as f64),
        Sexp::String(net_name(nets, pad.net)),
    ]));
    Sexp::List(body)
}

/// A closed line on the layer of the board's edge.
fn edge_sexp(kind: &str, shape: Vec<Sexp>) -> Sexp {
    let mut body = vec![Sexp::Symbol(kind.into())];
    body.extend(shape);
    body.extend([
        Sexp::List(vec![
            Sexp::Symbol("stroke".into()),
            Sexp::List(vec![Sexp::Symbol("width".into()), num(0.1)]),
            Sexp::List(vec![Sexp::Symbol("type".into()), Sexp::Symbol("solid".into())]),
        ]),
        Sexp::List(vec![Sexp::Symbol("fill".into()), Sexp::Symbol("no".into())]),
        Sexp::List(vec![Sexp::Symbol("layer".into()), Sexp::String("Edge.Cuts".into())]),
    ]);
    Sexp::List(body)
}

/// `(pts (xy x y) ...)`
fn corners(polygon: &[[f64; 2]]) -> Sexp {
    Sexp::List(layer_list("pts", polygon.iter().map(|p| point("xy", *p)).collect()))
}

fn segment_sexp(seg: &Segment) -> Sexp {
    Sexp::List(vec![
        Sexp::Symbol("segment".into()),
        point("start", seg.start),
        point("end", seg.end),
        Sexp::List(vec![Sexp::Symbol("width".into()), num(seg.width)]),
        Sexp::List(vec![
            Sexp::Symbol("layer".into()),
            Sexp::String(seg.layer.name().into()),
        ]),
        Sexp::List(vec![Sexp::Symbol("net".into()), num(seg.net as f64)]),
    ])
}

fn via_sexp(via: &Via) -> Sexp {
    // The two ends of it, which is how KiCad says it.
    let ends = [via.layers.iter().min(), via.layers.iter().max()];
    let layers = ends
        .into_iter()
        .flatten()
        .map(|l| Sexp::String(l.name().into()))
        .collect();
    Sexp::List(vec![
        Sexp::Symbol("via".into()),
        point("at", via.at),
        Sexp::List(vec![Sexp::Symbol("size".into()), num(via.size)]),
        Sexp::List(vec![Sexp::Symbol("drill".into()), num(via.drill)]),
        Sexp::List(layer_list("layers", layers)),
        Sexp::List(vec![Sexp::Symbol("net".into()), num(via.net as f64)]),
    ])
}

fn keepout_sexp(area: &Keepout, name: Option<&str>, copper: &[Layer]) -> Sexp {
    let symbol = |name: &str| Sexp::Symbol(name.into());
    let pair = |name: &str, value: f64| Sexp::List(vec![symbol(name), num(value)]);
    let mut layers = vec![symbol("layers")];
    layers.extend(copper.iter().filter(|layer| area.on(**layer)).map(|layer| Sexp::String(layer.name().into())));
    let bars = |name: &str, bars: bool| Sexp::List(vec![symbol(name), symbol(if bars { "not_allowed" } else { "allowed" })]);
    let mut zone = vec![symbol("zone"), Sexp::List(layers)];
    zone.extend(name.map(|name| Sexp::List(vec![symbol("name"), Sexp::String(name.into())])));
    zone.extend([
        Sexp::List(vec![symbol("hatch"), symbol("edge"), num(0.5)]),
        Sexp::List(vec![symbol("connect_pads"), pair("clearance", 0.0)]),
        pair("min_thickness", 0.25),
        Sexp::List(vec![symbol("filled_areas_thickness"), symbol("no")]),
        Sexp::List(vec![
            symbol("keepout"),
            bars("tracks", area.tracks),
            bars("vias", area.vias),
            bars("pads", false),
            bars("copperpour", area.planes),
            bars("footprints", false),
        ]),
        Sexp::List(vec![symbol("fill"), pair("thermal_gap", 0.5), pair("thermal_bridge_width", 0.5)]),
        Sexp::List(vec![symbol("polygon"), corners(&area.polygon)]),
    ]);
    Sexp::List(zone)
}

fn zone_sexp(zone: &Zone, nets: &[crate::board::Net]) -> Sexp {
    let symbol = |name: &str| Sexp::Symbol(name.into());
    let pair = |name: &str, value: f64| Sexp::List(vec![symbol(name), num(value)]);
    let layer =
        || Sexp::List(vec![symbol("layer"), Sexp::String(zone.layer.name().into())]);
    let filled = !zone.fill.is_empty();
    let mut fill = vec![symbol("fill")];
    if filled {
        fill.push(symbol("yes"));
    }
    fill.push(pair("thermal_gap", crate::plane::RELIEF));
    fill.push(pair("thermal_bridge_width", crate::plane::SPOKE));
    let mut zone_fields = vec![
        symbol("zone"),
        pair("net", zone.net as f64),
        Sexp::List(vec![symbol("net_name"), Sexp::String(net_name(nets, zone.net))]),
        layer(),
        Sexp::List(vec![symbol("hatch"), symbol("edge"), num(0.5)]),
        Sexp::List(vec![symbol("connect_pads"), pair("clearance", zone.clearance)]),
        pair("min_thickness", zone.min_thickness),
        // Without this KiCad draws a line that thick around the copper, as
        // it did of old.
        Sexp::List(vec![symbol("filled_areas_thickness"), symbol("no")]),
        Sexp::List(fill),
        Sexp::List(vec![symbol("polygon"), corners(&zone.polygon)]),
    ];
    if zone.priority > 0 {
        zone_fields.insert(4, pair("priority", f64::from(zone.priority)));
    }
    for polygon in &zone.fill {
        zone_fields.push(Sexp::List(vec![symbol("filled_polygon"), layer(), corners(polygon)]));
    }
    Sexp::List(zone_fields)
}

/// A `(tag x y)` point list, or `(x y)` when `tag` is empty (zone polygons).
fn point(tag: &str, at: [f64; 2]) -> Sexp {
    let mut body = vec![num(at[0]), num(at[1])];
    if !tag.is_empty() {
        body.insert(0, Sexp::Symbol(tag.into()));
    }
    Sexp::List(body)
}

/// `(head a b c ...)`.
fn layer_list(head: &str, items: Vec<Sexp>) -> Vec<Sexp> {
    let mut list = vec![Sexp::Symbol(head.into())];
    list.extend(items);
    list
}

fn num(value: f64) -> Sexp {
    Sexp::Number(Number {
        value,
        unit: None,
        text: format!("{value}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, Net, Pad, PadShape};

    /// A minimal board with every element kind, written then read back.
    #[test]
    fn layers_vias_and_planes_round_trip() {
        let square = |size: f64| vec![[0.0, 0.0], [size, 0.0], [size, size], [0.0, size]];
        let nets = vec![Net { index: 0, name: String::new() }, Net { index: 1, name: "GND".into() }];
        let board = Board {
            layers: Layer::stack(4),
            nets,
            segments: vec![Segment {
                start: [0.0, 0.0],
                end: [1.0, 0.0],
                width: 0.2,
                layer: Layer::Inner(2),
                net: 1,
            }],
            vias: vec![Via {
                at: [1.0, 1.0],
                size: 0.6,
                drill: 0.3,
                layers: vec![Layer::Fcu, Layer::Bcu],
                net: 1,
            }],
            zones: vec![Zone {
                net: 1,
                layer: Layer::Inner(1),
                polygon: square(10.0),
                min_thickness: 0.2,
                clearance: 0.25,
                priority: 2,
                fill: vec![square(9.0)],
            }],
            thickness: 1.6165,
            stackup: Some(crate::stackup::known("jlc04161h_7628").unwrap().stackup()),
            outline: vec![[0.0, 0.0], [20.0, 0.0], [20.0, 9.0], [4.0, 12.0]],
            ..Board::default()
        };
        assert_eq!(crate::load(&write_board(&board)).unwrap(), board);
    }

    #[test]
    fn write_board_round_trips_through_load() {
        let board = Board {
            keepouts: Vec::new(),
            areas: Vec::new(),
            spacing: Vec::new(),
            coupled: Vec::new(),
            unfitted: Vec::new(),
            layers: Layer::stack(2),
            nets: vec![
                Net { index: 0, name: String::new() },
                Net { index: 1, name: "GND".into() },
                Net { index: 2, name: "VCC".into() },
            ],
            footprints: vec![Footprint {
                windows: Vec::new(),
                library_id: "Resistor_SMD:R_0805_2012Metric".into(),
                reference: "R1".into(),
                uuid: "11111111-1111-1111-1111-111111111111".into(),
                at: [100.0, 100.0],
                rotation: 90.0,
                layer: Layer::Fcu,
                pads: vec![
                    Pad {
                        slot: None,
                        round: None,
                        own: Vec::new(),
                        finish: Some(Finish { mask: vec![Layer::Fcu], paste: vec![Layer::Fcu] }),
                        number: "1".into(),
                        smd: true,
                        shape: PadShape::Roundrect,
                        at: [-0.9125, 0.0],
                        rotation: 0.0,
                        size: [1.0, 1.25],
                        layers: vec![Layer::Fcu],
                        drill: None,
                        net: 2,
                        footprint: "11111111-1111-1111-1111-111111111111".into(),
                    },
                    Pad {
                        slot: None,
                        round: None,
                        own: Vec::new(),
                        finish: Some(Finish { mask: vec![Layer::Fcu], paste: vec![] }),
                        number: "2".into(),
                        smd: false,
                        shape: PadShape::Roundrect,
                        at: [0.9125, 0.0],
                        rotation: 90.0,
                        size: [1.0, 1.25],
                        layers: vec![Layer::Fcu],
                        drill: Some(0.5),
                        net: 1,
                        footprint: "11111111-1111-1111-1111-111111111111".into(),
                    },
                ],
                models: Vec::new(),
                keepouts: Vec::new(),
            }],
            segments: vec![Segment {
                start: [100.0, 90.0],
                end: [100.0, 80.0],
                width: 0.4,
                layer: Layer::Fcu,
                net: 1,
            }],
            vias: vec![Via {
                at: [100.0, 80.0],
                size: 0.8,
                drill: 0.4,
                layers: vec![Layer::Fcu, Layer::Bcu],
                net: 1,
            }],
            zones: vec![],
            texts: vec![],
            labels: vec![],
            outline: vec![],
            thickness: 1.6,
            stackup: None,
        };
        let text = write_board(&board);
        let back = crate::load(&text).expect("written board re-loads");
        assert_eq!(back.nets, board.nets);
        assert_eq!(back.footprints.len(), 1);
        assert_eq!(back.footprints[0].reference, "R1");
        assert_eq!(back.footprints[0].pads, board.footprints[0].pads);
        assert_eq!(back.segments.len(), 1);
        assert_eq!(back.vias.len(), 1);
        assert!((back.thickness - 1.6).abs() < 1e-9);
    }

    #[test]
    fn an_outlined_board_gains_an_edge_cuts_rectangle() {
        let board = Board { thickness: 1.6, ..Default::default() };
        let outline = r#"(gr_rect (start 1 2) (end 30 40)"#;
        let squash = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(!squash(write_board(&board)).contains(outline));
        let text = squash(write_board_outlined(&board, [1.0, 2.0], [30.0, 40.0]));
        assert!(text.contains(outline), "{text}");
        assert!(text.contains(r#"(layer "Edge.Cuts")"#), "{text}");
    }

    /// Mask, paste and slots survive the file; a pad that says nothing gets
    /// what is usual.
    #[test]
    fn pads_are_open_for_solder() {
        let pad = |body: &str| {
            let text = format!("(kicad_pcb (footprint \"a\" (layer \"F.Cu\") (at 0 0) (pad {body})))");
            let board = crate::load::load(&text).unwrap();
            write_board(&board).split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let slot = pad(r#""S" thru_hole oval (at 0 0) (size 1 2.1) (drill oval 0.6 1.7) (layers "*.Cu" "*.Mask")"#);
        assert!(slot.contains("(drill oval 0.6 1.7)"), "{slot}");
        assert!(slot.contains(r#"(layers "F.Cu" "B.Cu" "F.Mask" "B.Mask")"#), "{slot}");
        let plain = pad(r#""1" smd rect (at 0 0) (size 1 1) (layers "B.Cu")"#);
        assert!(plain.contains(r#"(layers "B.Cu" "B.Mask" "B.Paste")"#), "{plain}");
        let window = pad(r#""" smd rect (at 0 0) (size 1 1) (layers "F.Paste")"#);
        assert!(window.contains(r#"(layers "F.Paste")"#), "{window}");
    }
}
