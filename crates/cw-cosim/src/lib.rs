//! The real firmware on the circuit, before the board is made.
//!
//! An [`Engine`] runs the program of one chip. [`Circuit`] says what the nets
//! make of the levels that its pins have, and [`Cosim`] keeps the time of
//! both: it lets a chip run until its pins change, works out the nets around
//! them, and gives the chips their inputs.

pub mod analog;
pub mod avr;
mod circuit;
mod cosim;
pub mod debug;
pub mod design;
mod engine;
pub mod esp;
pub mod gdb;
mod image;
pub mod model;
mod remote;
mod rp;
mod script;
mod serial;
pub mod stm32;
mod talk;
mod usb;
mod wires;
pub mod worker;

pub use analog::{Marked, Probe};
pub use circuit::{Circuit, Lamp, Micro, Site};
pub use design::Design;
pub use cosim::{Cosim, Program, Runs, Said, Trace, Trouble, TroubleKind};
pub use engine::{Condition, Engine, Pins, SECOND, Time, engine_for, seconds, time};
pub use image::{Family, Image};
pub use model::Model;

/// Where an input of a chip is low and where it is high, by its supply.
pub use cosim::{HIGH, LOW};
