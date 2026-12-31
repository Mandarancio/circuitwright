//! The application's command layer: the shell behind the `circuitwright` window.
//!
//! The window is a thin layer over [`shell::Shell`], which owns the mode,
//! the palette, the help overlay, the project, the [`keymap::Keymap`] that
//! says what the keys do in each context, read from
//! `~/.config/circuitwright/keymap.toml` or vim-like by default, and the canvas:
//! the project's root sheet ([`sheet`]), drawn as a [`drawing::Drawing`]
//! through a [`viewport::Viewport`] that pans and zooms. The shell takes
//! keys as plain [`key::Key`] values and knows nothing about egui, so
//! everything it does is tested without a display. [`view`] draws the shell
//! with egui and [`render`] draws that off-screen, to a PNG.

pub mod action;
pub mod assistant;
pub mod autosave;
pub mod canvas;
pub mod desk;
pub mod drawing;
pub mod edit;
pub mod highlight;
pub mod host;
mod routing;
pub mod sim;
pub mod suggest;
pub mod tools;
pub mod key;
pub mod kicad_checks;
pub mod keymap;
pub use cw_build::settings;
pub mod parts;
pub mod pcb;
pub mod welcome;
pub mod workbench;
pub mod launch;
pub mod live;
pub mod layout;
pub mod modal;
pub mod nav;
pub mod palette;
pub mod recent;
pub mod render;
pub mod scene;
pub mod sheet;
pub mod shell;
pub mod theme;
pub mod view;
pub mod view3d;
pub mod viewport;

#[test]
fn crate_name_is_stable() {
    assert_eq!(env!("CARGO_PKG_NAME"), "cw-app");
}
