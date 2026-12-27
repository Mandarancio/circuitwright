//! The op point: node voltages and device currents, as ngspice's
//! `save all` + `print all` reports them.
//!
//! It lives in elec-core because both the thermal estimate (elec-thermal)
//! and the DSL test runner (elec-doc) consume it, and neither can depend
//! on the other's crate.

use std::collections::BTreeMap;

/// An op point: node voltages and device currents.
#[derive(Debug, Default, Clone)]
pub struct OpPoint {
    /// Node voltage per node name (`v(node)`, or bare `node` names).
    pub voltages: BTreeMap<String, f64>,
    /// Current per device instance (`v_<rail>` sources, `R1`, …).
    pub currents: BTreeMap<String, f64>,
    /// Power taken by each part that has a model of its own, by reference.
    pub powers: BTreeMap<String, f64>,
}

/// Parse ngspice's `print all` op output into an op point. Node voltages
/// arrive as `v(<node>) = <value>` or as a bare `<node> = <value>`; device
/// currents as `v_<device> = <value>`. Lines with `#` or non-node names are
/// skipped, exactly like [`elec_app::sim::op_series`].
pub fn parse_op(stdout: &str) -> OpPoint {
    let mut point = OpPoint::default();
    for line in stdout.lines() {
        let line = line.trim();
        let (name, rest) = if let Some(rest) = line.strip_prefix("v(") {
            match rest.find(')') {
                Some(close) => (format!("v({})", &rest[..close]), rest[close + 1..].trim()),
                None => continue,
            }
        } else {
            let Some(eq) = line.find('=') else {
                continue;
            };
            let name = line[..eq].trim();
            if name.contains('#')
                || name.is_empty()
                || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            {
                continue;
            }
            (name.to_string(), line[eq + 1..].trim())
        };
        let value_text = rest.strip_prefix('=').unwrap_or(rest).trim();
        let Ok(value) = value_text.split_whitespace().next().unwrap_or("").parse::<f64>() else {
            continue;
        };
        // A device's current is printed as `v_<name> = <A>` (ngspice's
        // branch-current name for a part named `<name>`); a voltage
        // source's current is `V_<net> = <A>` (the emitter names sources
        // that way); everything else is a node voltage.
        if let Some(device) = name.strip_prefix("v_") {
            point.currents.insert(device.to_string(), value);
        } else if let Some(source) = name.strip_prefix("V_") {
            point.currents.insert(source.to_string(), value);
        } else {
            point.voltages.insert(name, value);
        }
    }
    point
}