//! Serialisation: a typed [`Schematic`] back to `.ecl` DSL text.
//!
//! The inverse of [`crate::lower`], and the reason the two projections of
//! one document never drift: every symbol becomes a part assignment with
//! its fields, power symbols become `rail(...)`/`gnd()` assignments, and
//! every wire becomes a `--` chain between the pins and rails it joins.
//! Layout is not preserved — the DSL is positional, so a serialised
//! document re-lowers to the same auto layout, not the original pixels.

use elec_core::geometry::Point;
use elec_core::schematic::{Item, Label, LabelKind, Schematic, SymbolInstance};

use crate::library;

/// Serialise `schematic` as `.ecl` DSL text.
pub fn serialize(schematic: &Schematic) -> String {
    let mut out = String::new();

    // Rails first: power symbols become rail()/gnd() assignments.
    for symbol in symbols(schematic) {
        if symbol.lib_id.ends_with(":GND") {
            out.push_str("GND = gnd()\n");
        } else if symbol.lib_id.ends_with(":PWR_FLAG") {
            let name = prop(symbol, "Value").unwrap_or_else(|| "VCC".to_string());
            match prop(symbol, "Voltage") {
                Some(volts) => out.push_str(&format!("{name} = rail(\"{name}\", {volts}V)\n")),
                None => out.push_str(&format!("{name} = rail(\"{name}\")\n")),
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

    // Net declarations: Global labels become `net <name> { <pins> }`.
    // A label at a pin position names that net; emit even with one pin.
    let mut seen_nets: Vec<(String, f64, f64)> = Vec::new();
    for label in labels(schematic) {
        if !matches!(label.kind, LabelKind::Global) {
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
                    pins.push(format!("{reference}.pin{number}"));
                }
            }
        }
        if !pins.is_empty() {
            out.push_str(&format!("net {} {{ {} }}\n", label.text, pins.join("  ")));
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
            if let Some(name) = name_at(schematic, *point) {
                if name.contains(".pin") {
                    pin_count += 1;
                }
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

/// One part assignment line: `R1 = res "10k" ref=R1 pkg=R_0402`.
fn part_line(symbol: &SymbolInstance) -> String {
    let reference = prop(symbol, "Reference").unwrap_or_default();
    let value = prop(symbol, "Value").unwrap_or_default();
    let kind = symbol
        .lib_id
        .rsplit(':')
        .next()
        .unwrap_or("R")
        .to_lowercase();
    let mut line = format!("{reference} = {kind} \"{value}\"");
    if let Some(fp) = prop(symbol, "Footprint") {
        line.push_str(&format!(" pkg={fp}"));
    }
    line.push('\n');
    line
}

/// The DSL name at `point`: a pin (`R1.pin1`) or a rail/net label's text.
/// Pins are checked first — a label at a pin position is a net label on
/// that pin, but the pin is the more specific name for a chain term.
fn name_at(schematic: &Schematic, point: Point) -> Option<String> {
    // Pins first: `R1.pin1`, `R1.pin2`.
    for symbol in symbols(schematic) {
        let Some(reference) = prop(symbol, "Reference") else { continue };
        for (number, at) in pins(symbol) {
            if at.x.0 == point.x.0 && at.y.0 == point.y.0 {
                return Some(format!("{reference}.pin{number}"));
            }
        }
    }
    // Then labels: a rail or net label names the point.
    for label in labels(schematic) {
        if label.at.x.0 == point.x.0 && label.at.y.0 == point.y.0 {
            return Some(label.text.clone());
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