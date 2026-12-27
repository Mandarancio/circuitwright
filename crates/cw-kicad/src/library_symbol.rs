//! Turning `.kicad_sym` library entries into the `lib_symbols` a schematic
//! embeds.
//!
//! A new schematic created by [`crate::project::init`] starts with an empty
//! `lib_symbols` block, so a placed symbol has nothing to draw from: the
//! canvas falls back to a rectangle for every symbol. This module parses
//! entries of KiCad's own libraries — the `Device`, `power` and `Connector`
//! symbols shipped with kicad-cli — into [`LibSymbol`]s, so a fresh project
//! can embed the bodies of the parts a schematic is most likely to place.
//!
//! The parse is deliberately minimal: it reads the fields the schematic
//! reader itself understands (the graphics and pins of each unit, the power
//! flag, the pin-name visibility), and keeps the rest of the entry — the
//! properties, the pin numbers, the unit names — out of the model, because
//! the embedded `lib_symbols` of a schematic carries no such fields.

use cw_core::geometry::{Degrees, Millimetres, Placement, Point};

use crate::sch::{
    Fill, Graphic, LibPin, LibSymbol, PinType, PowerScope, Shape, head, items, pub_number, text,
};
use crate::sexpr::Sexp;

/// How far a pin's name is from the end of the pin when a file does not say:
/// 20 mil.
const PIN_NAME_OFFSET: f64 = 0.508;

/// Parses the entry `(symbol "<lib_id>" ...)` of a `.kicad_sym` file into a
/// [`LibSymbol`].
///
/// `name` is the symbol's own name, as the entry's first string; the entry
/// must be a top-level `(symbol ...)`, not a unit sub-symbol. Graphics and
/// pins of sub-symbols named `NAME_<unit>_<style>` are gathered into their
/// unit and style; graphics and pins of the entry itself are shared.
pub fn parse(entry: &[Sexp]) -> Option<LibSymbol> {
    let lib_id = text(entry, 1).ok()?.to_owned();
    let name = lib_id.rsplit(':').next().unwrap_or(&lib_id).to_owned();
    let power = entry
        .iter()
        .find(|node| head(node) == Some("power"))
        .map(|node| {
            let flag = items(node);
            match text(flag, 1) {
                Ok("local") => PowerScope::Local,
                _ => PowerScope::Global,
            }
        });
    let mut graphics = Vec::new();
    let mut pins = Vec::new();
    collect(entry, 0, 0, &name, &mut graphics, &mut pins);
    let pin_numbers = hidden_flag(entry, "pin_numbers");
    let pin_names = hidden_flag(entry, "pin_names");
    let pin_name_offset = entry
        .iter()
        .find(|node| head(node) == Some("pin_names"))
        .map(|node| {
            let names = items(node);
            names
                .iter()
                .find(|node| head(node) == Some("offset"))
                .map(|node| pub_number(items(node), 1).unwrap_or(0.0))
                .unwrap_or(PIN_NAME_OFFSET)
        })
        .unwrap_or(PIN_NAME_OFFSET);
    Some(LibSymbol {
        lib_id,
        power,
        graphics,
        pins,
        pin_numbers: !pin_numbers,
        pin_names: !pin_names,
        pin_name_offset: Millimetres(pin_name_offset),
    })
}

/// Collects the graphics and pins of `node` and of its `NAME_<unit>_<style>`
/// sub-symbols, tagging each with the unit and style it was found in.
fn collect(
    node: &[Sexp],
    unit: u32,
    style: u32,
    name: &str,
    graphics: &mut Vec<Graphic>,
    pins: &mut Vec<LibPin>,
) {
    for child in node {
        match head(child) {
            Some("pin") => {
                if let Some(pin) = parse_pin(items(child), unit, style) {
                    pins.push(pin);
                }
            }
            Some("symbol") => {
                let sub = items(child);
                let sub_name = text(sub, 1).unwrap_or(name);
                let (sub_unit, sub_style) = unit_style(sub_name, name);
                collect(sub, sub_unit, sub_style, name, graphics, pins);
            }
            Some("rectangle" | "polyline" | "circle" | "arc" | "bezier") => {
                if let Some(graphic) = parse_graphic(child, unit, style) {
                    graphics.push(graphic);
                }
            }
            _ => {}
        }
    }
}

/// The `(unit, style)` pair of a sub-symbol name. `NAME_0_1` is unit 0,
/// style 1; `NAME_1_1` is unit 1, style 1. A name that is not of that form
/// keeps the parent's unit and style.
fn unit_style(sub_name: &str, name: &str) -> (u32, u32) {
    let Some(suffix) = sub_name.strip_prefix(&format!("{name}_")) else {
        return (0, 0);
    };
    let mut parts = suffix.split('_');
    let (unit, style) = (parts.next(), parts.next());
    (
        unit.and_then(|v| v.parse().ok()).unwrap_or(0),
        style.and_then(|v| v.parse().ok()).unwrap_or(0),
    )
}

