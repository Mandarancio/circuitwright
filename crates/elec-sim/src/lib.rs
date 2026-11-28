//! The `Simulator` trait, the ngspice backend, plot data and circuit tests.

// The crate is populated by later stories; this only pins its name.
#[test]
fn crate_name_is_stable() {
    assert_eq!(env!("CARGO_PKG_NAME"), "elec-sim");
}
