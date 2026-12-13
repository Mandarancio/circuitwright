//! The simulation pipeline: SPICE netlists from the netlist IR, the ngspice
//! batch runner, and the raw-file parser that feeds the plot pane.
//!
//! Pipeline: [`spice::emit`] turns a resolved [`elec_netlist::Netlist`] plus
//! the project's `simulate` analyses into ngspice input; [`ngspice::run`]
//! executes `ngspice -b` over it; [`raw`] parses the resulting `.raw` into
//! typed [`Series`]es the app plots.

pub mod ngspice;
pub mod raw;
pub mod series;
pub mod spice;

pub use series::Series;
pub use spice::{AnalysisSpec, emit, emit_analyses, OPTIONS};