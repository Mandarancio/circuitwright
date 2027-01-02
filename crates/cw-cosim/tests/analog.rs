//! Firmware whose converter looks at nets that ngspice works out meanwhile.
//! Without its library these return early.

use cw_cosim::analog::{MEANT, worker_arguments};
use cw_cosim::{Circuit, Cosim, Image, Marked, Model, Program, Runs, SECOND, Site, design::Port};
use cw_sim::outside::Loose;
use cw_sim::stimulus::{EDGE, PinSource, Stimulus};

const MS: u64 = SECOND / 1000;

/// Not a test: what the others start as ngspice's process.
#[test]
fn worker() {
    if std::env::var_os(MEANT).is_some() {
        let _ = cw_cosim::worker::work();
    }
}

const CHIP: &str = "part mcu {
    left   1 GPIO0, 2 GPIO2, 3 GPIO26, 4 GPIO27, 5 GPIO4
    right  10 RUN
    top    8 IOVDD
    bottom 9 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.IOVDD
U1.GND -- GND
";
const FILTER: &str = "R1 = 10k\nC1 = 100nF\nU1.GPIO2 -- pwm -- R1 -- filtered -- C1 -- GND\nfiltered -- U1.GPIO26\n";

fn lowered(code: &str) -> cw_doc::Lowered {
    cw_doc::lower(&cw_lang::parse(&format!("{CHIP}{code}")).0).unwrap()
}

fn image(chip: &str) -> Image {
    Image::read(format!("{}/tests/firmware/{chip}/adc.elf", env!("CARGO_MANIFEST_DIR")).as_ref()).unwrap()
}

fn marked(lowered: &cw_doc::Lowered, nets: &[&str], loose: Loose) -> Marked {
    let nets = nets.iter().map(|net| net.to_string()).collect();
    Marked { netlist: lowered.netlist.clone(), models: String::new(), nets, loose }
}

/// Runs for a while, or says that the library is not there.
fn run(cosim: &mut Cosim, until: u64) -> bool {
    match cosim.run(until) {
        Ok(()) => true,
        Err(why) if why.contains("libngspice") => false,
        Err(why) => panic!("{why}"),
    }
}

fn start(lowered: &cw_doc::Lowered, chip: &str, marked: Option<&Marked>) -> Cosim {
    worker_arguments(&["--exact", "worker", "--nocapture", "--test-threads=1"]);
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &["U1".into()]).unwrap();
    Cosim::new(circuit, &[Program { reference: "U1".into(), runs: Runs::Firmware(image(chip)) }], marked, true).unwrap()
}

fn said(cosim: &mut Cosim) -> String {
    cosim.said().into_iter().map(|said| String::from_utf8_lossy(&said.bytes).into_owned()).collect()
}

/// The numbers of a line that begins so.
fn numbers(said: &str, word: &str) -> Vec<f64> {
    let line = said.lines().find_map(|line| line.strip_prefix(word)).unwrap_or_else(|| panic!("no `{word}` in {said}"));
    line.split_whitespace().filter_map(|word| word.parse().ok()).collect()
}

#[test]
fn the_converter_reads_the_filter_and_holds_it() {
    for chip in ["rp2040", "rp2350"] {
        let lowered = lowered(FILTER);
        let mut cosim = start(&lowered, chip, Some(&marked(&lowered, &["filtered"], Loose::default())));
        if !run(&mut cosim, 160 * MS) {
            return;
        }
        let said = said(&mut cosim);
        // 25 % of 4096, with the ripple of the PWM around it.
        assert!(numbers(&said, "first")[0] < 20.0, "{chip}: {said}");
        assert!((numbers(&said, "quarter")[0] - 1024.0).abs() < 60.0, "{chip}: {said}");
        let mean = numbers(&said, "mean");
        assert!((mean[0] - 1024.0).abs() < 60.0 && (9_000.0..10_500.0).contains(&mean[1]), "{chip}: {said}");
        let held = numbers(&said, "held");
        assert!((held[0] - 2048.0).abs() < 70.0 && (held[1] - 500.0).abs() < 20.0, "{chip}: {said}");
        assert_eq!(numbers(&said, "inside")[0], 876.0, "{chip}");
        assert_eq!(cosim.troubles(), [], "{chip}");

        let off = from_exact(&cosim, 1e4, 1e-7);
        assert!(off < 1e-3, "{chip}: {off} V");
        // ngspice 42 by itself is 16 mV off.
        assert!(from_plain(&lowered, &cosim, chip, 1e-5) < 0.033, "{chip}");
    }
}

