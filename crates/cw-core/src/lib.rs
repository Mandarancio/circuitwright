//! Project model, change sets and the command bus.

pub mod change;
pub mod command;
pub mod geometry;
pub mod history;
pub mod oppoint;
pub mod placement;
pub mod project;
pub mod schematic;
pub mod selection;
pub mod tools;

#[test]
fn crate_name_is_stable() {
    assert_eq!(env!("CARGO_PKG_NAME"), "cw-core");
}
