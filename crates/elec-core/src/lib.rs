//! Project model, change sets and the command bus.

pub mod change;
pub mod geometry;
pub mod schematic;

#[test]
fn crate_name_is_stable() {
    assert_eq!(env!("CARGO_PKG_NAME"), "elec-core");
}
