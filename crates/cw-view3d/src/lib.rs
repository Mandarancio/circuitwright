//! `cw-view3d`: a 3D viewer for boards, built on egui.
//!
//! [`Model`] reads a glTF binary (`.glb`), typically the board as
//! `kicad-cli pcb export glb` writes it; [`Camera`] owns orbit, pan and
//! zoom; [`raster`] draws the one through the other into an image; and
//! [`Viewer`] is the egui widget over the three.

pub mod camera;
pub mod model;
pub mod raster;
pub mod viewer;

pub use camera::{Camera, eased};
pub use model::{Lit, Model, Triangle};
pub use viewer::{Glow, Viewer};

/// How a model is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DrawMode {
    /// Filled, flat-shaded triangles.
    #[default]
    Shaded,
    /// Triangle edges only.
    Wireframe,
}

/// Why a model could not be loaded.
#[derive(Debug, Clone, PartialEq)]
pub enum LoadError {
    /// The bytes are not a usable glTF 2.0 binary.
    Parse(String),
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(error) => write!(f, "invalid glb: {error}"),
        }
    }
}

impl std::error::Error for LoadError {}
