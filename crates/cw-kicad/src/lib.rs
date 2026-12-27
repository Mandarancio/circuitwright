//! S-expressions, KiCad file I/O, library tables and the `kicad-cli` wrapper.
pub mod erc;
pub mod gerber;
pub mod glb;
pub mod installed;
pub mod library;
pub mod library_symbol;
pub mod project;
pub mod sch;
pub mod seed_symbols;
pub mod sexpr;

// Pins the crate name for the workspace layout test.
#[test]
fn crate_name_is_stable() {
    assert_eq!(env!("CARGO_PKG_NAME"), "cw-kicad");
}
