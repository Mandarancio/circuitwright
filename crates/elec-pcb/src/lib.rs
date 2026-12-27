//! The board model: nets, pads, tracks, vias, zones, and the geometry and
//! DRC the PCB view and the export path build on.
//!
//! The board is the KiCad interchange contract in one direction (`.kicad_pcb`
//! → [`Board`] via [`load`]) and the app's view model in the other (the PCB
//! viewport and the thermal overlay render a `Board`). Nothing here knows
//! about egui; geometry is plain millimetres.

pub mod board;
pub mod drc;
pub mod library;
pub mod load;
pub mod ratsnest;
mod route;
pub mod write;

pub use board::{
    Board, Footprint, Layer, Net, Pad, PadShape, Segment, Via, Zone, ZoneLayer,
};
pub use drc::{DrcCheck, Violation, run_drc};
pub use load::load;
pub use ratsnest::{Rat, ratsnest};
pub use route::route;
pub use write::{PCB_VERSION, write_board, write_board_outlined};