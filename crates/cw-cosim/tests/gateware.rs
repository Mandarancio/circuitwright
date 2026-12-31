//! An FPGA's design on the circuit. Without Verilator these return early.

use std::path::{Path, PathBuf};

use cw_cosim::design::Port;
use cw_cosim::{Circuit, Cosim, Design, Program, Runs, SECOND, Site, TroubleKind};

const US: u64 = SECOND / 1_000_000;

const BOARD: &str = "part fpga {
    left 1 A, 2 B, 3 C, 4 D, 5 E, 6 F, 7 CRESET
    right 8 VCCIO_0, 9 GND
}
V3 = 3.3V
U1 = fpga
V3 -- U1.VCCIO_0
U1.GND -- GND
U1.A -- clock
R1, R2, R3, R4 = 10k
V3 -- R1 -- key -- U1.B
SW1 = button
key -- SW1 -- GND
U1.C -- led -- R2 -- GND
V3 -- R3 -- sda -- U1.D
U1.E -- bit -- R4 -- GND
U1.F -- not
V3 -- R5 -- reset -- U1.CRESET
R5 = 10k
SW2 = button
reset -- SW2 -- GND
";

fn is_there() -> bool {
    cw_core::tools::place(cw_core::tools::VERILATOR).is_some()
}

fn cache() -> PathBuf {
    Path::new(env!("CARGO_TARGET_TMPDIR")).join("gateware")
}

fn ports() -> Vec<Port> {
    let port = |name: &str, pin: &str| Port { name: name.into(), pin: pin.into(), ..Port::default() };
    let clock = Port { clock: Some(12e6), ..port("clk", "1") };
    vec![clock, port("key", "2"), port("led", "3"), port("sda", "4"), port("d[1]", "5"), port("inverted", "6")]
}

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/gateware/top.v")
}

/// Whether Verilator can run ports that go both ways: that of Ubuntu 24.04
/// cannot.
fn is_new() -> bool {
    let known = cw_core::tools::command(cw_core::tools::VERILATOR).args(["--pins-inout-enables", "--version"]).output();
    known.is_ok_and(|done| done.status.success())
}

fn board() -> Option<Cosim> {
    if !is_there() {
        return None;
    }
    let mut ports = ports();
    if !is_new() {
        let error = Design::build(&[source()], Some("top"), ports.clone(), &cache()).unwrap_err();
        assert!(error.contains("`sda` goes both ways"), "{error}");
        ports.retain(|port| port.name != "sda");
    }
    let lowered = cw_doc::lower(&cw_lang::parse(BOARD).0).unwrap();
    let site = Site { reference: "U1".into(), ports: Some(ports.clone()) };
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &[site]).unwrap();
    let design = Design::build(&[source()], Some("top"), ports, &cache()).unwrap();
    Some(Cosim::new(circuit, &[Program { reference: "U1".into(), runs: Runs::Design(design) }], true).unwrap())
}

/// When a net goes over half of the supply, or under it.
fn edges(cosim: &Cosim, net: &str) -> Vec<(f64, bool)> {
    let mut edges: Vec<(f64, bool)> = Vec::new();
    for (at, volts) in cosim.trace(net).unwrap() {
        let high = volts.unwrap_or(0.0) > 1.65;
        if edges.last().is_none_or(|last| last.1 != high) {
            edges.push((*at, high));
        }
    }
    edges
}

#[test]
fn a_design_runs_by_its_own_clock() {
    let Some(mut cosim) = board() else { return };
    cosim.run(100 * US).unwrap();
    // 8 clocks high, 8 clocks low, to the picosecond.
    let led = edges(&cosim, "led");
    assert!(led.len() > 140, "{}", led.len());
    for pair in led[1..].windows(2) {
        assert!((pair[1].0 - pair[0].0 - 8.0 / 12e6).abs() < 2e-12, "{pair:?}");
    }
    // The first edge of the clock counts, half a period in; the light is on after 8.
    assert!((led[1].0 - 7.5 / 12e6).abs() < 2e-12, "{:?}", led[1]);
    // The wire is pulled down, and up again by the resistor.
    if is_new() {
        let sda = edges(&cosim, "sda");
        assert!(sda[0].1 && !sda[1].1 && sda[2].1, "{sda:?}");
        assert!((sda[1].0 - 127.5 / 12e6).abs() < 2e-12, "{:?}", sda[1]);
    }
    // One bit of four.
    assert!((edges(&cosim, "bit")[1].0 - 31.5 / 12e6).abs() < 2e-12);
    let said: Vec<u8> = cosim.said().into_iter().flat_map(|said| said.bytes).collect();
    assert_eq!(String::from_utf8_lossy(&said), "five\n");
    assert!(cosim.troubles().is_empty());
}

#[test]
fn a_design_sees_its_inputs_and_its_reset() {
    let Some(mut cosim) = board() else { return };
    let volts = |cosim: &Cosim, net: &str| cosim.circuit.volts(cosim.circuit.net(net).unwrap()).unwrap();
    cosim.run(10 * US).unwrap();
    assert!(volts(&cosim, "not") < 0.1);
    cosim.contact("SW1", true);
    cosim.run(11 * US).unwrap();
    assert!(volts(&cosim, "not") > 3.2);

    // Held in reset it lets go of all, and begins anew.
    cosim.contact("SW2", true);
    cosim.run(50 * US).unwrap();
    assert!(volts(&cosim, "led").abs() < 1e-3 && cosim.circuit.volts(cosim.circuit.net("not").unwrap()).is_none());
    cosim.said();
    cosim.contact("SW2", false);
    cosim.run(60 * US).unwrap();
    assert_eq!(cosim.said().len(), 1, "it counts to five again");

    // The end of the design is told.
    cosim.run(6000 * US).unwrap();
    let troubles = cosim.troubles();
    assert!(troubles.iter().any(|trouble| trouble.kind == TroubleKind::Stopped && trouble.text.contains("$finish")), "{troubles:?}");
}

#[test]
fn what_is_wrong_with_a_design_is_told() {
    if !is_there() {
        return;
    }
    let build = |text: &str| {
        let folder = std::env::temp_dir().join(format!("cw-design-{}-{}", std::process::id(), text.len()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("x.v"), text).unwrap();
        let port = Port { name: "a".into(), pin: "1".into(), ..Port::default() };
        let built = Design::build(&[folder.join("x.v")], None, vec![port], &cache());
        std::fs::remove_dir_all(&folder).unwrap();
        built.unwrap_err()
    };
    let error = build("module x(input a);\n  wrong\nendmodule\n");
    assert!(error.contains("x.v:3"), "{error}");
    assert!(build("module x(input b); endmodule\n").contains("no port `a`; it has b"));
    assert!(build("module x(input a); initial $system(\"true\"); endmodule\n").contains("$system"));
    // Also by a macro.
    assert!(build("`define S(x) $``x\nmodule x(input a); initial `S(system)(\"true\"); endmodule\n").contains("system"));
}
