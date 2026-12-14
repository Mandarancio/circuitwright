//! Steady-state thermal estimate: per-part power dissipation at the
//! operating point, junction temperature via θJA, and a heat colour ramp
//! for overlays.
//!
//! Power comes from a SPICE operating point (ngspice's `save all` +
//! `print all` output): every passive voltage-derived part contributes
//! `|V| × |I|`, current-derived parts (sources) contribute `|V × I|`. The
//! junction temperature is `Tj = Ta + P · RθJA` — the port of the python
//! `thermal_estimate`.

use std::collections::BTreeMap;

use uuid::Uuid;

/// How much heat a part dissipates before it is visibly warm.
pub const AMBIENT_C: f64 = 25.0;
/// The junction temperature where the colour ramp is fully hot.
pub const HOT_C: f64 = 85.0;
/// The default junction-to-ambient resistance, °C/W, of an unlisted part.
pub const DEFAULT_THETA_JA: f64 = 60.0;

/// One part's thermal entry.
#[derive(Debug, Clone, PartialEq)]
pub struct PartThermal {
    /// The reference designator.
    pub reference: String,
    /// The SPICE instance name of the part's device (its power source in
    /// ngspice terms), empty when the part carries no device.
    pub device: String,
    /// Dissipated power in watts.
    pub power_w: f64,
    /// Junction-to-ambient resistance, °C/W.
    pub theta_ja: f64,
    /// The ambient temperature the estimate was made at, °C.
    pub ambient_c: f64,
    /// The estimated junction temperature, °C.
    pub tj_c: f64,
}

/// A whole-document thermal estimate.
#[derive(Debug, Clone, PartialEq)]
pub struct ThermalReport {
    /// Every passive part with at least one pin voltage, hottest first.
    pub parts: Vec<PartThermal>,
    /// The ambient temperature used.
    pub ambient_c: f64,
    /// The highest junction temperature over all parts, °C.
    pub max_tj_c: f64,
}

impl ThermalReport {
    /// The colour of a part on the heat ramp, from ambient (cool) to
    /// [`HOT_C`] (hot).
    pub fn colour_for(&self, part: &PartThermal) -> Color {
        heat_colour(part.tj_c)
    }
}

/// One estimated part's power: `|V| × |I|` from the op point.
pub fn part_power_w(voltage: f64, current: f64) -> f64 {
    voltage.abs() * current.abs()
}

/// A resistor's power from its value and pin spread: `ΔV²/R`. ngspice's
/// `print all` prints no branch currents for resistors, so this is where
/// a resistor's dissipation comes from.
pub fn resistor_power_w(spread_v: f64, ohms: f64) -> f64 {
    match (spread_v, ohms) {
        (spread, r) if r > 0.0 && spread > 0.0 => spread * spread / r,
        _ => 0.0,
    }
}

/// A bare number with an SI prefix, as SPICE prints it: "10k" is 10_000,
/// "1meg" is 1e6, "100n" is 1e-7. Used where a part's value arrives without
/// a unit letter (the emitter writes resistor values the way SPICE wants).
pub fn prefixed_value(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    // SPICE convention: the trailing digit of the prefix is a multiplier
    // on the part before it (1meg = 1e6). Whitespace inside the value
    // ("20 kOhm") is not SPICE syntax; reject it like the rest.
    if text.contains(char::is_whitespace) {
        return None;
    }
    let (digits, suffix) = text.split_at(text.rfind(|c: char| c.is_ascii_digit()).map(|i| i + 1).unwrap_or(text.len()));
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let magnitude: f64 = digits.parse().ok()?;
    let factor: f64 = match suffix {
        "" => 1.0,
        "k" | "K" => 1e3,
        "meg" | "M" => 1e6,
        "m" => 1e-3,
        "u" | "\u{3bc}" => 1e-6,
        "n" => 1e-9,
        "p" => 1e-12,
        "g" | "G" => 1e9,
        // An explicit ohm suffix keeps the prefix's scaling: the prefix
        // digit is still part of the suffix, not of the magnitude.
        "ohm" | "Ohm" | "R" => 1.0,
        "kOhm" | "kΩ" => 1e3,
        "MOhm" | "MΩ" => 1e6,
        "mOhm" => 1e-3,
        _ => return None,
    };
    Some(magnitude * factor)
}

