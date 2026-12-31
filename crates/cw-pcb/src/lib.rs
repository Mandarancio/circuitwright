//! The board model: nets, pads, tracks, vias, zones, and the geometry and
//! DRC the PCB view and the export path build on.
//!
//! The board is the KiCad interchange contract in one direction (`.kicad_pcb`
//! → [`Board`] via [`load`]) and the app's view model in the other (the PCB
//! viewport and the thermal overlay render a `Board`). Nothing here knows
//! about egui; geometry is plain millimetres.

pub mod board;
pub mod copper;
pub mod drc;
pub mod format;
mod geometry;
pub mod library;
pub mod load;
pub mod memory;
pub mod outline;
pub mod plane;
pub mod ratsnest;
pub mod route;
pub mod impedance;
pub mod stackup;
pub mod stand_in;
pub mod write;

pub use board::{
    Board, Finish, Footprint, Area, Keepout, Label, Layer, MOST_INNER, Model, Net, Pad, PadShape, Segment, Text, Via, Zone, rotated,
};
pub use format::{FORMATS, Format};
pub use drc::{DrcCheck, Obstacle, Violation, least_gap, nearest, run_drc};
pub use load::load;
pub use impedance::Line;
pub use stackup::{STACKUPS, Sheet, Stackup};
pub use memory::{Kept, Memory, reroute};
pub use outline::{area, body, bounds, edge, outside, overlap};
pub use plane::{pour, pour_all};
pub use ratsnest::{Rat, ratsnest};
pub use route::{EDGE, Match, Near, Order, Pair, Plan, Routed, Rules, Wider, autoroute, extent, route};
pub use write::{PCB_VERSION, write_board, write_board_outlined};