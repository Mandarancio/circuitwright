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
pub mod serialize;
pub mod tests;

pub use lower::{LowerError, Lowered, lower};
pub use serialize::serialize;
pub use tests::{Outcome, TestResult, all_passed};

/// The symbols the DSL places, parsed once.
fn library() -> &'static [elec_kicad::sch::LibSymbol] {
    static LIBRARY: std::sync::OnceLock<Vec<elec_kicad::sch::LibSymbol>> =
        std::sync::OnceLock::new();
    LIBRARY.get_or_init(elec_kicad::seed_symbols::prefixed_symbols)
}
