//! The document model: lowering a `.ecl` DSL document into a typed schematic
//! (cw-core) and serialising a schematic back to `.ecl` text.
//!
//! One document, two projections: the DSL text is what a human edits, the
//! schematic is what every tool reads. [`lower`] turns a parsed AST into a
//! [`Schematic`] whose wires and pins form real nets (resolved by
//! cw-netlist); [`serialize`] writes a schematic back out as DSL, so the
//! two never drift apart once saved.

mod arrange;
pub mod block;
mod dru;
mod elaborate;
pub mod impedance;
pub mod learn;
pub mod lint;
pub mod rules;
pub mod lower;
pub mod meaning;
mod models;
mod package;
pub mod layout;
pub mod section;
pub mod serialize;
pub mod stackups;
mod symbol;
pub mod tests;
mod track;

pub use elaborate::{enters_by, kind_pins, kinds, pin_called, symbol_pins};
pub use block::{Block, Shift, Spot};
pub use impedance::Impedance;
pub use lint::{lint, silenced};
pub use rules::Rules;
pub mod fpga;
pub use fpga::Fpga;
pub use lower::{Firmware, lower_project, LowerError, Lowered, Routing, lower, lower_unrouted};
pub use meaning::{Meanings, Thing};
pub use track::Hand;
pub use package::{footprint as full_package, short as short_package};
pub use layout::{Put, Way};
pub use symbol::GRID;
pub use section::{Section, Sheet, Subsheet, draw_section};
pub use serialize::serialize;
pub use tests::{Outcome, TestResult, all_passed};

/// The symbols the DSL has by itself, parsed once. A design adds those of
/// its own parts: see [`Lowered::library`].
fn library() -> &'static [cw_kicad::sch::LibSymbol] {
    static LIBRARY: std::sync::OnceLock<Vec<cw_kicad::sch::LibSymbol>> =
        std::sync::OnceLock::new();
    LIBRARY.get_or_init(|| {
        let mut symbols = cw_kicad::seed_symbols::prefixed_symbols();
        // A connector of two pins looks like one of any other number.
        for symbol in symbols.iter_mut().filter(|s| s.lib_id == "elec-seed:Conn_01x02") {
            *symbol = symbol::connector(&symbol.lib_id, 2);
        }
        symbols
    })
}
