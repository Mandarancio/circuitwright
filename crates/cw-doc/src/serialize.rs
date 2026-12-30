//! Serialisation: a typed [`Schematic`] back to `.ecl` DSL text.
//!
//! The inverse of [`crate::lower`], and the reason the two projections of
//! one document never drift: every symbol becomes a part assignment with
//! its fields, power symbols become `VCC = 5V` lines, and every net becomes a
//! `--` chain of the supplies and the pins on it.
//! Layout is not preserved — the DSL is positional, so a serialised
//! document re-lowers to the same auto layout, not the original pixels.

use std::collections::HashMap;

use cw_core::schematic::{Item, Label, LabelKind, Schematic, SymbolInstance};

use cw_kicad::sch::LibSymbol;

/// Serialise `schematic` as `.ecl` DSL text. `library` has its symbols:
/// those the language does not know are written out as `part` blocks.
pub fn serialize(schematic: &Schematic, library: &[LibSymbol]) -> String {
    let mut out = String::new();

    let mut written: Vec<&str> = Vec::new();
    for symbol in symbols(schematic) {
        let id = symbol.lib_id.as_str();
        if written.contains(&id) || known(id).is_some() {
            continue;
        }
        written.push(id);
        if let Some(lib) = library.iter().find(|lib| lib.lib_id == id && lib.power.is_none()) {
            out.push_str(&part_block(lib));
        }
    }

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

    // What each net joins, however it is drawn: `net <name> { <pins> }` for
    // each of its names, and a chain of its supplies and its pins.
    let supplies: Vec<String> = symbols(schematic)
        .filter(|symbol| symbol.lib_id.contains("power:"))
        .filter_map(|symbol| prop(symbol, "Value"))
        .collect();
    let netlist = cw_netlist::resolve(schematic, library);
    let mut names: Vec<Vec<(String, bool)>> = vec![Vec::new(); netlist.nets.len()];
    for label in labels(schematic) {
        let Some(net) = netlist.nets.iter().position(|net| net.items.contains(&label.uuid)) else {
            continue;
        };
        let supply = label.kind == LabelKind::Power && supplies.contains(&label.text);
        let name = (word(&label.text), supply);
        if !names[net].contains(&name) {
            names[net].push(name);
        }
    }
    let references: HashMap<uuid::Uuid, String> = symbols(schematic)
        .filter_map(|symbol| Some((symbol.uuid, word(&prop(symbol, "Reference")?))))
        .collect();
    let mut chains = String::new();
    for (net, names) in netlist.nets.iter().zip(names) {
        let pins: Vec<String> = net
            .pins
            .iter()
            .filter_map(|pin| Some(format!("{}.{}", references.get(&pin.symbol)?, pin.number)))
            .collect();
        if pins.is_empty() {
            continue;
        }
        for (name, _) in names.iter().filter(|name| !name.1) {
            out.push_str(&format!("net {name} {{ {} }}\n", pins.join("  ")));
        }
        let fed = names.into_iter().filter(|name| name.1).map(|name| name.0);
        let chain: Vec<String> = fed.chain(pins).collect();
        if chain.len() > 1 {
            chains += &format!("{}\n", chain.join(" -- "));
        }
    }
    out.push_str(&chains);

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
    match cw_lang::units::parse_value(text, cw_lang::Span::new(0, 0)) {
        Some(_) => text.to_string(),
        None => format!("\"{}\"", text.replace('"', "'")),
    }
}

/// What the language calls the parts of a symbol it knows by itself.
fn known(lib_id: &str) -> Option<String> {
    let id = lib_id.rsplit(':').next()?;
    if ["GND", "PWR_FLAG"].contains(&id) {
        return Some(id.to_string());
    }
    if lib_id.starts_with("elec-part:") {
        return None;
    }
    // KiCad's own are written by name where they are at hand.
    if !lib_id.starts_with("elec-seed:")
        && crate::elaborate::kind_of(id).is_none()
        && cw_kicad::installed::symbol(lib_id).is_ok()
    {
        return Some(format!("\"{lib_id}\""));
    }
    let pins = id.strip_prefix("Conn_01x").and_then(|pins| pins.parse::<usize>().ok());
    match pins {
        Some(pins) if pins != 2 => Some(format!("connector {pins}")),
        _ => crate::elaborate::kind_of(id).map(str::to_string),
    }
}

/// The definition of a part drawn as `lib`: `part ne555 { … }`.
fn part_block(lib: &LibSymbol) -> String {
    let id = lib.lib_id.rsplit(':').next().unwrap_or(&lib.lib_id);
    let mut block = format!("part {} {{\n", word(id));
    // By where a pin's line leads: into the body.
    for (side, rotation) in [("left", 0), ("right", 180), ("top", 270), ("bottom", 90)] {
        let there = |pin: &&cw_kicad::sch::LibPin| {
            (pin.at.rotation.0.round() as i64).rem_euclid(360) == rotation
        };
        let pins = lib.pins.iter().filter(there).map(|pin| match pin.name.as_str() {
            "" | "~" => pin.number.clone(),
            name if word(name) == name => format!("{} {name}", pin.number),
            name => format!("{} \"{}\"", pin.number, name.replace('"', "'")),
        });
        let pins: Vec<String> = pins.collect();
        if !pins.is_empty() {
            block.push_str(&format!("    {side} {}\n", pins.join(", ")));
        }
    }
    block + "}\n"
}

/// One part assignment line: `R1 = resistor 10k pkg="R_0402"`.
fn part_line(symbol: &SymbolInstance) -> String {
    let reference = prop(symbol, "Reference").unwrap_or_default();
    let id = symbol.lib_id.rsplit(':').next().unwrap_or("R");
    let kind = known(&symbol.lib_id).unwrap_or_else(|| word(id));
    let mut line = format!("{} = {kind}", word(&reference));
    if let Some(value) = prop(symbol, "Value").filter(|value| {
        // The name of a library symbol is its value.
        let named = kind.trim_matches('"').split_once(':').map_or("", |kind| kind.1);
        !value.is_empty() && *value != kind && *value != named
    }) {
        line.push_str(&format!(" {}", quoted(&value)));
    }
    for property in symbol
        .properties
        .iter()
        .filter(|p| (!p.hidden || ["Footprint", "Sim.Name"].contains(&p.name.as_str())) && !p.value.is_empty())
    {
        let name = match property.name.as_str() {
            "Reference" | "Value" => continue,
            "Footprint" => "pkg",
            "Sim.Name" => "model",
            name => name,
        };
        line.push_str(&format!(" {}={}", word(name), quoted(&property.value)));
    }
    if symbol.dnp {
        line.push_str(" fitted=no");
    }
    line.push('\n');
    line
}

/// Every label in the schematic, in document order.
fn labels(schematic: &Schematic) -> impl Iterator<Item = &Label> {
    schematic.items.iter().filter_map(|item| match item {
        Item::Label(label) => Some(label),
        _ => None,
    })
}

/// The value of a symbol property by name.
fn prop(symbol: &SymbolInstance, name: &str) -> Option<String> {
    symbol
        .properties
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.value.clone())
}