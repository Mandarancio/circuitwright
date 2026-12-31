//! The symbols, footprints and 3D models of EasyEDA's official library, by
//! the number a part has at LCSC, as KiCad files in a library folder.
//!
//! They are EasyEDA's, and their licence is narrow: see [`TERMS`]. So nothing
//! is taken before the user has accepted it, which the settings keep, and
//! what is taken says whose it is.

use std::path::Path;

use serde_json::Value;

use crate::import::{File, keep};
use crate::online::{agent, failed};

const PART: &str = "https://easyeda.com/api/products";
const MODEL: &str = "https://modules.easyeda.com/qAxj6KHrDKw4blvCG8QJPs7Y";
/// The library they are kept in.
pub const LIBRARY: &str = "EasyEDA";

/// Whose the drawings are, for wherever one is shown.
pub const CREDIT: &str = "JLCEDA/EasyEDA Official Library";
pub const HOMEPAGES: [&str; 2] = ["https://easyeda.com", "https://lceda.cn/"];

/// What the user accepts, line by line. The quotes are of the licence that
/// comes with each drawing.
pub const TERMS: [&str; 5] = [
    "\"The copyright and related rights of the JLCEDA/EasyEDA Official Library, including but not limited to device parameters, schematic symbols, PCB footprints, 3D models, modules and related data, belong to JLCEDA/EasyEDA.\"",
    "\"The JLCEDA/EasyEDA official library or modules may be used in any commercial circuit design when used in JLCEDA/EasyEDA.\" Circuitwright is not JLCEDA/EasyEDA, so this gives no permission for commercial designs made here.",
    "\"Do not delete, alter, hide or obscure the above copyright and source information.\" The files say where they are from; leave that in, also when you share the project.",
    "The drawings are kept in your project's library folder. Whether you may use and share them is for you to make sure of; Circuitwright has no agreement with EasyEDA.",
    "The number of each part you fetch is sent to easyeda.com. Check every drawing with the data sheet.",
];

/// Why nothing was fetched when the terms are not accepted.
pub const NOT_ACCEPTED: &str = "EasyEDA's licence has to be accepted first, in the settings";

/// The parts of the library that were made.
#[derive(Debug, Clone, PartialEq)]
pub struct Fetched {
    pub symbol: String,
    pub footprint: String,
    pub model: bool,
}

/// Fetches the drawings of the part `C<lcsc>` into the library folder
/// `into`. Takes seconds; not for the window's thread.
pub fn fetch(accepted: bool, lcsc: u64, into: &Path) -> Result<Fetched, String> {
    if !accepted {
        return Err(NOT_ACCEPTED.into());
    }
    let address = format!("{PART}/C{lcsc}/components");
    let mut answer = agent().get(&address).query("version", "6.4.19.5").call().map_err(failed)?;
    let text = answer.body_mut().read_to_string().map_err(failed)?;
    let drawn = drawings(&text, lcsc)?;
    let model = drawn.model.as_ref().and_then(|model| {
        let mut answer = agent().get(format!("{MODEL}/{}", model.uuid)).call().ok()?;
        let bytes = answer.body_mut().with_config().limit(50 << 20).read_to_vec().ok()?;
        bytes.starts_with(b"ISO-10303").then_some(bytes)
    });
    store(&drawn, model, into)
}

fn store(drawn: &Drawn, model: Option<Vec<u8>>, into: &Path) -> Result<Fetched, String> {
    let there = model.is_some();
    let mut files = vec![
        File {
            name: format!("{}.kicad_mod", drawn.package),
            folder: format!("{LIBRARY}.pretty"),
            bytes: drawn.footprint(there, into).into_bytes(),
        },
        File { name: format!("{LIBRARY}.kicad_sym"), folder: String::new(), bytes: drawn.symbol.clone().into_bytes() },
    ];
    if let (Some(bytes), Some(model)) = (model, &drawn.model) {
        files.push(File { name: format!("{}.step", model.name), folder: String::new(), bytes });
    }
    let done = keep(files, LIBRARY, into)?;
    let notice = into.join(format!("{LIBRARY}-LICENCE.txt"));
    std::fs::write(&notice, &drawn.notice).map_err(|error| format!("Cannot write {}: {error}", notice.display()))?;
    Ok(Fetched {
        symbol: done.parts.first().cloned().ok_or("EasyEDA has no symbol for it")?,
        footprint: done.footprints.first().cloned().ok_or("EasyEDA has no footprint for it")?,
        model: there,
    })
}

// ------------------------------------------------------------ the drawings

#[derive(Debug)]
struct Model {
    uuid: String,
    name: String,
    /// Its middle, in millimetres from that of the footprint, y down.
    at: [f64; 2],
    turned: [f64; 3],
}

#[derive(Debug)]
struct Drawn {
    /// A whole library, with this symbol alone.
    symbol: String,
    package: String,
    /// What is in the footprint, but for its model.
    copper: String,
    model: Option<Model>,
    notice: String,
}

/// Both of its editors count in hundredths of an inch.
const UNIT: f64 = 0.254;

fn mm(value: f64) -> f64 {
    // Not `-0`.
    (value * UNIT * 1e4).round() / 1e4 + 0.0
}

fn number(text: Option<&&str>) -> f64 {
    text.and_then(|text| text.trim().parse().ok()).filter(|n: &f64| n.is_finite()).unwrap_or(0.0)
}

