//! The symbol bodies a freshly created project embeds.
//!
//! A new `.kicad_sch` starts with an empty `lib_symbols` block, so a placed
//! symbol has nothing to draw from and the canvas falls back to a rectangle
//! for every part. These are the bodies of the symbols a schematic is most
//! likely to place — the two-pin passives, a handful of connectors and the
//! power flags — in the same `.kicad_sym` dialect KiCad's own libraries use.
//! They are embedded verbatim so a seeded project can later be edited in
//! KiCad itself: the text parses with [`crate::library_symbol::parse`].
//!
//! They are KiCad's own symbols, taken from its libraries by
//! `examples/seed.rs`; do not edit the file by hand. Those libraries are by
//! the KiCad library team, under CC-BY-SA 4.0 with an exception for the
//! designs that use them (<https://www.kicad.org/libraries/license/>). Only
//! the pins of `Q_NPN`, which KiCad gives letters, are numbered here.

use crate::sch::SchematicFile;

/// The lib_id prefix of the seeded symbols (`elec-seed:R`).
pub const SEED_LIB_ID: &str = "elec-seed";

/// The symbols of the embedded library, as parsed `.kicad_sym` entries.
const LIBRARY: &str = include_str!("seed_symbols.kicad_sym");

/// Embeds the seeded symbols into `schematic`, so a placed part of a seeded
/// name draws its body instead of an empty box. Symbols the schematic
/// already carries are left untouched; the list is sorted by lib_id.
pub fn embed_into(schematic: &mut SchematicFile) {
    for mut symbol in symbols() {
        symbol.lib_id = format!("{SEED_LIB_ID}:{}", symbol.lib_id);
        if !schematic
            .lib_symbols
            .iter()
            .any(|lib| lib.lib_id == symbol.lib_id)
        {
            schematic.lib_symbols.push(symbol);
        }
    }
    schematic
        .lib_symbols
        .sort_by(|a, b| a.lib_id.cmp(&b.lib_id));
}

/// The embedded symbols, parsed, without the [`SEED_LIB_ID`] prefix.
pub fn symbols() -> Vec<crate::sch::LibSymbol> {
    let entries = crate::sexpr::parse(LIBRARY).expect("the seeded library parses");
    entries
        .iter()
        .find(|entry| crate::sch::head(entry) == Some("kicad_symbol_lib"))
        .map(crate::sch::items)
        .into_iter()
        .flatten()
        .filter(|entry| crate::sch::head(entry) == Some("symbol"))
        .filter_map(|entry| crate::library_symbol::parse(crate::sch::items(entry)))
        .collect()
}

/// The embedded symbols, parsed, with the [`SEED_LIB_ID`] prefix on every
/// lib_id — the form placed symbols carry (`elec-seed:R`), so a lookup by
/// `lib_id` finds them.
pub fn prefixed_symbols() -> Vec<crate::sch::LibSymbol> {
    let mut symbols = symbols();
    for symbol in &mut symbols {
        symbol.lib_id = format!("{SEED_LIB_ID}:{}", symbol.lib_id);
    }
    symbols
}

#[cfg(test)]
mod prefixed_tests {
    use super::*;

    #[test]
    fn prefixed_symbols_carry_the_seed_prefix() {
        let symbols = prefixed_symbols();
        for symbol in &symbols {
            assert!(symbol.lib_id.starts_with("elec-seed:"), "{}", symbol.lib_id);
        }
        assert!(symbols.iter().any(|s| s.lib_id == "elec-seed:R"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_seeded_library_parses_into_common_devices() {
        let symbols = symbols();
        let ids: Vec<&str> = symbols.iter().map(|s| s.lib_id.as_str()).collect();
        for id in ["R", "C", "L", "D", "LED", "GND", "VCC", "PWR_FLAG"] {
            assert!(ids.contains(&id), "{id} is missing from the seeded library");
        }
    }

    /// Told by numbers, so that one can turn to the code for them.
    #[test]
    fn the_pins_are_where_kicad_has_them_and_have_numbers() {
        let pins = |id: &str| {
            let symbol = symbols().into_iter().find(|s| s.lib_id == id).unwrap();
            let mut pins: Vec<_> = symbol
                .pins
                .iter()
                .map(|p| (p.number.clone(), p.at.position.x.0, p.at.position.y.0))
                .collect();
            pins.sort_by(|a, b| a.0.cmp(&b.0));
            pins
        };
        assert_eq!(pins("R"), [("1".into(), 0.0, 3.81), ("2".into(), 0.0, -3.81)]);
        assert_eq!(pins("D"), [("1".into(), -3.81, 0.0), ("2".into(), 3.81, 0.0)]);
        let transistor = [("1".into(), 2.54, 5.08), ("2".into(), -5.08, 0.0), ("3".into(), 2.54, -5.08)];
        assert_eq!(pins("Q_NPN"), transistor);
    }

    #[test]
    fn embed_into_leaves_existing_symbols_and_sorts() {
        let mut file = SchematicFile {
            document: cw_core::schematic::Schematic::new("test"),
            lib_symbols: Vec::new(),
            power_references: Vec::new(),
        };
        embed_into(&mut file);
        assert!(!file.lib_symbols.is_empty());
        for symbol in &file.lib_symbols {
            assert!(symbol.lib_id.starts_with("elec-seed:"));
        }
        let ids: Vec<&str> = file.lib_symbols.iter().map(|s| s.lib_id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
        let len = file.lib_symbols.len();
        embed_into(&mut file);
        assert_eq!(len, file.lib_symbols.len(), "embedding twice adds nothing");
    }
}
