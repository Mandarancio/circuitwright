//! The document model: lowering a `.ecl` DSL document into a typed schematic
//! (elec-core) and serialising a schematic back to `.ecl` text.
//!
//! One document, two projections: the DSL text is what a human edits, the
//! schematic is what every tool reads. [`lower`] turns a parsed AST into a
//! [`Schematic`] whose wires and pins form real nets (resolved by
//! elec-netlist); [`serialize`] writes a schematic back out as DSL, so the
//! two never drift apart once saved.

mod arrange;
mod elaborate;
pub mod lower;
mod models;
pub mod serialize;
mod symbol;
pub mod tests;

pub use elaborate::{kind_pins, kinds, pin_called};
pub use lower::{LowerError, Lowered, Routing, lower, lower_unrouted};
pub use serialize::serialize;
pub use tests::{Outcome, TestResult, all_passed};

/// The symbols the DSL has by itself, parsed once. A design adds those of
/// its own parts: see [`Lowered::library`].
fn library() -> &'static [elec_kicad::sch::LibSymbol] {
    static LIBRARY: std::sync::OnceLock<Vec<elec_kicad::sch::LibSymbol>> =
        std::sync::OnceLock::new();
    LIBRARY.get_or_init(|| {
        let mut symbols = elec_kicad::seed_symbols::prefixed_symbols();
        // That one has its pins on top of each other.
        for symbol in symbols.iter_mut().filter(|s| s.lib_id == "elec-seed:R_Pack04") {
            *symbol = symbol::resistor_pack(&symbol.lib_id);
        }
        symbols
    })
}