/// The input of `examples/daq`, 160 kHz, which follows each edge of the PWM.
#[test]
fn a_fast_filter_is_as_ngspice_has_it() {
    let lowered = lowered("R1 = 100\nC1 = 10nF\nU1.GPIO2 -- pwm -- R1 -- filtered -- C1 -- GND\nfiltered -- U1.GPIO26\n");
    let mut cosim = start(&lowered, "rp2350", Some(&marked(&lowered, &["filtered"], Loose::default())));
    if run(&mut cosim, 30 * MS) {
        let seen: Vec<f64> = cosim.trace("filtered").unwrap().iter().filter_map(|(_, volts)| *volts).collect();
        assert!(seen.iter().any(|volts| *volts > 3.2) && seen.len() > 100, "{}", seen.len());
        // 1 % of its 3.3 V. The steps are short, for the curve is a line between them.
        let off = from_exact(&cosim, 100.0, 1e-8);
        assert!(off < 0.033, "{off} V");
        assert!(from_plain(&lowered, &cosim, "fast", 1e-7) < 0.033);
    }
}

/// How far the filter's voltage is at most from the solution of its equation,
/// with what the pin did, whose edges are ramps.
fn from_exact(cosim: &Cosim, ohms: f64, farads: f64) -> f64 {
    let (_, volts, own) = cosim.sources().into_iter().find(|source| source.0 == "pwm").unwrap();
    let own = |at: f64| own.iter().rev().find(|step| step.0 <= at).unwrap().1;
    // From each time on: the voltage before, the one to go to, and the time constant.
    let steps: Vec<_> = volts.iter().enumerate().map(|(index, (at, to))| {
        (*at, if index == 0 { *to } else { volts[index - 1].1 }, *to, (ohms + own(*at)) * farads)
    }).collect();
    let (mut worst, mut next, mut start) = (0.0f64, 0, 0.0);
    let after = |start: f64, (_, from, to, tau): (f64, f64, f64, f64), passed: f64| {
        let slope = (to - from) / EDGE;
        let ramp = |t: f64| from + slope * (t - tau) + (start - from + slope * tau) * (-t / tau).exp();
        if passed < EDGE { ramp(passed) } else { to + (ramp(EDGE) - to) * (-(passed - EDGE) / tau).exp() }
    };
    for (at, volts) in cosim.trace("filtered").unwrap().iter().skip(1) {
        while next + 1 < steps.len() && steps[next + 1].0 <= *at {
            start = after(start, steps[next], steps[next + 1].0 - steps[next].0);
            next += 1;
        }
        worst = worst.max((volts.unwrap() - after(start, steps[next], at - steps[next].0)).abs());
    }
    worst
}

/// How far the filter's curve is at most from that of a plain run of ngspice
/// with what the pins did, in volts.
fn from_plain(lowered: &cw_doc::Lowered, cosim: &Cosim, name: &str, step: f64) -> f64 {
    let pins = cosim.sources().into_iter().map(|(net, volts, ohms)| PinSource { net, volts, ohms }).collect();
    let stimulus = Stimulus { pins, ..Stimulus::default() };
    let plain = cw_sim::spice::emit_over_time(&lowered.netlist, "", &stimulus, cw_cosim::seconds(cosim.now()), step);
    let folder = std::env::temp_dir().join(format!("cw-analog-{name}-{}", std::process::id()));
    let result = cw_sim::ngspice::run(&plain.text, &folder, "ngspice", std::time::Duration::from_secs(60), false);
    assert!(result.ok, "{:?}", result.error);
    let series = cw_sim::raw::parse(&folder.join(cw_sim::spice::raw_name(0))).unwrap();
    let node = &plain.nodes["filtered"];
    let curve = series.iter().find(|one| one.name.to_lowercase() == format!("v({node})")).unwrap();
    let mut worst = 0.0f64;
    for (at, volts) in cosim.trace("filtered").unwrap().iter().filter(|(at, _)| *at > 1e-4) {
        let next = curve.x.partition_point(|x| x < at).clamp(1, curve.x.len() - 1);
        let part = (at - curve.x[next - 1]) / (curve.x[next] - curve.x[next - 1]);
        let wanted = curve.y[next - 1] + part * (curve.y[next] - curve.y[next - 1]);
        worst = worst.max((volts.unwrap() - wanted).abs());
    }
    eprintln!("{name}: at most {:.2} mV from plain ngspice", worst * 1e3);
    std::fs::remove_dir_all(folder).unwrap();
    worst
}

#[test]
fn what_is_not_marked_is_read_without_ngspice() {
    let lowered = lowered("R1 = 10k\nR2 = 30k\nV3 -- R1 -- half -- R2 -- GND\nhalf -- U1.GPIO26\n");
    let mut cosim = start(&lowered, "rp2040", None);
    cosim.run(40 * MS).unwrap();
    let said = said(&mut cosim);
    assert!((numbers(&said, "quarter")[0] - 3072.0).abs() < 3.0, "{said}");
}