fn quoted(text: &str) -> String {
    let text: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A name that ids and files can have.
fn name(text: &str) -> String {
    let safe = |c: char| if c.is_alphanumeric() || "-_.+".contains(c) { c } else { '_' };
    let name: String = text.trim().chars().map(safe).collect();
    let name = name.trim_matches(['.', '_']);
    if name.is_empty() { "part".into() } else { name.into() }
}

fn shapes(drawing: &Value) -> Vec<&str> {
    drawing["shape"].as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// A number that may be written as a text.
fn value(value: &Value) -> f64 {
    value.as_f64().or_else(|| value.as_str()?.trim().parse().ok()).unwrap_or(0.0)
}

fn drawings(text: &str, lcsc: u64) -> Result<Drawn, String> {
    let answer: Value = serde_json::from_str(text).map_err(|error| format!("The answer cannot be read: {error}"))?;
    let part = &answer["result"];
    let package = &part["packageDetail"];
    if !part["dataStr"].is_object() || !package["dataStr"].is_object() {
        return Err(format!("EasyEDA has no drawings for C{lcsc}"));
    }
    let notice = part["dataStr"]["head"]["license"].as_str().unwrap_or_default();
    let notice = format!("The files named {LIBRARY} in this library are of the {CREDIT}:\n{}\n\n{notice}\n", HOMEPAGES.join("\n"));
    let title = part["title"].as_str().unwrap_or_default();
    let (copper, model) = copper(&package["dataStr"])?;
    let package = name(package["title"].as_str().unwrap_or_default());
    Ok(Drawn { symbol: symbol(part, title, &package, lcsc)?, package, copper, model, notice })
}

// -------------------------------------------------------------- the symbol

/// A pin: its number, name, kind, place, angle and length.
struct Pin {
    number: String,
    name: String,
    kind: &'static str,
    at: [f64; 2],
    angle: i32,
    length: f64,
    named: bool,
    numbered: bool,
    style: &'static str,
}

fn pin(shape: &str) -> Option<Pin> {
    let parts: Vec<Vec<&str>> = shape.split("^^").map(|part| part.split('~').collect()).collect();
    let head = parts.first()?;
    let text = |part: usize| parts.get(part).and_then(|part| part.get(4)).map_or("", |text| text.trim());
    let shown = |part: usize| parts.get(part).and_then(|part| part.first()) == Some(&"1");
    let line = lines(parts.get(2)?.first()?);
    let line = line.first()?;
    let (from, to) = (line.first()?, line.last()?);
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    // The way of the line, from its end to the body.
    let angle = match (dx.abs() >= dy.abs(), dx > 0.0, dy > 0.0) {
        (true, true, _) => 0,
        (true, false, _) => 180,
        (false, _, true) => 270,
        (false, _, false) => 90,
    };
    let number = if text(4).is_empty() { head.get(3)?.trim() } else { text(4) };
    Some(Pin {
        number: number.to_string(),
        name: text(3).to_string(),
        kind: ["unspecified", "input", "output", "bidirectional", "power_in"]
            .get(self::number(head.get(2)) as usize)
            .unwrap_or(&"unspecified"),
        at: [self::number(head.get(4)), self::number(head.get(5))],
        angle,
        length: dx.abs().max(dy.abs()),
        named: shown(3),
        numbered: shown(4),
        style: match (shown(5), shown(6)) {
            (true, true) => "inverted_clock",
            (true, false) => "inverted",
            (false, true) => "clock",
            (false, false) => "line",
        },
    })
}

fn symbol(part: &Value, title: &str, package: &str, lcsc: u64) -> Result<String, String> {
    // A part with several units has a drawing for each.
    let units: Vec<&Value> = part["subparts"].as_array().into_iter().flatten().map(|unit| &unit["dataStr"]).collect();
    let units = if units.is_empty() { vec![&part["dataStr"]] } else { units };
    let called = name(title);
    let mut body = String::new();
    let (mut named, mut numbered) = (false, false);
    let mut count = 0;
    for (index, unit) in units.into_iter().enumerate() {
        let shapes = shapes(unit);
        let pins: Vec<Pin> = shapes.iter().filter(|shape| shape.starts_with("P~")).filter_map(|shape| pin(shape)).collect();
        let Some(first) = pins.first() else { continue };
        count += pins.len();
        // The middle, but with the pins on the grid.
        let origin = [0, 1].map(|axis| {
            let least = pins.iter().map(|pin| pin.at[axis]).fold(f64::MAX, f64::min);
            let most = pins.iter().map(|pin| pin.at[axis]).fold(f64::MIN, f64::max);
            first.at[axis] + (((least + most) / 2.0 - first.at[axis]) / 10.0).round() * 10.0
        });
        let at = |[x, y]: [f64; 2]| format!("{} {}", mm(x - origin[0]), mm(origin[1] - y));
        body += &format!("\t\t(symbol {}\n", quoted(&format!("{called}_{}_1", index + 1)));
        let stroke = "(stroke (width 0.254) (type default))";
        for shape in &shapes {
            let fields: Vec<&str> = shape.split('~').collect();
            let field = |index: usize| number(fields.get(index));
            let text = |index: usize| fields.get(index).copied().unwrap_or_default();
            let drawn: Vec<Vec<[f64; 2]>> = match fields[0] {
                "R" => {
                    let (from, to) = ([field(1), field(2)], [field(1) + field(5), field(2) + field(6)]);
                    body += &format!(
                        "\t\t\t(rectangle (start {}) (end {}) {stroke} (fill (type background)))\n",
                        at(from),
                        at(to)
                    );
                    continue;
                }
                "E" | "C" => {
                    let (wide, high) = (field(3), if fields[0] == "E" { field(4) } else { field(3) });
                    if (wide - high).abs() < 0.01 {
                        let centre = at([field(1), field(2)]);
                        body += &format!(
                            "\t\t\t(circle (center {centre}) (radius {}) {stroke} (fill (type none)))\n",
                            mm(wide)
                        );
                        continue;
                    }
                    let turn = |step: i32| f64::from(step) * std::f64::consts::TAU / 24.0;
                    vec![(0..=24).map(|s| [field(1) + wide * turn(s).cos(), field(2) + high * turn(s).sin()]).collect()]
                }
                "L" => vec![vec![[field(1), field(2)], [field(3), field(4)]]],
                "PL" => vec![points(text(1))],
                "PG" => {
                    let mut points = points(text(1));
                    points.extend(points.first().copied());
                    vec![points]
                }
                "PT" | "A" => lines(text(1)),
                _ => continue,
            };
            for line in drawn.iter().filter(|line| line.len() > 1) {
                let points: String = line.iter().map(|point| format!(" (xy {})", at(*point))).collect();
                body += &format!("\t\t\t(polyline (pts{points}) {stroke} (fill (type none)))\n");
            }
        }
        for pin in &pins {
            named |= pin.named;
            numbered |= pin.numbered;
            let font = "(effects (font (size 1.27 1.27)))";
            body += &format!(
                "\t\t\t(pin {} {} (at {} {}) (length {}) (name {} {font}) (number {} {font}))\n",
                pin.kind,
                pin.style,
                at(pin.at),
                pin.angle,
                mm(pin.length),
                quoted(&pin.name),
                quoted(&pin.number),
            );
        }
        body += "\t\t)\n";
    }
    if count == 0 {
        return Err(format!("EasyEDA has no symbol for C{lcsc}"));
    }
    let known = &part["dataStr"]["head"]["c_para"];
    let letters = known["pre"].as_str().unwrap_or("U").trim_end_matches('?');
    let hidden = |name: &str, value: &str| {
        format!("\t\t(property {} {} (at 0 0 0) (effects (font (size 1.27 1.27)) (hide yes)))\n", quoted(name), quoted(value))
    };
    let shown = |name: &str, value: &str, y: f64| {
        format!("\t\t(property {} {} (at 0 {y} 0) (effects (font (size 1.27 1.27))))\n", quoted(name), quoted(value))
    };
    let tag = part["tags"][0].as_str().unwrap_or_default();
    let mut text = String::from("(kicad_symbol_lib\n\t(version 20231120)\n\t(generator \"circuitwright\")\n");
    text += &format!("\t(symbol {}\n", quoted(&called));
    if !numbered {
        text += "\t\t(pin_numbers hide)\n";
    }
    text += if named { "\t\t(pin_names (offset 0.508))\n" } else { "\t\t(pin_names (offset 0.508) hide)\n" };
    text += "\t\t(in_bom yes)\n\t\t(on_board yes)\n";
    text += &shown("Reference", if letters.is_empty() { "U" } else { letters }, 2.54);
    text += &shown("Value", title, -2.54);
    text += &hidden("Footprint", &format!("{LIBRARY}:{package}"));
    text += &hidden("Datasheet", "");
    text += &hidden("Description", &format!("{tag}{}{title}, LCSC C{lcsc}, from the {CREDIT}", if tag.is_empty() { "" } else { ", " }));
    text += &hidden("LCSC", &format!("C{lcsc}"));
    text += &hidden("Source", &format!("{CREDIT}, {}. Copyright JLCEDA/EasyEDA", HOMEPAGES.join(", ")));
    text += &body;
    text += "\t)\n)\n";
    Ok(text)
}

// ----------------------------------------------------------- the footprint

fn layer(id: &str) -> Option<&'static str> {
    Some(match id {
        "1" => "F.Cu",
        "2" => "B.Cu",
        "3" => "F.SilkS",
        "4" => "B.SilkS",
        "13" | "99" => "F.Fab",
        "14" => "B.Fab",
        _ => return None,
    })
}

/// The size and the turn of a pad: its corners say which way it is turned,
/// counter-clockwise.
fn turned(kind: &str, [wide, high]: [f64; 2], corners: &[[f64; 2]], told: f64) -> f64 {
    let [a, b, ..] = corners else { return told };
    let (dx, dy) = (b[0] - a[0], a[1] - b[1]);
    let angle = dy.atan2(dx).to_degrees();
    let along_width = match kind {
        "OVAL" => wide >= high,
        _ => (dx.hypot(dy) - wide).abs() <= (dx.hypot(dy) - high).abs(),
    };
    let angle = if along_width { angle } else { angle - 90.0 };
    // Half a turn changes nothing.
    ((angle * 100.0).round() / 100.0).rem_euclid(180.0)
}

fn copper(drawing: &Value) -> Result<(String, Option<Model>), String> {
    let origin = [value(&drawing["head"]["x"]), value(&drawing["head"]["y"])];
    let place = |[x, y]: [f64; 2]| [mm(x - origin[0]), mm(y - origin[1])];
    let at = |point: [f64; 2]| {
        let [x, y] = place(point);
        format!("{x} {y}")
    };
    let mut out = String::new();
    let mut model = None;
    let (mut least, mut most) = ([f64::MAX; 2], [f64::MIN; 2]);
    let mut around = |point: [f64; 2], by: [f64; 2]| {
        let point = place(point);
        for axis in [0, 1] {
            least[axis] = least[axis].min(point[axis] - by[axis]);
            most[axis] = most[axis].max(point[axis] + by[axis]);
        }
    };
    let mut pads = 0;
    for shape in shapes(drawing) {
        let fields: Vec<&str> = shape.split('~').collect();
        let field = |index: usize| number(fields.get(index));
        let text = |index: usize| fields.get(index).copied().unwrap_or_default();
        let stroke = |width: f64| format!("(stroke (width {}) (type solid))", mm(width).max(0.05));
        let mut polyline = |out: &mut String, line: &[[f64; 2]], width: f64, layer: &str| {
            for pair in line.windows(2) {
                *out += &format!("\t(fp_line (start {}) (end {}) {} (layer \"{layer}\"))\n", at(pair[0]), at(pair[1]), stroke(width));
            }
            if layer.ends_with("Fab") {
                line.iter().for_each(|point| around(*point, [0.0; 2]));
            }
        };
        match fields[0] {
            "PAD" => {
                let centre = [field(2), field(3)];
                let size = [field(4), field(5)];
                let corners = points(text(10));
                let kind = text(1);
                let (mut form, mut angle, mut extra) = (
                    match kind {
                        "ELLIPSE" if size[0] == size[1] => "circle",
                        "ELLIPSE" | "OVAL" => "oval",
                        _ => "rect",
                    },
                    if kind == "POLYGON" { 0.0 } else { turned(kind, size, &corners, field(11)) },
                    String::new(),
                );
                let (mut centre, mut size) = (centre, size.map(mm));
                if kind == "POLYGON" && corners.len() > 2 {
                    let low = [0, 1].map(|axis| corners.iter().map(|c| c[axis]).fold(f64::MAX, f64::min));
                    let high = [0, 1].map(|axis| corners.iter().map(|c| c[axis]).fold(f64::MIN, f64::max));
                    let box_of = (high[0] - low[0]) * (high[1] - low[1]);
                    if area(&corners) >= 0.98 * box_of {
                        // A rectangle, drawn by its corners.
                        centre = [0, 1].map(|axis| (low[axis] + high[axis]) / 2.0);
                        size = [0, 1].map(|axis| mm(high[axis] - low[axis]));
                    } else {
                        let least = size[0].min(size[1]) / 4.0;
                        let points: String = corners
                            .iter()
                            .map(|c| format!(" (xy {} {})", mm(c[0] - centre[0]), mm(c[1] - centre[1])))
                            .collect();
                        form = "custom";
                        size = [least, least];
                        extra = format!(
                            " (options (clearance outline) (anchor circle)) (primitives (gr_poly (pts{points}) (width 0) (fill yes)))"
                        );
                        corners.iter().for_each(|corner| around(*corner, [0.0; 2]));
                    }
                }
                let hole = mm(2.0 * field(9));
                let (sort, drill, layers) = if hole > 0.0 {
                    let long = mm(field(13));
                    let drill = match (long > hole, size[0] >= size[1]) {
                        (false, _) => format!(" (drill {hole})"),
                        (true, true) => format!(" (drill oval {long} {hole})"),
                        (true, false) => format!(" (drill oval {hole} {long})"),
                    };
                    let sort = if text(15) == "N" { "np_thru_hole" } else { "thru_hole" };
                    (sort, drill, "\"*.Cu\" \"*.Mask\"")
                } else if text(6) == "2" {
                    ("smd", String::new(), "\"B.Cu\" \"B.Paste\" \"B.Mask\"")
                } else {
                    ("smd", String::new(), "\"F.Cu\" \"F.Paste\" \"F.Mask\"")
                };
                if size[0] <= 0.0 || size[1] <= 0.0 {
                    continue;
                }
                angle += 0.0;
                let (sin, cos) = angle.to_radians().sin_cos();
                let half = [
                    (size[0] * cos).abs() / 2.0 + (size[1] * sin).abs() / 2.0,
                    (size[0] * sin).abs() / 2.0 + (size[1] * cos).abs() / 2.0,
                ];
                around(centre, half);
                pads += 1;
                out += &format!(
                    "\t(pad {} {sort} {form} (at {} {angle}) (size {} {}){drill} (layers {layers}){extra})\n",
                    quoted(text(8)),
                    at(centre),
                    size[0],
                    size[1],
                );
            }
            "HOLE" => {
                let across = mm(2.0 * field(3));
                around([field(1), field(2)], [across / 2.0; 2]);
                out += &format!(
                    "\t(pad \"\" np_thru_hole circle (at {}) (size {across} {across}) (drill {across}) (layers \"*.Cu\" \"*.Mask\"))\n",
                    at([field(1), field(2)])
                );
            }
            "VIA" => {
                let (across, hole) = (mm(field(3)), mm(2.0 * field(5)));
                out += &format!(
                    "\t(pad \"\" thru_hole circle (at {}) (size {across} {across}) (drill {hole}) (layers \"*.Cu\" \"*.Mask\"))\n",
                    at([field(1), field(2)])
                );
            }
            "TRACK" | "ARC" => {
                // Not what is copper: a line of it would join pads unseen.
                let Some(layer) = layer(text(2)).filter(|layer| !layer.ends_with("Cu")) else { continue };
                let drawn = if fields[0] == "TRACK" { vec![points(text(4))] } else { lines(text(4)) };
                drawn.iter().for_each(|line| polyline(&mut out, line, field(1), layer));
            }
            "RECT" => {
                let Some(layer) = layer(text(5)).filter(|layer| !layer.ends_with("Cu")) else { continue };
                let ([x, y], [w, h]) = ([field(1), field(2)], [field(3), field(4)]);
                let line = [[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]];
                polyline(&mut out, &line, field(8), layer);
            }
            "CIRCLE" => {
                let Some(layer) = layer(text(5)).filter(|layer| !layer.ends_with("Cu")) else { continue };
                let centre = [field(1), field(2)];
                out += &format!(
                    "\t(fp_circle (center {}) (end {}) {} (fill none) (layer \"{layer}\"))\n",
                    at(centre),
                    at([centre[0] + field(3), centre[1]]),
                    stroke(field(4)),
                );
            }
            "SOLIDREGION" if text(1) == "99" => {
                lines(text(3)).iter().for_each(|line| polyline(&mut out, line, 0.4, "F.Fab"));
            }
            "SVGNODE" => model = self::model(&shape["SVGNODE~".len()..], origin).or(model),
            _ => {}
        }
    }
    if pads == 0 {
        return Err("EasyEDA has no footprint for it".into());
    }
    let round = |value: f64, up: bool| {
        let value = value * 20.0;
        (if up { value.ceil() } else { value.floor() }) / 20.0 + 0.0
    };
    let (from, to) = (least.map(|v| round(v - 0.25, false)), most.map(|v| round(v + 0.25, true)));
    out += &format!(
        "\t(fp_rect (start {} {}) (end {} {}) (stroke (width 0.05) (type solid)) (fill none) (layer \"F.CrtYd\"))\n",
        from[0], from[1], to[0], to[1]
    );
    let mut text = String::new();
    for (sort, value, y, layer) in
        [("Reference", "REF**", from[1] - 1.0, "F.SilkS"), ("Value", "", to[1] + 1.0, "F.Fab")]
    {
        text += &format!(
            "\t(property \"{sort}\" \"{value}\" (at 0 {y} 0) (layer \"{layer}\") (effects (font (size 1 1) (thickness 0.15))))\n"
        );
    }
    Ok((text + &out, model))
}

fn area(corners: &[[f64; 2]]) -> f64 {
    let next = corners.iter().cycle().skip(1);
    let twice: f64 = corners.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
    twice.abs() / 2.0
}

/// The 3D model a footprint names, in the middle of its outline there.
fn model(text: &str, origin: [f64; 2]) -> Option<Model> {
    let node: Value = serde_json::from_str(text).ok()?;
    let known = &node["attrs"];
    let uuid = known["uuid"].as_str()?;
    if uuid.is_empty() || !uuid.chars().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    let outline: Vec<[f64; 2]> = node["childNodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|child| child["attrs"]["points"].as_str())
        .flat_map(points)
        .collect();
    let told: Vec<f64> = known["c_origin"].as_str()?.split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let middle = |axis: usize| {
        let least = outline.iter().map(|point| point[axis]).fold(f64::MAX, f64::min);
        let most = outline.iter().map(|point| point[axis]).fold(f64::MIN, f64::max);
        if outline.is_empty() { told.get(axis).copied().unwrap_or(origin[axis]) } else { (least + most) / 2.0 }
    };
    let turned: Vec<f64> =
        known["c_rotation"].as_str().unwrap_or("").split(',').filter_map(|v| v.trim().parse().ok()).collect();
    let turned = [0, 1, 2].map(|axis| (360.0 - turned.get(axis).copied().unwrap_or(0.0)).rem_euclid(360.0));
    let at = [mm(middle(0) - origin[0]), mm(middle(1) - origin[1])];
    Some(Model { uuid: uuid.into(), name: name(known["title"].as_str().unwrap_or(uuid)), at, turned })
}

impl Drawn {
    /// The footprint's file, for the library folder `into`.
    fn footprint(&self, with_model: bool, into: &Path) -> String {
        let mut text = format!(
            "(footprint {}\n\t(version 20240108)\n\t(generator \"circuitwright\")\n\t(layer \"F.Cu\")\n",
            quoted(&self.package)
        );
        let about = format!("{}, from the {CREDIT}, {}. Copyright JLCEDA/EasyEDA", self.package, HOMEPAGES.join(", "));
        text += &format!("\t(descr {})\n", quoted(&about));
        let drilled = self.copper.contains(" thru_hole ");
        text += if drilled { "\t(attr through_hole)\n" } else { "\t(attr smd)\n" };
        text += &self.copper;
        if let Some(model) = self.model.as_ref().filter(|_| with_model) {
            let of_project = into.file_name().is_some_and(|name| name == cw_kicad::installed::PROJECT_FOLDER);
            let folder = match of_project {
                true => format!("${{KIPRJMOD}}/{}", cw_kicad::installed::PROJECT_FOLDER),
                false => into.to_string_lossy().replace('\\', "/"),
            };
            let [x, y] = model.at;
            let [a, b, c] = model.turned;
            text += &format!(
                "\t(model {}\n\t\t(offset (xyz {x} {} 0))\n\t\t(scale (xyz 1 1 1))\n\t\t(rotate (xyz {a} {b} {c}))\n\t)\n",
                quoted(&format!("{folder}/models/{}.step", model.name)),
                -y + 0.0,
            );
        }
        text + ")\n"
    }
}

// ----------------------------------------------------------- lines of SVG

/// `1 2 3 4` as points.
fn points(text: &str) -> Vec<[f64; 2]> {
    let numbers: Vec<f64> =
        text.split([' ', ',']).filter(|v| !v.is_empty()).filter_map(|v| v.parse().ok()).collect();
    numbers.as_chunks::<2>().0.to_vec()
}

/// The commands and the numbers of a path: `M10-5h.5` too.
fn tokens(path: &str) -> Vec<Result<f64, char>> {
    let mut found = Vec::new();
    let mut text = String::new();
    let flush = |text: &mut String, found: &mut Vec<Result<f64, char>>| {
        if let Ok(number) = text.parse() {
            found.push(Ok(number));
        }
        text.clear();
    };
    for c in path.chars() {
        let exponent = text.ends_with(['e', 'E']);
        match c {
            'e' | 'E' if !text.is_empty() => text.push(c),
            '0'..='9' => text.push(c),
            '-' | '+' if exponent => text.push(c),
            '-' | '+' => {
                flush(&mut text, &mut found);
                text.push(c);
            }
            '.' if text.contains('.') => {
                flush(&mut text, &mut found);
                text.push(c);
            }
            '.' => text.push(c),
            c => {
                flush(&mut text, &mut found);
                if c.is_ascii_alphabetic() {
                    found.push(Err(c));
                }
            }
        }
    }
    flush(&mut text, &mut found);
    found
}

/// The lines of an SVG path, with its curves in short pieces.
fn lines(path: &str) -> Vec<Vec<[f64; 2]>> {
    let tokens = tokens(path);
    let mut lines: Vec<Vec<[f64; 2]>> = Vec::new();
    let mut now = [0.0, 0.0];
    let mut command = 'M';
    let mut index = 0;
    while index < tokens.len() {
        if let Err(letter) = tokens[index] {
            command = letter;
            index += 1;
            if letter.eq_ignore_ascii_case(&'z') {
                if let Some(line) = lines.last_mut()
                    && let Some(first) = line.first().copied()
                {
                    line.push(first);
                    now = first;
                }
                continue;
            }
        }
        let needed = match command.to_ascii_lowercase() {
            'h' | 'v' => 1,
            'm' | 'l' | 't' => 2,
            's' | 'q' => 4,
            'c' => 6,
            'a' => 7,
            _ => return lines,
        };
        let numbers: Vec<f64> = tokens[index..].iter().map_while(|token| token.ok()).take(needed).collect();
        if numbers.len() < needed {
            return lines;
        }
        index += needed;
        let base = if command.is_ascii_lowercase() { now } else { [0.0, 0.0] };
        let point = |at: usize| [base[0] + numbers[at], base[1] + numbers[at + 1]];
        let from = now;
        let mut along: Vec<[f64; 2]> = Vec::new();
        match command.to_ascii_lowercase() {
            'm' => {
                now = point(0);
                lines.push(vec![now]);
                // Further points are of lines.
                command = if command == 'm' { 'l' } else { 'L' };
                continue;
            }
            'h' => along.push([base[0] + numbers[0], from[1]]),
            'v' => along.push([from[0], base[1] + numbers[0]]),
            'c' => {
                let (a, b, to) = (point(0), point(2), point(4));
                along.extend((1..=8).map(|step| {
                    let t = f64::from(step) / 8.0;
                    let u = 1.0 - t;
                    [0, 1].map(|axis| {
                        u * u * u * from[axis] + 3.0 * u * u * t * a[axis] + 3.0 * u * t * t * b[axis] + t * t * t * to[axis]
                    })
                }));
            }
            'q' => {
                let (a, to) = (point(0), point(2));
                along.extend((1..=8).map(|step| {
                    let t = f64::from(step) / 8.0;
                    let u = 1.0 - t;
                    [0, 1].map(|axis| u * u * from[axis] + 2.0 * u * t * a[axis] + t * t * to[axis])
                }));
            }
            'a' => along = arc(from, &numbers, point(5)),
            _ => along.push(point(needed - 2)),
        }
        now = along.last().copied().unwrap_or(now);
        if lines.is_empty() {
            lines.push(vec![from]);
        }
        if let Some(line) = lines.last_mut() {
            line.extend(along);
        }
    }
    lines
}

/// An arc of SVG in pieces, by the way its standard gives.
fn arc(from: [f64; 2], numbers: &[f64], to: [f64; 2]) -> Vec<[f64; 2]> {
    let (mut rx, mut ry) = (numbers[0].abs(), numbers[1].abs());
    let (sin, cos) = numbers[2].to_radians().sin_cos();
    let (large, sweep) = (numbers[3] != 0.0, numbers[4] != 0.0);
    let half = [(from[0] - to[0]) / 2.0, (from[1] - to[1]) / 2.0];
    let p = [cos * half[0] + sin * half[1], -sin * half[0] + cos * half[1]];
    if rx == 0.0 || ry == 0.0 || (p[0] == 0.0 && p[1] == 0.0) {
        return vec![to];
    }
    let short = (p[0] / rx).powi(2) + (p[1] / ry).powi(2);
    if short > 1.0 {
        (rx, ry) = (rx * short.sqrt(), ry * short.sqrt());
    }
    let below = (rx * p[1]).powi(2) + (ry * p[0]).powi(2);
    let root = (((rx * ry).powi(2) - below) / below).max(0.0).sqrt() * if large == sweep { -1.0 } else { 1.0 };
    let c = [root * rx * p[1] / ry, -root * ry * p[0] / rx];
    let centre = [cos * c[0] - sin * c[1] + (from[0] + to[0]) / 2.0, sin * c[0] + cos * c[1] + (from[1] + to[1]) / 2.0];
    let start = ((p[1] - c[1]) / ry).atan2((p[0] - c[0]) / rx);
    let end = ((-p[1] - c[1]) / ry).atan2((-p[0] - c[0]) / rx);
    let mut turn = end - start;
    if sweep && turn < 0.0 {
        turn += std::f64::consts::TAU;
    } else if !sweep && turn > 0.0 {
        turn -= std::f64::consts::TAU;
    }
    let steps = (turn.abs() / 0.3).ceil().max(2.0) as i32;
    let mut points: Vec<[f64; 2]> = (1..steps)
        .map(|step| {
            let angle = start + turn * f64::from(step) / f64::from(steps);
            let (x, y) = (rx * angle.cos(), ry * angle.sin());
            [centre[0] + cos * x - sin * y, centre[1] + sin * x + cos * y]
        })
        .collect();
    points.push(to);
    points
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_kicad::installed;

    /// A part in EasyEDA's form, made for this test.
    fn answer() -> String {
        let pin = |kind: u8, number: u8, name: &str, x: i32, y: i32, line: &str, bar: u8| {
            format!("P~show~{kind}~{number}~{x}~{y}~0~g{number}~0^^{x}~{y}^^{line}~#880000^^1~0~0~0~{name}~start~~~#00F^^1~0~0~0~{number}~end~~~#00F^^{bar}~0~0^^0~M 0 0")
        };
        let symbol = [
            pin(4, 1, "VIN", 360, 290, "M 360 290 h 10", 0),
            pin(1, 2, "EN", 360, 310, "M360,310h10", 1),
            pin(2, 3, "OUT", 440, 300, "M 440 300 h -10", 0),
            pin(4, 4, "GND", 400, 340, "M 400 340 v -10", 0),
            "R~370~280~2~2~60~50~#880000~1~0~none~g9~0~".into(),
            "E~375~285~1.5~1.5~#880000~1~0~#880000~g10~0".into(),
            "PL~380 300 390 300 390 310~#880000~1~0~none~g11~0".into(),
            "A~M 400 300 A 5 5 0 0 1 410 300~~#880000~1~0~none~g12~0".into(),
        ];
        let outline = r##"SVGNODE~{"attrs":{"uuid":"abc123","c_origin":"3990,2990","c_rotation":"0,0,90","z":"0","title":"BODY/1"},"childNodes":[{"attrs":{"points":"4000 2995 4020 2995 4020 3005 4000 3005"}}]}"##;
        let copper = [
            // Wider than high, then turned by a quarter and by an eighth.
            "PAD~RECT~3990~3000~10~4~1~~1~0~3985 2998 3995 2998 3995 3002 3985 3002~0~g1~0~~Y~0",
            "PAD~OVAL~4010~3000~4~10~1~~2~0~4010 2997 4010 3003~0~g2~0~~Y~0",
            "PAD~RECT~4000~3020~10~4~1~~3~0~3995 3015 4002.0711 3022.0711 3999.2426 3024.8995 3992.1716 3017.8284~315~g3~0~~Y~0",
            "PAD~OVAL~4000~2980~5~9~11~~4~1.5~4000 2978 4000 2982~0~g4~6~4000 2978.5 4000 2981.5~Y~0",
            "PAD~POLYGON~4030~3000~4~8~1~~4~0~4028 2996 4032 2996 4032 3004 4028 3004~0~g5~0~~Y~0",
            "PAD~POLYGON~4040~3000~8~8~1~~4~0~4036 2996 4044 2996 4036 3004~0~g6~0~~Y~0",
            "HOLE~3980~3000~2~g7~0",
            "TRACK~0.6~3~~3985 2990 4015 2990~g8~0",
            "TRACK~0.6~1~~3985 2990 4015 2990~g8~0",
            "CIRCLE~3984~2988~1~0.6~3~g9~0~~",
            "SOLIDREGION~99~~M 3985 2985 L 4015 2985 L 4015 3015 Z ~solid~g10~~~~0",
            "TEXT~N~4000~3000~1~0~0~3~~7~X~M 0 0~~g11",
            outline,
        ];
        serde_json::json!({ "success": true, "result": {
            "title": "ACME 7/3", "tags": ["Regulators"],
            "dataStr": { "head": { "x": 400, "y": 300, "c_para": { "pre": "U?" }, "license": "Ours, \"all\" of it" }, "shape": symbol },
            "packageDetail": { "title": "SOT-4(X)", "dataStr": { "head": { "x": 4000, "y": "3000" }, "shape": copper } },
        }})
        .to_string()
    }

    struct Scratch(std::path::PathBuf);
    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn nothing_is_fetched_before_the_licence_is_accepted() {
        let nowhere = Path::new("/nonexistent");
        assert_eq!(fetch(false, 7593, nowhere).unwrap_err(), NOT_ACCEPTED);
    }

    #[test]
    fn a_part_becomes_files_that_say_whose_they_are() {
        let scratch = Scratch(std::env::temp_dir().join(format!("cw-easyeda-{}", uuid::Uuid::new_v4())));
        let into = scratch.0.join(installed::PROJECT_FOLDER);
        let drawn = drawings(&answer(), 42).unwrap();
        let done = store(&drawn, Some(b"ISO-10303-21;".to_vec()), &into).unwrap();
        assert_eq!(done, Fetched { symbol: "EasyEDA:ACME_7_3".into(), footprint: "EasyEDA:SOT-4_X".into(), model: true });

        let library = std::fs::read_to_string(into.join("symbols/EasyEDA.kicad_sym")).unwrap();
        let found = installed::symbol_in("EasyEDA", "ACME_7_3", &library).unwrap();
        assert_eq!((found.info.footprint.as_str(), found.info.reference.as_str()), ("EasyEDA:SOT-4_X", "U"));
        let pins: Vec<_> = found
            .symbol
            .pins
            .iter()
            .map(|p| (p.number.as_str(), p.name.as_str(), p.at.position.x.0, p.at.position.y.0, p.at.rotation.0))
            .collect();
        assert_eq!(
            pins,
            [("1", "VIN", -10.16, 7.62, 0.0), ("2", "EN", -10.16, 2.54, 0.0), ("3", "OUT", 10.16, 5.08, 180.0), ("4", "GND", 0.0, -5.08, 90.0)]
        );
        assert!(library.contains("(pin input inverted") && library.contains("(pin power_in line"));

        let file = std::fs::read_to_string(into.join("footprints/EasyEDA.pretty/SOT-4_X.kicad_mod")).unwrap();
        for text in [&library, &file] {
            assert!(text.contains(CREDIT) && text.contains("https://easyeda.com") && text.contains("Copyright"));
        }
        let notice = std::fs::read_to_string(into.join("EasyEDA-LICENCE.txt")).unwrap();
        assert!(notice.contains("Ours, \"all\" of it"));
        assert!(into.join("models/BODY_1.step").is_file());

        let _turn = crate::OPEN_PROJECT.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        installed::use_project(&scratch.0);
        let footprint = cw_pcb::library::footprint("EasyEDA:SOT-4_X").unwrap();
        let pads: Vec<_> = footprint.pads.iter().map(|p| (p.number.as_str(), p.at, p.size, p.rotation)).collect();
        assert_eq!(pads[0], ("1", [-2.54, 0.0], [2.54, 1.016], 0.0));
        assert_eq!(pads[1], ("2", [2.54, 0.0], [1.016, 2.54], 0.0));
        assert_eq!(pads[2], ("3", [0.0, 5.08], [2.54, 1.016], 135.0), "clockwise on the screen");
        assert_eq!(pads[4], ("4", [7.62, 0.0], [1.016, 2.032], 0.0), "a rectangle by its corners");
        assert!(file.contains("(drill oval 0.762 1.524)") && file.contains("np_thru_hole circle (at -5.08 0)"));
        assert!(file.contains("custom") && file.contains("gr_poly"));
        assert_eq!(file.matches("\"F.SilkS\"").count(), 3, "the copper line is left out:\n{file}");
        let model = &footprint.models[0];
        assert_eq!((model.offset, model.rotate), ([2.54, 0.0, 0.0], [0.0, 0.0, 270.0]));
    }

    #[test]
    fn units_are_drawn_each_on_its_own() {
        let mut part: Value = serde_json::from_str(&answer()).unwrap();
        let unit = part["result"]["dataStr"].clone();
        let mut other = unit.clone();
        let text = other.to_string().replace("~1~end", "~5~end").replace("VIN", "VIN2");
        other = serde_json::from_str(&text).unwrap();
        part["result"]["subparts"] = serde_json::json!([{ "dataStr": unit }, { "dataStr": other }]);
        let drawn = drawings(&part.to_string(), 1).unwrap();
        assert!(drawn.symbol.contains("ACME_7_3_1_1") && drawn.symbol.contains("ACME_7_3_2_1"));
        let found = installed::symbol_in("EasyEDA", "ACME_7_3", &drawn.symbol).unwrap();
        assert!(found.symbol.pins.iter().any(|pin| pin.name == "VIN2"));
    }

    #[test]
    fn an_answer_without_drawings_is_refused() {
        for text in ["<html>", "{}", r#"{"success":false,"result":null}"#, r#"{"result":{"dataStr":{},"packageDetail":{"dataStr":{}}}}"#] {
            assert!(drawings(text, 1).is_err(), "{text}");
        }
    }

    #[test]
    fn a_path_is_read_in_all_its_spellings() {
        assert_eq!(lines("M355,295h10"), [[[355.0, 295.0], [365.0, 295.0]]]);
        assert_eq!(lines("M 40 -0 h-10v.5"), [[[40.0, 0.0], [30.0, 0.0], [30.0, 0.5]]]);
        assert_eq!(lines("M0 0L1 0 1 1Z")[0].len(), 4);
        // Over the top: up is less in y.
        let arc = &lines("M 0 0 A 5 5 0 0 1 10 0")[0];
        assert!(arc.iter().any(|p| (p[1] + 5.0).abs() < 0.2) && arc.last() == Some(&[10.0, 0.0]), "{arc:?}");
        assert!(lines("M 1").is_empty() && lines("nonsense").is_empty());
    }
}
