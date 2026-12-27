//! The thermal acceptance path, end to end: a demo `.ecl` circuit goes
//! through parse → lower → netlist → ngspice op → thermal report, and the
//! python demo's numbers come out — R2 at 28 °C.

use elec_app::sim;

/// The python `divider_circuit.py` demo as `.ecl`: 5 V across R1(10k) and
/// R2(20k), R2 declaring an explicit `power` of 0.05 W (the python part's
/// `power` param).
const DEMO_ECL: &str = r#"
VCC = rail("VCC", 5V)
GND = gnd()

R1 = res "10k" ref=R1 pkg=R_0402
R2 = res "20k" ref=R2 pkg=R_0402 power=0.05

VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND

project "divider" {
    simulate {
        op
    }
}
"#;

#[test]
fn demo_divider_reports_r2_at_28c() {
    // Parse + lower the demo.
    let (doc, diags, _lm) = elec_lang::parse(DEMO_ECL);
    assert!(diags.is_empty(), "demo parses: {diags:?}");
    let schematic = elec_doc::lower(&doc).expect("demo lowers").schematic;

    // Real ngspice op run through the same path the app's Sim button uses.
    let exe = std::env::var("ELECAGENT_NGSPICE").unwrap_or_else(|_| "ngspice".into());
    let (op, _stdout) = sim::run_op(&schematic, &elec_kicad::seed_symbols::prefixed_symbols(), "", &exe);
    let op = op.expect("ngspice produced an op point");
    assert!(!op.voltages.is_empty(), "op point has voltages");

    let report = elec_thermal::report(&schematic, &elec_kicad::seed_symbols::prefixed_symbols(), &op, elec_thermal::AMBIENT_C);

    // R2: explicit power 0.05 W -> Tj = 25 + 0.05·60 = 28 °C (the demo's
    // acceptance).
    let r2 = report
        .parts
        .iter()
        .find(|p| p.reference == "R2")
        .expect("R2 in report");
    assert!(
        (r2.tj_c - 28.0).abs() < 1e-9,
        "R2 at 28 °C, got {}",
        r2.tj_c
    );

    // R1: no explicit power -> ΔV²/R. The divider's op point puts 5 V on
    // n1 and 3.333 V on n2 (R2's pin1/N1), so R1 drops 1.667 V across
    // 10 k: 0.278 mW.
    let r1 = report
        .parts
        .iter()
        .find(|p| p.reference == "R1")
        .expect("R1 in report");
    let expected = (5.0f64 - 3.33333).powi(2) / 10e3;
    assert!(
        (r1.power_w - expected).abs() < 1e-6,
        "R1 power, got {}",
        r1.power_w
    );

    // Hottest first.
    assert!(report.parts[0].tj_c >= report.parts[1].tj_c);
    assert!(report.max_tj_c < elec_thermal::HOT_C);
}