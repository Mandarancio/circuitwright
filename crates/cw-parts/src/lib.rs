//! The parts there are to choose from: the libraries on this computer as one
//! catalogue, new parts from standard packages, and parts from elsewhere.
//!
//! What a library folder holds and how one symbol is read is in
//! [`cw_kicad::installed`]; this is what a person looks for among them.

pub mod catalogue;
pub mod draft;
pub mod easyeda;
pub mod import;
pub mod online;
pub mod sites;
pub mod web;

pub use catalogue::{Catalogue, Entry, Filter, Sort};
pub use draft::Draft;

/// Held by a test while its project is the open one.
#[cfg(test)]
static OPEN_PROJECT: std::sync::Mutex<()> = std::sync::Mutex::new(());