#[test]
fn a_hand_and_a_test_act_on_it() {
    let lowered = lowered(
        "R1 = 1k\nC1 = 1uF\nSW1 = button\nR2 = 10k\nC2 = 100nF\nV3 -- R1 -- key -- SW1 -- GND\nkey -- C1 -- GND\n\
         input -- R2 -- slow -- C2 -- GND\nkey -- U1.GPIO4\nslow -- U1.GPIO26\n",
    );
    let loose = Loose { drives: vec!["input".into()], settings: vec!["R1".into()], ..Loose::default() };
    let mut cosim = start(&lowered, "rp2040", Some(&marked(&lowered, &["key", "slow"], loose)));
    if !run(&mut cosim, 10 * MS) {
        return;
    }
    cosim.contact("SW1", true);
    cosim.drive("input", 2.0);
    run(&mut cosim, 11 * MS);
    let volts = |cosim: &Cosim, net: &str| cosim.circuit.volts(cosim.circuit.net(net).unwrap()).unwrap();
    assert!(volts(&cosim, "key") < 0.01);
    // After one time constant of 1 ms.
    let wanted = 2.0 * (1.0 - (-1.0f64).exp());
    assert!((volts(&cosim, "slow") - wanted).abs() < 0.01, "{}", volts(&cosim, "slow"));
    cosim.contact("SW1", false);
    cosim.set("R1", 2000.0);
    run(&mut cosim, 13 * MS);
    // The chip has a pull-down of 50k on since its reset.
    let (ohms, open) = (2e3 * 50e3 / 52e3, 3.3 * 50.0 / 52.0);
    let wanted = open * (1.0 - (-2e-3f64 / (ohms * 1e-6)).exp());
    assert!((volts(&cosim, "key") - wanted).abs() < 0.005, "{}", volts(&cosim, "key"));
}

/// A converter on SPI by its model.
#[test]
fn a_model_measures_volts() {
    let model = Model::parse("[spi]\nselect = \"CS\"\nclock = \"CK\"\nout = \"DO\"\nreply = \"floor(volts(\\\"IN\\\") / volts(\\\"REF\\\") * 255.0)\"\nbits = 8\n").unwrap();
    let names: Vec<String> = model.pins().iter().map(|pin| pin.to_string()).collect();
    assert_eq!(names, ["CS", "CK", "", "DO", "IN", "REF"]);
    let code = "part adc { left 1 CS, 2 CK, 3 DO\n right 4 IN, 5 REF, 6 VDD, 7 GND }\nU2 = adc\nU2.GND -- GND\nU2.VDD -- V3\nU2.REF -- V3\n\
                R3 = 10k\nC3 = 100nF\nin -- R3 -- seen -- C3 -- GND\nseen -- U2.IN\ncs -- U2.CS\nck -- U2.CK\ndo -- U2.DO\n";
    let lowered = lowered(code);
    let number = |name: &str| names.iter().position(|known| known == name).unwrap();
    let mut ports = vec![Port::default(); names.len()];
    for (name, pin) in [("CS", "1"), ("CK", "2"), ("DO", "3"), ("IN", "4"), ("REF", "5")] {
        ports[number(name)] = Port { name: name.into(), pin: pin.into(), ..Port::default() };
    }
    let site = Site { reference: "U2".into(), ports: Some(ports), is_model: true, chip: None };
    let circuit = Circuit::new(&lowered.netlist, &lowered.library, &[site]).unwrap();
    worker_arguments(&["--exact", "worker", "--nocapture", "--test-threads=1"]);
    let marked = marked(&lowered, &["seen"], Loose { drives: vec!["in".into()], ..Loose::default() });
    let programs = [Program { reference: "U2".into(), runs: Runs::Model(Box::new(model)) }];
    let mut cosim = Cosim::new(circuit, &programs, Some(&marked), true).unwrap();
    for net in ["cs", "ck"] {
        cosim.drive(net, if net == "cs" { 3.3 } else { 0.0 });
    }
    cosim.drive("in", 0.0);
    if !run(&mut cosim, MS) {
        return;
    }
    cosim.drive("in", 3.3);
    run(&mut cosim, 2 * MS);
    cosim.drive("cs", 0.0);
    let mut byte = 0;
    for bit in 0..8 {
        let out = cosim.circuit.volts(cosim.circuit.net("do").unwrap()).unwrap();
        byte = byte << 1 | i32::from(out > 1.65);
        for volts in [3.3, 0.0] {
            cosim.drive("ck", volts);
            run(&mut cosim, 2 * MS + (2 * bit + 1) * 1_000_000 + if volts == 0.0 { 1_000_000 } else { 0 });
        }
    }
    // One time constant: 63 % of 255.
    assert!((byte - 161).abs() <= 1, "{byte}");
}
