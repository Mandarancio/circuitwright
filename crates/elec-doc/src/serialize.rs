//! Serialisation: a typed [`Schematic`] back to `.ecl` DSL text.
//!
//! The inverse of [`crate::lower`], and the reason the two projections of
//! one document never drift: every symbol becomes a part assignment with
//! its fields, power symbols become `VCC = 5V` lines, and every wire becomes a `--` chain between the pins and rails it joins.
//! Layout is not preserved — the DSL is positional, so a serialised
//! document re-lowers to the same auto layout, not the original pixels.

use elec_core::geometry::Point;
use elec_core::schematic::{Item, Label, LabelKind, Schematic, SymbolInstance};

use crate::library;

/// Serialise `schematic` as `.ecl` DSL text.
pub fn serialize(schematic: &Schematic) -> String {
    let mut out = String::new();

    // Rails first; ground needs no line of its own.
    for symbol in symbols(schematic) {
        if symbol.lib_id.ends_with(":PWR_FLAG") {
            let name = prop(symbol, "Value").unwrap_or_else(|| "VCC".to_string());
            match prop(symbol, "Voltage") {
                Some(volts) if word(&name) == name => out.push_str(&format!("{name} = {volts}V\n")),
                Some(volts) => {
                    out.push_str(&format!("{} = rail(\"{name}\", {volts}V)\n", word(&name)))
                }
                None => out.push_str(&format!("{} = rail(\"{name}\")\n", word(&name))),
            }
        }
    }

    // Parts: every non-power symbol, in document order.
    for symbol in symbols(schematic) {
        if symbol.lib_id.ends_with(":GND") || symbol.lib_id.ends_with(":PWR_FLAG") {
            continue;
        }
        out.push_str(&part_line(symbol));
    }

    // Net declarations: net labels become `net <name> { <pins> }`.
    // A label at a pin position names that net; emit even with one pin.
    let mut seen_nets: Vec<(String, f64, f64)> = Vec::new();
    for label in labels(schematic) {
        if !matches!(label.kind, LabelKind::Global | LabelKind::Local) {
            continue;
        }
        let key = (label.text.clone(), label.at.x.0, label.at.y.0);
        if seen_nets.contains(&key) {
            continue;
        }
        seen_nets.push(key);
        // Find pins at this label's position.
        let mut pins: Vec<String> = Vec::new();
        for symbol in symbols(schematic) {
            let Some(reference) = prop(symbol, "Reference") else { continue };
            for (number, at) in self::pins(symbol) {
                if at.x.0 == label.at.x.0 && at.y.0 == label.at.y.0 {
                    pins.push(format!("{}.{number}", word(&reference)));
                }
            }
        }
        if !pins.is_empty() {
            out.push_str(&format!("net {} {{ {} }}\n", word(&label.text), pins.join("  ")));
        }
    }

    // Connections: each wire becomes a chain of the pins it joins.
    // Wires with no pin endpoint are net-declaration artifacts and are skipped.
    for item in &schematic.items {
        let Item::Wire(wire) = item else { continue };
        if wire.points.len() < 2 {
            continue;
        }
        let mut terms: Vec<String> = Vec::new();
        let mut pin_count = 0;
        for point in &wire.points {
            if let Some((name, is_pin)) = name_at(schematic, *point) {
                pin_count += usize::from(is_pin);
                terms.push(name);
            }
        }
        // Emit only wires where at least one endpoint is a pin.
        if pin_count >= 1 && terms.len() >= 2 {
            out.push_str(&terms.join(" -- "));
            out.push('\n');
        }
    }

    out
}

/// Every symbol in the schematic, in document order.
fn symbols(schematic: &Schematic) -> impl Iterator<Item = &SymbolInstance> {
    schematic.items.iter().filter_map(|item| match item {
        Item::Symbol(symbol) => Some(symbol),
        _ => None,
    })
}

/// `text` as a name of the DSL, which not every net of KiCad's is.
fn word(text: &str) -> String {
    let word: String =
        text.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).collect();
    match word.starts_with(|c: char| c.is_ascii_digit()) {
        true => format!("_{word}"),
        false => word,
    }
}

/// `text` as a value of the DSL: a quantity as it is, anything else quoted.
fn quoted(text: &str) -> String {
    match elec_lang::units::parse_value(text, elec_lang::Span::new(0, 0)) {
        Some(_) => text.to_string(),
        None => format!("\"{}\"", text.replace('"', "'")),
    }
}

/// One part assignment line: `R1 = resistor 10k pkg="R_0402"`.
fn part_line(symbol: &SymbolInstance) -> String {
    let reference = prop(symbol, "Reference").unwrap_or_default();
    let id = symbol.lib_id.rsplit(':').next().unwrap_or("R");
    let kind = crate::elaborate::kind_of(id).map_or_else(|| word(id), str::to_string);
    let mut line = format!("{} = {kind}", word(&reference));
    if let Some(value) = prop(symbol, "Value").filter(|value| !value.is_empty()) {
        line.push_str(&format!(" {}", quoted(&value)));
    }
    for property in symbol.properties.iter().filter(|p| !p.hidden && !p.value.is_empty()) {
        let name = match property.name.as_str() {
            "Reference" | "Value" => continue,
            "Footprint" => "pkg",
            name => name,
        };
        line.push_str(&format!(" {}={}", word(name), quoted(&property.value)));
    }
    line.push('\n');
    line
}

/// The DSL name at `point`, a pin (`R1.1`) or a rail/net label's text, and
/// whether it is a pin.
/// Pins are checked first — a label at a pin position is a net label on
/// that pin, but the pin is the more specific name for a chain term.
fn name_at(schematic: &Schematic, point: Point) -> Option<(String, bool)> {
    // Pins first.
    for symbol in symbols(schematic) {
        let Some(reference) = prop(symbol, "Reference") else { continue };
        for (number, at) in pins(symbol) {
            if at.x.0 == point.x.0 && at.y.0 == point.y.0 {
                return Some((format!("{}.{number}", word(&reference)), true));
            }
        }
    }
    // Then labels: a rail or net label names the point.
    for label in labels(schematic) {
        if label.at.x.0 == point.x.0 && label.at.y.0 == point.y.0 {
            return Some((word(&label.text), false));
        }
    }
    None
}

/// Every label in the schematic, in document order.
fn labels(schematic: &Schematic) -> impl Iterator<Item = &Label> {
    schematic.items.iter().filter_map(|item| match item {
        Item::Label(label) => Some(label),
        _ => None,
    })
}

/// Every pin of a symbol: its number and where it is placed.
fn pins(symbol: &SymbolInstance) -> Vec<(String, Point)> {
    let lib = library().iter().find(|lib| lib.lib_id == symbol.lib_id);
    lib.iter()
        .flat_map(|lib| &lib.pins)
        .filter_map(|pin| {
            Some((pin.number.clone(), elec_netlist::pin_at(symbol, library(), &pin.number)?))
        })
        .collect()
}

/// The value of a symbol property by name.
fn prop(symbol: &SymbolInstance, name: &str) -> Option<String> {
    symbol
        .properties
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.value.clone())
}