/// The steady-state junction temperature: `Tj = Ta + P · RθJA`.
pub fn junction_temp_c(power_w: f64, theta_ja: f64, ambient_c: f64) -> f64 {
    ambient_c + power_w * theta_ja
}

/// The resistance of a part's `Value` property, in ohms: "10k" is 10_000,
/// "1meg" is 1e6. `None` when the text is not a resistance.
pub fn value_ohms(text: &str) -> Option<f64> {
    prefixed_value(text)
}

/// The θJA of a part: its `ThetaJA` property (a bare number, °C/W) when
/// set, else the default.
pub fn theta_ja_of(symbol: &elec_core::schematic::SymbolInstance) -> f64 {
    symbol
        .properties
        .iter()
        .find(|p| p.name == "ThetaJA")
        .and_then(|p| p.value.parse::<f64>().ok())
        .unwrap_or(DEFAULT_THETA_JA)
}

/// The reference designator of a symbol, falling back to its UUID.
pub fn reference_of(symbol: &elec_core::schematic::SymbolInstance) -> String {
    symbol
        .properties
        .iter()
        .find(|p| p.name == "Reference")
        .map(|p| p.value.clone())
        .unwrap_or_else(|| symbol.uuid.to_string())
}

/// An op point: node voltages and device currents, as ngspice's
/// `save all` + `print all` reports them.
#[derive(Debug, Default, Clone)]
pub struct OpPoint {
    /// Node voltage per node name (`v(node)`, or bare `node` names).
    pub voltages: BTreeMap<String, f64>,
    /// Current per device instance (`v_<rail>` sources, `R1`, …).
    pub currents: BTreeMap<String, f64>,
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

/// Estimate the thermal report for a schematic whose op point is known.
///
/// Every part with at least two resolved pins is a candidate; its power is
/// `|V| × |I|` where `V` is the pin-voltage spread and `I` the current
/// through its SPICE device (the netlist's device name). A part whose pins
/// all sit at one potential, or whose op data is missing, still lands in
/// the report at its ambient temperature — the table stays complete.
pub fn report(
    schematic: &elec_core::schematic::Schematic,
    op: &OpPoint,
    ambient_c: f64,
) -> ThermalReport {
    let netlist = elec_netlist::resolve(
        schematic,
        &elec_kicad::seed_symbols::prefixed_symbols(),
    );

    // Pins per symbol, from the resolved netlist (a placed symbol's own
    // pins list is empty).
    let mut pins_by_symbol: BTreeMap<Uuid, Vec<elec_netlist::PinRef>> = BTreeMap::new();
    for net in &netlist.nets {
        for pin in &net.pins {
            pins_by_symbol.entry(pin.symbol).or_default().push(pin.clone());
        }
    }

    let mut parts: Vec<PartThermal> = Vec::new();
    for symbol in &netlist.symbols {
        let pins = pins_by_symbol.get(&symbol.uuid).cloned().unwrap_or_default();
        if pins.len() < 2 {
            continue; // a floating part dissipates nothing
        }
        let voltages: Vec<f64> = pins
            .iter()
            .filter_map(|pin| net_voltage(pin, &netlist, op))
            .collect();
        // Only parts with at least two op'd pins get a power estimate;
        // the rest stay at ambient (the table stays complete).
        let spread = if voltages.len() >= 2 {
            voltages.iter().fold(f64::NEG_INFINITY, |a, b| a.max(*b))
                - voltages.iter().fold(f64::INFINITY, |a, b| a.min(*b))
        } else {
            0.0
        };
        // An explicit `Power` property (the DSL's `power=0.05` param, the
        // python demo's `power` param) is the design's own dissipation
        // statement and wins over anything the op point implies.
        let explicit_power = symbol
            .properties
            .iter()
            .find(|p| p.name.eq_ignore_ascii_case("power"))
            .and_then(|p| prefixed_value(&p.value));
        let device = device_name(symbol);
        let current = op.currents.get(&device).copied().unwrap_or(0.0);
        // ngspice's `print all` prints no branch currents for resistors,
        // so a resistor's power comes from its own value: ΔV²/R, with ΔV
        // the pin spread. A current the op point does carry (a source's
        // branch current) still wins.
        let resistance = symbol
            .properties
            .iter()
            .find(|p| p.name == "Value")
            .and_then(|p| value_ohms(&p.value));
        let power_w = match explicit_power {
            Some(w) => w,
            None => match current != 0.0 {
                true => part_power_w(spread, current),
                false => resistance
                    .map(|r| resistor_power_w(spread, r))
                    .unwrap_or(0.0),
            },
        };
        let theta_ja = theta_ja_of(symbol);
        let reference = reference_of(symbol);
        parts.push(PartThermal {
            reference,
            device,
            power_w,
            theta_ja,
            ambient_c,
            tj_c: junction_temp_c(power_w, theta_ja, ambient_c),
        });
    }

    parts.sort_by(|a, b| b.tj_c.total_cmp(&a.tj_c));
    let max_tj_c = parts.iter().map(|p| p.tj_c).fold(f64::NEG_INFINITY, f64::max);
    ThermalReport {
        parts,
        ambient_c,
        max_tj_c,
    }
}

/// The node voltage of a pin, read from the op point under any of the
/// names the emitter may have used: the net's own name (`v(VCC)`), the
/// auto-generated `net<k>`, or the emitter's `n<k>` node number — every
/// net the emitter sees gets an `n<k>` node, numbered in netlist order,
/// so a pin's node is `n<1 + nets before it>`.
fn net_voltage(
    pin: &elec_netlist::PinRef,
    netlist: &elec_netlist::Netlist,
    op: &OpPoint,
) -> Option<f64> {
    let index = netlist
        .nets
        .iter()
        .position(|net| net.pins.iter().any(|p| p.symbol == pin.symbol && p.number == pin.number))?;
    let net = &netlist.nets[index];
    let name = if net.name.is_empty() {
        format!("net{}", index)
    } else {
        net.name.clone()
    };
    let node = format!("n{}", index + 1);
    op.voltages
        .get(&format!("v({name})"))
        .or_else(|| op.voltages.get(&name))
        .or_else(|| op.voltages.get(&node))
        .or_else(|| op.voltages.get(&format!("v({node})")))
        .copied()
}

/// The SPICE device name of a symbol, matching the emitter: LEDs become
/// `DLED<k>`, other kinds keep their prefix letter (`R1`, `C1`, …), the
/// kind derived from the lib_id.
fn device_name(symbol: &elec_core::schematic::SymbolInstance) -> String {
    let Some(kind) = elec_sim::spice::SymbolInstanceKind::from_lib_id(&symbol.lib_id) else {
        return String::new();
    };
    let reference = reference_of(symbol);
    let prefix = match kind {
        elec_sim::spice::SymbolInstanceKind::Resistor => "R",
        elec_sim::spice::SymbolInstanceKind::Capacitor => "C",
        elec_sim::spice::SymbolInstanceKind::Inductor => "L",
        elec_sim::spice::SymbolInstanceKind::Diode => "D",
        elec_sim::spice::SymbolInstanceKind::Led => "DLED",
    };
    // The emitter names a part `<prefix><suffix>` where the suffix is the
    // reference with the prefix stripped; the same mapping gives the device.
    reference
        .strip_prefix(prefix)
        .map(|suffix| format!("{prefix}{suffix}"))
        .unwrap_or(reference)
}

/// A colour on the heat ramp, in linear RGB.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// The heat colour of a junction temperature: cool (blue) at or below
/// [`AMBIENT_C`], ramping through green to hot (red) at [`HOT_C`].
pub fn heat_colour(tj_c: f64) -> Color {
    if tj_c <= AMBIENT_C {
        return Color { r: 40, g: 110, b: 220 };
    }
    if tj_c >= HOT_C {
        return Color { r: 220, g: 30, b: 30 };
    }
    // 0..1 through the ramp: cool blue -> green -> hot red.
    let t = ((tj_c - AMBIENT_C) / (HOT_C - AMBIENT_C)).clamp(0.0, 1.0);
    let (r, g, b) = if t < 0.5 {
        // blue -> green
        let u = t / 0.5;
        (
            (40.0 + (60.0 - 40.0) * u) as u8,
            (110.0 + (190.0 - 110.0) * u) as u8,
            (220.0 - 220.0 * u) as u8,
        )
    } else {
        // green -> red
        let u = (t - 0.5) / 0.5;
        (
            (60.0 + (220.0 - 60.0) * u) as u8,
            (190.0 - 190.0 * u) as u8,
            (0.0) as u8,
        )
    };
    Color { r, g, b }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_power_is_voltage_times_current_magnitude() {
        assert_eq!(part_power_w(5.0, 0.5), 2.5);
        assert_eq!(part_power_w(-5.0, -0.5), 2.5);
        assert_eq!(part_power_w(0.0, 10.0), 0.0);
    }

    #[test]
    fn junction_temp_follows_ta_plus_p_theta() {
        // Port of the python estimate: Ta + P * Rth_ja.
        assert_eq!(junction_temp_c(0.01, 60.0, 25.0), 25.6);
        assert_eq!(junction_temp_c(0.1, 100.0, 30.0), 40.0);
    }

    #[test]
    fn theta_ja_reads_the_property_or_defaults() {
        let symbol = symbol_with("R1", &[("Value", "10k"), ("ThetaJA", "45")]);
        assert_eq!(theta_ja_of(&symbol), 45.0);
        let bare = symbol_with("R2", &[("Value", "10k")]);
        assert_eq!(theta_ja_of(&bare), DEFAULT_THETA_JA);
    }

    #[test]
    fn parse_op_reads_node_voltages_and_device_currents() {
        let stdout = "\
v(n1) = 5.00000e+00
n2 = 3.33333e+00
V_VCC = -5.00000e-03
# some comment line
v(0) = 0.00000e+00
";
        let point = parse_op(stdout);
        assert_eq!(point.voltages.get("v(n1)").copied(), Some(5.0));
        assert_eq!(point.voltages.get("n2").copied(), Some(3.33333));
        assert_eq!(point.currents.get("VCC").copied(), Some(-0.005));
        assert!(!point.voltages.contains_key("some"));
    }

    #[test]
    fn heat_ramp_spans_cool_to_hot() {
        let cool = heat_colour(AMBIENT_C);
        let hot = heat_colour(HOT_C);
        assert_eq!((cool.r, cool.g, cool.b), (40, 110, 220));
        assert_eq!((hot.r, hot.g, hot.b), (220, 30, 30));
        // Monotonic-ish: the ramp never goes below ambient blue.
        let mid = heat_colour(55.0);
        assert!(mid.r > cool.r || mid.g > cool.g);
    }

    #[test]
    fn colour_for_is_the_heat_ramp() {
        // The canvas tint and the table's swatches both call this, so the
        // two surfaces can never disagree: whatever part reports, its
        // colour is the ramp's.
        let report = ThermalReport {
            parts: Vec::new(),
            ambient_c: 25.0,
            max_tj_c: 28.0,
        };
        let part = PartThermal {
            reference: "R1".into(),
            device: String::new(),
            power_w: 0.05,
            theta_ja: 60.0,
            ambient_c: 25.0,
            tj_c: 28.0,
        };
        assert_eq!(report.colour_for(&part), heat_colour(28.0));
    }

    #[test]
    fn report_estimates_a_resistor_divider() {
        // A divider: R1 10k from VCC to n1, R2 20k from n1 to GND.
        let schematic = divider_schematic();
        let netlist = elec_netlist::resolve(
            &schematic,
            &elec_kicad::seed_symbols::prefixed_symbols(),
        );
        let emitted = elec_sim::spice::emit(&netlist, &[]);
        let stdout = format!(
            "{}\nn1 = 5.00000e+00\nn2 = 3.33333e+00\nV_VCC = -3.33333e-04\nv_R1 = -3.33333e-04\nv_R2 = -3.33333e-04\n",
            emitted.text
        );
        let op = parse_op(&stdout);
        let report = report(&schematic, &op, 25.0);
        assert_eq!(report.parts.len(), 2, "both resistors estimated");
        // R1 drops 5 - 3.33 = 1.667 V at 0.333 mA -> 0.556 mW.
        let r1 = report
            .parts
            .iter()
            .find(|p| p.reference == "R1")
            .expect("R1 in report");
        let expected = 5.0 - 3.33333;
        assert!((r1.power_w - expected * 3.33333e-4).abs() < 1e-6);
        // Tj = 25 + P * 60 °C/W.
        let expected_tj = 25.0 + r1.power_w * 60.0;
        assert!((r1.tj_c - expected_tj).abs() < 1e-6);
        // Hottest first; the whole report is at or near ambient.
        assert!(report.parts[0].tj_c >= report.parts[1].tj_c);
        assert!(report.max_tj_c < 85.0);
    }

    #[test]
    fn resistor_power_comes_from_value_when_no_current_is_printed() {
        // The real ngspice `print all` prints no `v_R1` branch current for
        // resistors; the emitter names node n1, so the op point carries
        // only node voltages. R1's power must come from ΔV²/R.
        let schematic = divider_schematic();
        let op = OpPoint {
            // Real ngspice `print all` on the divider: node voltages only
            // (`v(n1)`, `v(n2)` — the emitter numbers every net it sees),
            // no `v_R1` branch current.
            voltages: [
                ("v(n1)".to_string(), 5.0),
                ("v(n2)".to_string(), 3.33333),
            ]
            .into(),
            currents: BTreeMap::new(),
        };
        let report = report(&schematic, &op, 25.0);
        let r1 = report
            .parts
            .iter()
            .find(|p| p.reference == "R1")
            .expect("R1 in report");
        // R1 drops 5 - 3.33 = 1.667 V across 10k -> 1.667² / 10000 W.
        let expected = (5.0f64 - 3.33333).powi(2) / 10e3;
        assert!((r1.power_w - expected).abs() < 1e-9, "got {}", r1.power_w);
        // And it is nonzero — the table is not all-ambient.
        assert!(r1.power_w > 0.0);
    }

    #[test]
    fn explicit_power_property_wins_over_computed() {
        // The python demo's divider declares R2 with an explicit `power`
        // param (0.05 W). The design's own statement of dissipation wins
        // over ΔV²/R: Tj = 25 + 0.05 · 60 = 28 °C.
        let src = r#"
VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402 power=0.05

VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND
"#;
        let (doc, diags, _lm) = elec_lang::parse(src);
        assert!(diags.is_empty(), "sketch parses: {diags:?}");
        let schematic = elec_doc::lower(&doc).expect("lowers").schematic;
        let op = OpPoint {
            voltages: [
                ("v(n1)".to_string(), 5.0),
                ("v(n2)".to_string(), 3.33333),
            ]
            .into(),
            currents: BTreeMap::new(),
        };
        let report = report(&schematic, &op, 25.0);
        let r2 = report
            .parts
            .iter()
            .find(|p| p.reference == "R2")
            .expect("R2 in report");
        assert_eq!(r2.power_w, 0.05, "explicit power wins");
        // The python demo's acceptance: R2 at 28 °C.
        assert!((r2.tj_c - 28.0).abs() < 1e-9, "got {}", r2.tj_c);
        // R1 has no explicit power: still ΔV²/R.
        let r1 = report
            .parts
            .iter()
            .find(|p| p.reference == "R1")
            .expect("R1 in report");
        let expected = (5.0f64 - 3.33333).powi(2) / 10e3;
        assert!((r1.power_w - expected).abs() < 1e-9);
    }

    #[test]
    fn value_ohms_reads_resistance_units() {
        assert_eq!(value_ohms("10k"), Some(10e3));
        assert_eq!(value_ohms("20kOhm"), Some(20e3));
        assert_eq!(value_ohms("1M"), Some(1e6));
        assert_eq!(value_ohms(""), None);
        assert_eq!(value_ohms("5V"), None);
    }

    fn symbol_with(reference: &str, props: &[(&str, &str)]) -> elec_core::schematic::SymbolInstance {
        let mut symbol = elec_core::schematic::SymbolInstance::new(
            "elec-seed:R",
            elec_core::geometry::Placement::default(),
        );
        symbol.properties.push(elec_core::schematic::Property {
            name: "Reference".into(),
            value: reference.into(),
            hidden: false,
        });
        for (name, value) in props {
            symbol.properties.push(elec_core::schematic::Property {
                name: (*name).into(),
                value: (*value).into(),
                hidden: false,
            });
        }
        symbol
    }

    fn divider_schematic() -> elec_core::schematic::Schematic {
        let src = r#"
VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402

VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND
"#;
        let (doc, diags, _lm) = elec_lang::parse(src);
        assert!(diags.is_empty(), "sketch parses: {diags:?}");
        elec_doc::lower(&doc).expect("lowers").schematic
    }

    #[test]
    fn prefixed_value_reads_spice_style_values() {
        assert_eq!(prefixed_value("10k"), Some(10e3));
        assert_eq!(prefixed_value("1meg"), Some(1e6));
        assert!((prefixed_value("100n").unwrap() - 1e-7).abs() < 1e-18);
        assert_eq!(prefixed_value("2.2"), Some(2.2));
        assert_eq!(prefixed_value(""), None);
        assert_eq!(prefixed_value("abc"), None);
    }
}