/// Parses one `(pin <type> <shape> (at x y rot) (length l) (name n) (number n))` of a library symbol.
fn parse_pin(node: &[Sexp], unit: u32, style: u32) -> Option<LibPin> {
    let pin_type = PinType::parse(crate::sch::text(node, 1).ok()?)?;
    let at = node.iter().find(|node| head(node) == Some("at")).map(items);
    let (x, y, rotation) = match at {
        Some(at) => (
            pub_number(at, 1).unwrap_or(0.0),
            pub_number(at, 2).unwrap_or(0.0),
            pub_number(at, 3).unwrap_or(0.0),
        ),
        None => (0.0, 0.0, 0.0),
    };
    let length = node
        .iter()
        .find(|node| head(node) == Some("length"))
        .map(|node| pub_number(items(node), 1).unwrap_or(0.0))
        .unwrap_or(0.0);
    let name = node
        .iter()
        .find(|node| head(node) == Some("name"))
        .map(|node| text(items(node), 1).unwrap_or(""))
        .unwrap_or("");
    let number = node
        .iter()
        .find(|node| head(node) == Some("number"))
        .map(|node| text(items(node), 1).unwrap_or(""))
        .unwrap_or("");
    Some(LibPin {
        number: number.to_owned(),
        name: name.to_owned(),
        pin_type,
        at: Placement {
            position: Point {
                x: Millimetres(x),
                y: Millimetres(y),
            },
            rotation: Degrees(rotation),
            mirror: None,
        },
        length: Millimetres(length),
        unit,
        body_style: style,
    })
}

/// Parses one graphic node of a library symbol.
fn parse_graphic(node: &Sexp, unit: u32, style: u32) -> Option<Graphic> {
    let list = items(node);
    let kind = head(node)?;
    let shape = match kind {
        "rectangle" => Shape::Rectangle {
            start: point_of(list, "start")?,
            end: point_of(list, "end")?,
        },
        "polyline" => Shape::Polyline(points_of(list)?),
        "circle" => Shape::Circle {
            centre: point_of(list, "center")?,
            radius: Millimetres(radius_of(list)?),
        },
        "arc" => Shape::Arc {
            start: point_of(list, "start")?,
            mid: point_of(list, "mid")?,
            end: point_of(list, "end")?,
        },
        "bezier" => {
            let points = points_of(list)?;
            if points.len() < 4 {
                return None;
            }
            Shape::Bezier {
                start: points[0],
                control_a: points[1],
                control_b: points[2],
                end: points[3],
            }
        }
        _ => return None,
    };
    let fill = list
        .iter()
        .find(|node| head(node) == Some("fill"))
        .map(|node| {
            let fill = items(node);
            match text(fill, 1) {
                Ok("outline") => Fill::Outline,
                Ok("background") | Ok("color") => Fill::Background,
                _ => Fill::None,
            }
        })
        .unwrap_or(Fill::None);
    Some(Graphic {
        shape,
        fill,
        unit,
        body_style: style,
    })
}

/// The `(start x y)`-style point child of a graphic.
fn point_of(list: &[Sexp], name: &str) -> Option<Point> {
    let node = list.iter().find(|node| head(node) == Some(name))?;
    let values = items(node);
    Some(Point {
        x: Millimetres(pub_number(values, 1).ok()?),
        y: Millimetres(pub_number(values, 2).ok()?),
    })
}

/// The `(pts (xy x y) ...)` points of a polyline or bezier.
fn points_of(list: &[Sexp]) -> Option<Vec<Point>> {
    let pts = list.iter().find(|node| head(node) == Some("pts"))?;
    let mut points = Vec::new();
    for xy in items(pts) {
        if head(xy) == Some("xy") {
            let values = items(xy);
            points.push(Point {
                x: Millimetres(pub_number(values, 1).ok()?),
                y: Millimetres(pub_number(values, 2).ok()?),
            });
        }
    }
    Some(points)
}

/// The `(radius r)` of a circle.
fn radius_of(list: &[Sexp]) -> Option<f64> {
    let node = list.iter().find(|node| head(node) == Some("radius"))?;
    pub_number(items(node), 1).ok()
}

/// The value of an optional `(name yes|no)` child; `false` when absent.
fn hidden_flag(node: &[Sexp], name: &str) -> bool {
    node.iter()
        .find(|node| head(node) == Some(name))
        .is_some_and(|flag| {
            let flag = items(flag);
            // `(pin_numbers hide)` up to KiCad 8, `(hide yes)` within since.
            (1..flag.len()).any(|index| {
                matches!(text(flag, index), Ok("yes" | "hide"))
                    || (head(&flag[index]) == Some("hide")
                        && text(items(&flag[index]), 1) == Ok("yes"))
            })
        })
}

#[cfg(test)]
mod hidden_tests {
    #[test]
    fn hidden_pin_texts_are_recognised_in_every_form() {
        for (form, shown) in [
            ("(pin_names hide)", false),
            ("(pin_names (hide yes))", false),
            ("(pin_names (offset 0) hide)", false),
            ("(pin_names (offset 0) (hide yes))", false),
            ("(pin_names (offset 0) (hide no))", true),
            ("(pin_names (offset 0))", true),
        ] {
            let parsed = crate::sexpr::parse(&format!("(symbol \"R\" {form})")).unwrap();
            let symbol = super::parse(crate::sch::items(&parsed[0])).unwrap();
            assert_eq!(symbol.pin_names, shown, "{form}");
            let offset = if form.contains("offset 0") { 0.0 } else { 0.508 };
            assert_eq!(symbol.pin_name_offset.0, offset, "{form}");
        }
    }
}
