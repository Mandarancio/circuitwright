//! SPICE netlist emission: a resolved netlist plus `simulate` analyses in,
//! ngspice-ready text out.
//!
//! The emitter walks the resolved [`Netlist`] the same way the Python
//! original walked its `Circuit` IR: passives become `R`/`C`/`L` device
//! lines, power flags and ground symbols become sources and the ground
//! reference, diodes and LEDs get their model stubs. Convergence options
//! carry over from the original so diode stacks and steep ramps stay
//! well-behaved.

use cw_core::oppoint::{OpPoint, parse_op};
use cw_core::schematic::SymbolInstance;
use cw_netlist::{Netlist, PinRef};
use std::collections::{BTreeMap, BTreeSet};

use crate::stimulus::{Steps, Stimulus, stairs, value_at};


/// The convergence options the original Python simulator used; kept verbatim
/// so LED/diode stacks converge the same way they did before the port.
/// `rshunt` ties each node to ground with 1 Tohm: a part without a model is
/// left out, and what it joined, such as an isolated side with its own ground,
/// has no voltage otherwise and fails the whole run.
pub const OPTIONS: &str =
    ".options gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap rshunt=1e12";

/// One analysis request: `kind` is `op`, `dc`, `ac`, `tran`, `noise`, `sp`
/// or `temp`; `params` are the raw key/value tokens the DSL parser produced,
/// already unit-scaled where the parser could scale them.
#[derive(Debug, Clone, PartialEq)]
pub struct AnalysisSpec {
    /// `op`, `dc`, `ac`, `tran`, `noise`, `sp`, `temp`.
    pub kind: String,
    /// Parameter key/value pairs in DSL order.
    pub params: Vec<(String, Vec<String>)>,
}

impl AnalysisSpec {
    /// A spec with no parameters.
    pub fn new(kind: impl Into<String>) -> Self {
        Self {
            kind: kind.into(),
            params: Vec::new(),
        }
    }

    /// Append a parameter key with values.
    pub fn param(mut self, key: impl Into<String>, values: Vec<String>) -> Self {
        self.params.push((key.into(), values));
        self
    }

    /// The `dc` source name, if this is a `dc` analysis.
    pub fn dc_source(&self) -> Option<&str> {
        if self.kind != "dc" {
            return None;
        }
        self.params
            .iter()
            .find(|(k, _)| k == "src")
            .and_then(|(_, v)| v.first())
            .map(String::as_str)
    }
}

/// The emitted circuit plus everything the analyses need: the source names
/// per node (for `dc <src>`) and the node names in emission order.
#[derive(Debug, Clone, PartialEq)]
pub struct Emitted {
    /// The full netlist text, ending with `.end`.
    pub text: String,
    /// Node name (SPICE-side, e.g. `n1`) per net name.
    pub nodes: BTreeMap<String, String>,
    /// The sources: (node, name) for every independent source emitted.
    pub sources: Vec<(String, String)>,
    /// The diodes: (reference, SPICE name), whose currents an operating
    /// point is asked for by name.
    pub diodes: Vec<(String, String)>,
    /// The parts that have a model of their own.
    pub modelled: Vec<Modelled>,
    /// The resistors, and the two of each potentiometer.
    pub resistors: Vec<Resistor>,
}

/// What turns into heat by its voltage alone.
#[derive(Debug, Clone, PartialEq)]
pub struct Resistor {
    pub reference: String,
    pub nodes: [String; 2],
    /// Its ohms over time.
    pub ohms: Steps,
}

/// A part with a model of its own. Sources of 0 V in its connections
/// measure what flows into it.
#[derive(Debug, Clone, PartialEq)]
pub struct Modelled {
    pub reference: String,
    /// Whether the current into the first connection is the part's current:
    /// so for a device, and for a circuit with two connections.
    pub one_current: bool,
    /// The node and the measuring source of each connection.
    pub connections: Vec<(String, String)>,
}

impl Emitted {
    /// The operating point ngspice printed for this deck, in the names of
    /// the schematic: `v(<net>)`, and currents by reference.
    pub fn op_point(&self, stdout: &str) -> OpPoint {
        let printed = parse_op(stdout);
        let mut point = OpPoint { currents: printed.currents, ..OpPoint::default() };
        for (net, node) in &self.nodes {
            let value = printed.voltages.get(node);
            if let Some(value) = value.or_else(|| printed.voltages.get(&format!("v({node})"))) {
                point.voltages.insert(format!("v({net})"), *value);
            }
        }
        if !point.voltages.is_empty() {
            point.voltages.insert("v(GND)".into(), 0.0);
        }
        for (reference, name) in &self.diodes {
            let asked = format!("@{}[id]", name.to_lowercase());
            let current = stdout.lines().find_map(|line| {
                let (name, value) = line.split_once('=')?;
                (name.trim() == asked).then(|| value.trim().parse::<f64>().ok())?
            });
            if let Some(current) = current {
                point.currents.insert(reference.clone(), current);
            }
        }
        // A potentiometer has no value that a pin's voltage could be held against.
        for part in &self.resistors {
            let same = self.resistors.iter().filter(|other| other.reference == part.reference);
            if same.clone().count() < 2 {
                continue;
            }
            let volts = |node: &String| match node.as_str() {
                "0" => Some(0.0),
                node => printed.voltages.get(node).copied(),
            };
            let power = same.map(|half| {
                let across = volts(&half.nodes[0])? - volts(&half.nodes[1])?;
                Some(across * across / value_at(&half.ohms, 0.0))
            });
            if let Some(power) = power.sum::<Option<f64>>() {
                point.powers.insert(part.reference.clone(), power);
            }
        }
        let currents: BTreeMap<&str, f64> = stdout
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once('=')?;
                let source = name.trim().strip_suffix("#branch")?;
                Some((source, value.trim().parse().ok()?))
            })
            .collect();
        for part in &self.modelled {
            let current = |source: &str| currents.get(source.to_lowercase().as_str()).copied();
            let power = part.connections.iter().map(|(node, source)| {
                let volts = match node.as_str() {
                    "0" => Some(0.0),
                    node => printed.voltages.get(node).copied(),
                };
                Some(volts? * current(source)?)
            });
            if let Some(power) = power.sum::<Option<f64>>() {
                point.powers.insert(part.reference.clone(), power);
            }
            let first = part.connections.first().filter(|_| part.one_current);
            if let Some(current) = first.and_then(|(_, source)| current(source)) {
                point.currents.insert(part.reference.clone(), current);
            }
        }
        point
    }
}

/// The file the analysis numbered `index` writes its curves to.
pub fn raw_name(index: usize) -> String {
    format!("analysis-{index}.raw")
}

/// A device with its two (or more) pins resolved to net names.
struct Device {
    /// SPICE device prefix: R, C, L, D, Q...
    prefix: &'static str,
    /// The designator part after the prefix, e.g. `1` for R1.
    name: String,
    /// The part's reference, e.g. `R1`.
    reference: String,
    /// The pin nets, in pin-number order.
    pins: Vec<String>,
    /// The value text, e.g. `10k`.
    value: String,
    /// Model name for diode/LED devices.
    model: Option<String>,
}

/// Emit a SPICE netlist for `netlist`, with the analyses appended.
///
/// The emitter is best-effort: symbols it cannot classify become comments,
/// not errors — a partially-emitted netlist still simulates the part that
/// did come out.
pub fn emit(netlist: &Netlist, analyses: &[AnalysisSpec]) -> Emitted {
    emit_with(netlist, "", analyses)
}

/// Like [`emit`], with the `.subckt` and `.model` blocks that parts name in
/// their `Sim.Name`. A part whose model is not in `models` is treated as if
/// it named none.
pub fn emit_with(netlist: &Netlist, models: &str, analyses: &[AnalysisSpec]) -> Emitted {
    let mut emitted = emit_inner(netlist, models, &Stimulus::default());
    if !analyses.is_empty() {
        let control = emit_analyses(&emitted.sources, &emitted.diodes, analyses);
        emitted.text.push_str(&control);
    }
    emitted.text.push_str(".end\n");
    emitted
}

/// The circuit while something happens to it, for `stop` seconds and with
/// steps of at most `step`. All its curves go to the file of analysis 0.
pub fn emit_over_time(netlist: &Netlist, models: &str, stimulus: &Stimulus, stop: f64, step: f64) -> Emitted {
    let mut emitted = emit_inner(netlist, models, stimulus);
    emitted.text.push_str(".control\nsave all");
    for (_, name) in &emitted.diodes {
        emitted.text.push_str(&format!(" @{}[id]", name.to_lowercase()));
    }
    let control = format!("\ntran {step:e} {stop:e} 0 {step:e}\nwrite {} all\nquit\n.endc\n.end\n", raw_name(0));
    emitted.text.push_str(&control);
    emitted
}

/// Lines of the deck for a contact between two nodes.
fn contact(name: &str, nodes: [&str; 2], steps: &[(f64, f64)]) -> String {
    let on = if value_at(steps, 0.0) > 0.5 { "ON" } else { "OFF" };
    format!("Vk_{name} k_{name} 0 {}\nSk_{name} {} {} k_{name} 0 CONTACT {on}\n", stairs(steps), nodes[0], nodes[1])
}

const CONTACT: &str = ".model CONTACT SW(VT=0.5 VH=0 RON=0.05 ROFF=1e9)\n";

/// Breaks or bridges a part with two ends, if the test does: `nodes` become
/// those that the part itself is on.
fn hurt(stimulus: &Stimulus, reference: &str, nodes: &mut [String], out: &mut String) {
    let tag = plain(reference);
    if nodes.len() != 2 {
        return;
    }
    if let Some(at) = stimulus.short.get(reference) {
        out.push_str(&contact(&format!("short_{tag}"), [&nodes[0], &nodes[1]], &[(0.0, 0.0), (*at, 1.0)]));
    }
    if let Some(at) = stimulus.open.get(reference) {
        let inside = format!("cut_{tag}");
        out.push_str(&contact(&format!("open_{tag}"), [&nodes[0], &inside], &[(0.0, 1.0), (*at, 0.0)]));
        nodes[0] = inside;
    }
}

/// The circuit itself, without its `.end`.
pub(crate) fn emit_inner(netlist: &Netlist, models: &str, stimulus: &Stimulus) -> Emitted {
    let mut out = String::new();
    out.push_str(&format!(
        "* circuitwright\n{}\n",
        OPTIONS
    ));

    // Node naming: a net's name if it has one, else n<k> per net index.
    let mut nodes: BTreeMap<String, String> = BTreeMap::new();
    let mut node_counter = 1usize;
    let node_of = |name: &str, counter: &mut usize, map: &mut BTreeMap<String, String>| -> String {
        if name == "0" || name == "GND" {
            return "0".to_string();
        }
        if let Some(n) = map.get(name) {
            return n.clone();
        }
        let n = format!("n{counter}");
        *counter += 1;
        map.insert(name.to_string(), n.clone());
        n
    };

    // Device emission: every symbol with at least two pins lands on nets.
    let mut devices: Vec<Device> = Vec::new();
    let mut sources: Vec<(String, String)> = Vec::new();
    let mut comments: Vec<String> = Vec::new();

    // The pins the netlist resolves, per symbol: a placed symbol's own
    // `pins` list is empty (the pins live on the nets), so the netlist's
    // resolved pins are the source of truth.
    let mut pins_by_symbol: BTreeMap<uuid::Uuid, Vec<PinRef>> = BTreeMap::new();
    for net in &netlist.nets {
        for pin in &net.pins {
            pins_by_symbol.entry(pin.symbol).or_default().push(pin.clone());
        }
    }

    let defined = defined(models);
    let mut modelled = Vec::new();
    let mut resistors: Vec<Resistor> = Vec::new();
    // A part that is not fitted leaves its place open.
    for symbol in netlist.symbols.iter().filter(|symbol| !symbol.dnp) {
        if let Some(model) = model_of(symbol, &defined) {
            let reference = symbol_ref(symbol);
            let mut connections = Vec::new();
            let mut inner = Vec::new();
            let mut ends = Vec::new();
            for (index, (number, _)) in model.pins.iter().enumerate() {
                let pin = PinRef { symbol: symbol.uuid, number: number.clone() };
                let net = net_of_pin(&pin, netlist);
                let tag = plain(&format!("{reference}_{}", index + 1));
                ends.push(match net {
                    Some(net) => node_of(&net, &mut node_counter, &mut nodes),
                    None => {
                        // On its own, but not without any way to ground,
                        // which ngspice cannot solve.
                        out.push_str(&format!("Rnc_{tag} nc_{tag} 0 1e12\n"));
                        format!("nc_{tag}")
                    }
                });
            }
            hurt(stimulus, &reference, &mut ends, &mut out);
            for (index, node) in ends.into_iter().enumerate() {
                let tag = plain(&format!("{reference}_{}", index + 1));
                out.push_str(&format!("Vs_{tag} {node} in_{tag} 0\n"));
                inner.push(format!("in_{tag}"));
                connections.push((node, format!("Vs_{tag}")));
            }
            let (letter, bulk) = match model.device.as_str() {
                "SUBCKT" => ('X', false),
                "D" => ('D', false),
                "NPN" | "PNP" => ('Q', false),
                "NJF" | "PJF" => ('J', false),
                "VDMOS" => ('M', false),
                // Drain, gate, source and bulk.
                _ => ('M', inner.len() == 3),
            };
            if bulk {
                inner.push(inner[2].clone());
            }
            let reference_plain = plain(&reference);
            let name = match reference_plain.starts_with(letter) && letter != 'X' {
                true => reference_plain,
                false => format!("{letter}{reference_plain}"),
            };
            out.push_str(&format!("{name} {} {}\n", inner.join(" "), model.name));
            let one_current = letter != 'X' || connections.len() == 2;
            modelled.push(Modelled { reference, one_current, connections });
            continue;
        }
        let Some(kind) = symbol_kind(symbol) else {
            continue; // passive without a recognised kind: handled below
        };
        let pins = symbol_pins(symbol, netlist, &pins_by_symbol);
        if pins.len() < 2 {
            comments.push(format!("* {} ({:?}) unconnected", symbol_ref(symbol), kind));
            continue;
        }
        let mut pin_nets: Vec<String> = pins
            .iter()
            .map(|p| {
                net_of_pin(p, netlist)
                    .map(|n| node_of(&n, &mut node_counter, &mut nodes))
                    .unwrap_or_else(|| "0".to_string())
            })
            .collect();
        let reference = symbol_ref(symbol);
        hurt(stimulus, &reference, &mut pin_nets, &mut out);
        let property = |name: &str| {
            symbol.properties.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
        };
        let value = property("Value").map(spice_value).unwrap_or_default();
        let ohms = property("Value")
            .and_then(|text| cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0)))
            .map(|value| value.scaled());
        let tag = plain(&reference);
        match kind {
            SymbolInstanceKind::Contact => {
                let rest = vec![(0.0, 0.0)];
                let steps = stimulus.contacts.get(&reference).unwrap_or(&rest);
                out.push_str(&contact(&tag, [&pin_nets[0], &pin_nets[1]], steps));
                continue;
            }
            SymbolInstanceKind::Potentiometer => {
                let (Some(ohms), true) = (ohms, pin_nets.len() == 3) else {
                    comments.push(format!("* {reference} has no resistance or not three pins"));
                    continue;
                };
                let stands = property("position").and_then(|text| {
                    cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0)).map(|value| value.scaled())
                });
                let rest = vec![(0.0, stands.unwrap_or(0.5))];
                let steps = stimulus.settings.get(&reference).unwrap_or(&rest);
                // Even at its end the wiper has some resistance.
                let half = |part: fn(f64) -> f64| -> Steps {
                    let of = |at: f64| ohms * part(at.clamp(0.0, 1.0)).max(1e-3);
                    steps.iter().map(|(time, at)| (*time, of(*at))).collect()
                };
                for (index, ohms) in [half(|at| at), half(|at| 1.0 - at)].into_iter().enumerate() {
                    let nodes = [pin_nets[index].clone(), pin_nets[index + 1].clone()];
                    out.push_str(&resistor(&format!("{tag}_{}", index + 1), &nodes, &ohms));
                    resistors.push(Resistor { reference: reference.clone(), nodes, ohms });
                }
                continue;
            }
            SymbolInstanceKind::Resistor => {
                let nodes = [pin_nets[0].clone(), pin_nets[1].clone()];
                if let Some(steps) = stimulus.settings.get(&reference) {
                    out.push_str(&resistor(&tag, &nodes, steps));
                    resistors.push(Resistor { reference, nodes, ohms: steps.clone() });
                    continue;
                }
                resistors.extend(ohms.map(|ohms| Resistor { reference, nodes, ohms: vec![(0.0, ohms)] }));
            }
            _ => {}
        }
        let dev = match kind {
            SymbolInstanceKind::Contact | SymbolInstanceKind::Potentiometer => continue,
            SymbolInstanceKind::Resistor => Device {
                prefix: "R",
                name: name_of(symbol, "R"),
                reference: symbol_ref(symbol),
                pins: pin_nets,
                value,
                model: None,
            },
            SymbolInstanceKind::Capacitor => Device {
                prefix: "C",
                name: name_of(symbol, "C"),
                reference: symbol_ref(symbol),
                pins: pin_nets,
                value,
                model: None,
            },
            SymbolInstanceKind::Inductor => Device {
                prefix: "L",
                name: name_of(symbol, "L"),
                reference: symbol_ref(symbol),
                pins: pin_nets,
                value,
                model: None,
            },
            // Pin 1 of a diode is its cathode, as KiCad has it; SPICE wants
            // the anode first.
            SymbolInstanceKind::Diode => Device {
                prefix: "D",
                name: name_of(symbol, "D"),
                reference: symbol_ref(symbol),
                pins: pin_nets.into_iter().rev().collect(),
                value: String::new(),
                model: Some("DSCHOTTKY".to_string()),
            },
            SymbolInstanceKind::Led => Device {
                prefix: "D",
                name: name_of(symbol, "D"),
                reference: symbol_ref(symbol),
                pins: pin_nets.into_iter().rev().collect(),
                value: String::new(),
                model: Some("DLED".to_string()),
            },
        };
        devices.push(dev);
    }

    // Devices first, then sources, then models, then the control block.
    for dev in &devices {
        match &dev.model {
            Some(model) => out.push_str(&format!(
                "{}{} {} {} {}\n",
                dev.prefix,
                dev.name,
                dev.pins[0],
                dev.pins[1],
                model
            )),
            None => out.push_str(&format!(
                "{}{} {} {} {}\n",
                dev.prefix,
                dev.name,
                dev.pins[0],
                dev.pins[1],
                dev.value
            )),
        }
    }

    // Power: a net with a supply symbol is a source of the voltage the
    // symbol states. A net named VCC/VDD or V<digits> without one is taken
    // for a 5V supply; everything else is left device-driven, for a source
    // on an internal net would short it to the rail.
    let supplies: BTreeMap<&str, Option<&str>> = netlist
        .symbols
        .iter()
        .filter(|symbol| symbol.lib_id.ends_with(":PWR_FLAG"))
        .filter_map(|symbol| {
            let property = |name: &str| {
                symbol.properties.iter().find(|p| p.name == name).map(|p| p.value.as_str())
            };
            Some((property("Value")?, property("Voltage")))
        })
        .collect();
    for (i, net) in netlist.nets.iter().enumerate() {
        let name = if net.name.is_empty() {
            format!("net{}", i)
        } else {
            net.name.clone()
        };
        if name == "GND" || name == "0" {
            // Ground is node 0 by definition; nothing to emit.
            continue;
        }
        let is_rail = name == "VCC" || name == "VDD"
            || supplies.contains_key(name.as_str())
            || (name.starts_with('V') && name[1..].chars().all(|c| c.is_ascii_digit()));
        if !is_rail {
            continue;
        }
        let node = node_of(&name, &mut node_counter, &mut nodes);
        let volts = supplies.get(name.as_str()).copied().flatten().unwrap_or("5");
        // An `ac` analysis needs one source to vary: the first supply.
        let varied = if sources.is_empty() { " AC 1" } else { "" };
        let source = source_name(&name);
        let usual = format!("DC {volts}{varied}");
        match stimulus.drives.get(&name) {
            Some(drives) => {
                let mut signals = vec![(0.0, usual)];
                signals.extend(drives.iter().map(|(at, signal)| (*at, signal.source(*at))));
                out.push_str(&driven(&plain(&name), &signals));
                // Without any resistance, and named as a supply is.
                out.push_str(&format!("{source} {node} drive_{} 0\n", plain(&name)));
            }
            None => out.push_str(&format!("{source} {node} 0 {usual}\n")),
        }
        sources.push((node, source));
    }
    for (net, drives) in &stimulus.drives {
        let node = node_of(net, &mut node_counter, &mut nodes);
        if node == "0" || sources.iter().any(|(supply, _)| *supply == node) {
            continue;
        }
        let tag = plain(net);
        let signals: Vec<_> = drives.iter().map(|(at, signal)| (*at, signal.source(*at))).collect();
        out.push_str(&driven(&tag, &signals));
        // Until the test drives it, the net is what the circuit makes it.
        let since = [(0.0, 0.0), (drives[0].0, 1.0)];
        out.push_str(&contact(&format!("drive_{tag}"), [&format!("drive_{tag}"), &node], &since));
    }
    for (index, pin) in stimulus.pins.iter().enumerate() {
        let node = node_of(&pin.net, &mut node_counter, &mut nodes);
        if node == "0" {
            continue;
        }
        let siemens: Steps = pin.ohms.iter().map(|(time, ohms)| (*time, 1.0 / ohms)).collect();
        out.push_str(&format!("Vpin_{index} pin_{index} 0 {}\nVpg_{index} pg_{index} 0 {}\n", stairs(&pin.volts), stairs(&siemens)));
        out.push_str(&format!("Bpin_{index} 0 {node} I=(v(pin_{index})-v({node}))*v(pg_{index})\nRpin_{index} {node} 0 1e9\n"));
    }
    if out.contains(" CONTACT ") {
        out.push_str(CONTACT);
    }

    for comment in &comments {
        out.push_str(comment);
        out.push('\n');
    }
    if devices.iter().any(|d| d.model.as_deref() == Some("DLED")) {
        // A red one: 1.8 V at 2 mA, 2 V at 20 mA.
        out.push_str(".model DLED D (IS=1e-18 N=2 RS=5)\n");
    }
    if devices.iter().any(|d| d.model.as_deref() == Some("DSCHOTTKY")) {
        out.push_str(".model DSCHOTTKY D (IS=1e-7 RS=0.1)\n");
    }

    out.push_str(models);
    if !models.is_empty() && !models.ends_with('\n') {
        out.push('\n');
    }

    let diodes = devices
        .iter()
        .filter(|device| device.model.is_some())
        .map(|device| (device.reference.clone(), format!("{}{}", device.prefix, device.name)))
        .collect();
    Emitted { text: out, nodes, sources, diodes, modelled, resistors }
}

/// Lines of the deck for a resistor whose ohms may change.
fn resistor(name: &str, nodes: &[String; 2], ohms: &[(f64, f64)]) -> String {
    let [a, b] = nodes;
    match ohms {
        [(_, ohms)] => format!("Rs_{name} {a} {b} {ohms:e}\n"),
        _ => format!("Vr_{name} r_{name} 0 {}\nBr_{name} {a} {b} I=V({a},{b})/V(r_{name})\n", stairs(ohms)),
    }
}

/// Lines of the deck that put one signal after the other on the node
/// `drive_<name>`.
fn driven(name: &str, signals: &[(f64, String)]) -> String {
    let mut out = String::new();
    let mut sum = Vec::new();
    for (index, (at, source)) in signals.iter().enumerate() {
        let next = signals.get(index + 1).map(|signal| signal.0);
        let mut turn = vec![(0.0, f64::from(u8::from(*at <= 0.0))), (*at, 1.0)];
        turn.extend(next.map(|next| (next, 0.0)));
        out.push_str(&format!("Vw_{name}_{index} w_{name}_{index} 0 {source}\n"));
        out.push_str(&format!("Vt_{name}_{index} t_{name}_{index} 0 {}\n", stairs(&turn)));
        sum.push(format!("V(w_{name}_{index})*V(t_{name}_{index})"));
    }
    out + &format!("Bw_{name} drive_{name} 0 V={}\n", sum.join("+"))
}

/// A part's value as ngspice reads it: `1M` and `4k7` mean something else
/// to it. What is no quantity stays as it is.
fn spice_value(text: &str) -> String {
    let value = cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0));
    value.map_or_else(|| text.to_string(), |value| value.spice())
}

/// The SPICE name of a supply's source: a net name may hold anything.
fn source_name(net: &str) -> String {
    format!("V_{}", plain(net))
}

/// A name with nothing in it that means something to ngspice.
pub(crate) fn plain(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '_' }).collect()
}

/// The model a part names in the fields KiCad has for it.
struct PartModel {
    /// `SUBCKT`, or a device such as `NPN`.
    device: String,
    name: String,
    /// Pin numbers and the model's connections, in the model's order.
    pins: Vec<(String, String)>,
}

fn model_of(symbol: &SymbolInstance, defined: &BTreeSet<String>) -> Option<PartModel> {
    let field = |name: &str| symbol.properties.iter().find(|p| p.name == name).map(|p| &p.value);
    let name = field("Sim.Name").filter(|name| defined.contains(&name.to_lowercase()))?;
    let pins = field("Sim.Pins")?.split_whitespace().filter_map(|pin| pin.split_once('='));
    Some(PartModel {
        device: field("Sim.Device")?.clone(),
        name: name.clone(),
        pins: pins.map(|(number, name)| (number.to_string(), name.to_string())).collect(),
    })
}

/// The names of the models in `text`, in lower case.
fn defined(text: &str) -> BTreeSet<String> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let first = words.next()?.to_lowercase();
            [".subckt", ".model"].contains(&first.as_str()).then(|| words.next())?
        })
        .map(str::to_lowercase)
        .collect()
}

/// The `.control` block for the requested analyses. `op` prints its values;
/// the others each write a file, named by [`raw_name`]. An unsupported kind
/// becomes a comment.
fn emit_analyses(
    sources: &[(String, String)],
    diodes: &[(String, String)],
    analyses: &[AnalysisSpec],
) -> String {
    let mut out = String::from(".control\n");
    for (index, spec) in analyses.iter().enumerate() {
        let command = match spec.kind.as_str() {
            "op" => {
                // `save all` keeps the operating point of every node so the
                // `print all` that follows prints node voltages, not just
                // simulation parameters.
                out.push_str("save all\nop\nprint all\n");
                for (_, name) in diodes {
                    out.push_str(&format!("print @{}[id]\n", name.to_lowercase()));
                }
                continue;
            }
            "tran" => {
                let (step, stop) = tran_sweep(&spec.params);
                format!("tran {step} {stop}")
            }
            "ac" => {
                let (dec, start, stop) = dec_sweep(&spec.params, 10.0, 1.0, 1e6);
                format!("ac dec {dec} {start} {stop}")
            }
            "dc" => {
                // The source is named by itself or by its net; the first
                // supply when it is not named.
                let wanted = spec.dc_source();
                let named = |source: &&(String, String)| {
                    wanted.is_some_and(|name| source.1 == name || source.1 == source_name(name))
                };
                let Some((_, source)) = sources.iter().find(named).or_else(|| sources.first())
                else {
                    out.push_str("* analysis dc has no supply to vary\n");
                    continue;
                };
                let (start, stop, step) = sweep3(&spec.params, 0.0, 5.0, 0.1);
                format!("dc {source} {start} {stop} {step}")
            }
            other => {
                out.push_str(&format!("* analysis {other} not yet supported\n"));
                continue;
            }
        };
        out.push_str(&format!("{command}\nwrite {} all\n", raw_name(index)));
    }
    out.push_str("quit\n.endc\n");
    out
}

/// The step and the stop time of a `tran`: `1u 1m`, only the stop time, or
/// by name, `t0 = 0  t1 = 2m  steps = 1000`.
fn tran_sweep(params: &[(String, Vec<String>)]) -> (String, String) {
    let named = |names: &[&str]| {
        let param = params.iter().find(|(key, _)| names.contains(&key.as_str()))?;
        param.1.first().cloned()
    };
    let steps = |stop: &str, count: f64| match spice_num(stop) {
        Ok(stop) if count >= 1.0 => format!("{:e}", stop / count),
        _ => "1u".to_string(),
    };
    if let Some(stop) = named(&["t1", "stop"]) {
        let count = named(&["steps"]).and_then(|count| spice_num(&count).ok()).unwrap_or(1000.0);
        let step = named(&["step"]).unwrap_or_else(|| steps(&stop, count));
        return (step, stop);
    }
    // The user's own text is kept: ngspice understands its suffixes.
    let values: Vec<&String> = params.iter().flat_map(|(_, values)| values).collect();
    match values.as_slice() {
        [] => ("1u".into(), "1m".into()),
        [stop] => (steps(stop, 1000.0), (*stop).clone()),
        [step, stop, ..] => ((*step).clone(), (*stop).clone()),
    }
}

/// Parse a SPICE-style number with an optional scale suffix (`1u`, `10k`,
/// `2.5m`, `1e-3`). Returns the value in base units.
fn spice_num(s: &str) -> Result<f64, String> {
    let s = s.trim();
    // `3e0` is a number too: its `e` is no unit.
    if let Ok(number) = s.parse::<f64>() {
        return Ok(number);
    }
    let split = s.find(|c: char| c.is_alphabetic()).unwrap_or(s.len());
    let (num, suffix) = (&s[..split], &s[split..]);
    let base: f64 = num.parse().map_err(|e| format!("{e}"))?;
    // A unit may follow the prefix: `10kHz`.
    let lower = suffix.to_ascii_lowercase();
    let prefix = ["hz", "ohm", "v", "s", "a"]
        .iter()
        .find_map(|unit| lower.strip_suffix(unit))
        .unwrap_or(&lower);
    let scale = match prefix {
        "" => 1.0,
        "k" => 1e3,
        "m" => 1e-3,
        "u" => 1e-6,
        "n" => 1e-9,
        "p" => 1e-12,
        "meg" => 1e6,
        "g" => 1e9,
        _ => return Err(format!("unknown SPICE suffix {suffix:?}")),
    };
    Ok(base * scale)
}

fn dec_sweep(params: &[(String, Vec<String>)], default: f64, s: f64, e: f64) -> (String, String, String) {
    let vals: Vec<f64> = params
        .iter()
        .flat_map(|(_, v)| v.iter().filter_map(|x| spice_num(x).ok()))
        .collect();
    match vals.len() {
        0 => (format!("{}", default), format!("{s}"), format!("{e}")),
        1 => (format!("{}", vals[0]), format!("{s}"), format!("{e}")),
        2 => (format!("{default}"), format!("{}", vals[0]), format!("{}", vals[1])),
        _ => (
            format!("{}", vals[0]),
            format!("{}", vals[1]),
            format!("{}", vals[2]),
        ),
    }
}

fn sweep3(params: &[(String, Vec<String>)], s: f64, e: f64, st: f64) -> (String, String, String) {
    let vals: Vec<f64> = params
        .iter()
        .flat_map(|(_, v)| v.iter().filter_map(|x| spice_num(x).ok()))
        .collect();
    match vals.len() {
        0 => (format!("{s}"), format!("{e}"), format!("{st}")),
        1 => (format!("{}", vals[0]), format!("{e}"), format!("{st}")),
        2 => (format!("{}", vals[0]), format!("{}", vals[1]), format!("{st}")),
        _ => (
            format!("{}", vals[0]),
            format!("{}", vals[1]),
            format!("{}", vals[2]),
        ),
    }
}

/// The designator part of a symbol's name, after stripping the R/C/L prefix.
fn name_of(symbol: &SymbolInstance, prefix: &str) -> String {
    let reference = symbol
        .properties
        .iter()
        .find(|p| p.name == "Reference")
        .map(|p| p.value.clone())
        .unwrap_or_else(|| symbol.uuid.to_string());
    reference
        .strip_prefix(prefix)
        .unwrap_or(&reference)
        .to_string()
}

/// The reference designator of a symbol, for comments.
fn symbol_ref(symbol: &SymbolInstance) -> String {
    symbol
        .properties
        .iter()
        .find(|p| p.name == "Reference")
        .map(|p| p.value.clone())
        .unwrap_or_else(|| symbol.uuid.to_string())
}

/// The pins the netlist resolved for a symbol, in pin-number order. The
/// symbol's own `pins` list is empty for a placed symbol — the pins live on
/// the nets — so the netlist's resolved pins are the source of truth.
fn symbol_pins(
    symbol: &SymbolInstance,
    _netlist: &Netlist,
    pins_by_symbol: &BTreeMap<uuid::Uuid, Vec<PinRef>>,
) -> Vec<PinRef> {
    let mut pins = pins_by_symbol.get(&symbol.uuid).cloned().unwrap_or_default();
    pins.sort_by(|a, b| a.number.cmp(&b.number));
    pins
}

/// The net name a pin belongs to, by searching the netlist for the pin.
fn net_of_pin(pin: &PinRef, netlist: &Netlist) -> Option<String> {
    netlist
        .nets
        .iter()
        .find(|net| net.pins.iter().any(|p| p.symbol == pin.symbol && p.number == pin.number))
        .map(|net| {
            if net.name.is_empty() {
                // Unnamed nets get the auto-generated name; the node naming
                // above still keys them off it, so this is consistent.
                net.name.clone()
            } else {
                net.name.clone()
            }
        })
}

/// Classify a symbol by its seeded lib_id.
fn symbol_kind(symbol: &SymbolInstance) -> Option<SymbolInstanceKind> {
    SymbolInstanceKind::from_lib_id(&symbol.lib_id)
}

/// The parts of a circuit that have no model, by reference: a simulation
/// goes on as if they were not there. Connectors have nothing to simulate.
pub fn not_simulated(netlist: &Netlist) -> Vec<String> {
    not_simulated_with(netlist, "")
}

/// Like [`not_simulated`], when there are `models`.
pub fn not_simulated_with(netlist: &Netlist, models: &str) -> Vec<String> {
    let defined = defined(models);
    let left_out = |symbol: &&SymbolInstance| {
        let id = symbol.lib_id.rsplit(':').next().unwrap_or_default();
        !symbol.dnp
            && symbol_kind(symbol).is_none()
            && model_of(symbol, &defined).is_none()
            && !["GND", "PWR_FLAG"].contains(&id)
            && !id.starts_with("Conn_")
    };
    netlist.symbols.iter().filter(left_out).map(symbol_ref).collect()
}

/// The kinds the emitter recognises, mapped from the seeded lib_ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SymbolInstanceKind {
    Resistor,
    Capacitor,
    Inductor,
    Diode,
    Led,
    /// A button or a switch with two ends, open unless a test closes it.
    Contact,
    Potentiometer,
}

impl SymbolInstanceKind {
    /// Classify by seeded lib_id (`elec-seed:R` and friends).
    pub fn from_lib_id(lib_id: &str) -> Option<Self> {
        let id = lib_id.rsplit(':').next().unwrap_or(lib_id);
        match id {
            "R" => Some(Self::Resistor),
            "C" => Some(Self::Capacitor),
            "L" => Some(Self::Inductor),
            "D_Schottky" | "D" => Some(Self::Diode),
            "LED" => Some(Self::Led),
            "SW_Push" | "SW_SPST" => Some(Self::Contact),
            "R_Potentiometer" => Some(Self::Potentiometer),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal netlist: R1 from n1 to 0, R2 from n1 to n2, source at n1.
    fn divider() -> Netlist {
        let mut list = cw_netlist::Netlist {
            symbols: Vec::new(),
            nets: Vec::new(),
            unconnected: Vec::new(),
        };
        // Symbols + pins: the emitter reads symbol pins through symbol_pins,
        // which reads the symbol itself, so build two resistors.
        use cw_core::geometry::{Millimetres, Point};
        use cw_core::geometry::Placement;
        let mut r1 = SymbolInstance::new(
            "elec-seed:R",
            Placement {
                position: Point { x: Millimetres(0.0), y: Millimetres(0.0) },
                rotation: Default::default(),
                mirror: None,
            },
        );
        r1.properties.push(cw_core::schematic::Property {
            name: "Reference".into(),
            value: "R1".into(),
            hidden: false,
        });
        r1.properties.push(cw_core::schematic::Property {
            name: "Value".into(),
            value: "10k".into(),
            hidden: false,
        });
        r1.pins.push(cw_core::schematic::PinInstance::new("1"));
        r1.pins.push(cw_core::schematic::PinInstance::new("2"));
        let r1_uuid = r1.uuid;
        let mut r2 = r1.clone();
        r2.uuid = uuid::Uuid::new_v4();
        r2.properties[0].value = "R2".into();
        r2.properties[1].value = "20k".into();
        list.symbols.push(r1);
        list.symbols.push(r2);
        // Nets: n1 (R1.1, R2.1, source), 0 (R1.2), n2 (R2.2).
        let uuid = r1_uuid;
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![
                cw_netlist::PinRef { symbol: uuid, number: "1".into() },
                cw_netlist::PinRef { symbol: list.symbols[1].uuid, number: "1".into() },
            ],
            name: "n1".into(),
        });
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![cw_netlist::PinRef { symbol: uuid, number: "2".into() }],
            name: "GND".into(),
        });
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![cw_netlist::PinRef {
                symbol: list.symbols[1].uuid,
                number: "2".into(),
            }],
            name: "n2".into(),
        });
        list
    }

    /// Divider with a named VCC net: R1 VCC→n2, R2 n2→GND, VCC net source.
    fn divider_with_vcc() -> Netlist {
        let mut list = cw_netlist::Netlist {
            symbols: Vec::new(),
            nets: Vec::new(),
            unconnected: Vec::new(),
        };
        use cw_core::geometry::{Millimetres, Point, Placement};
        let mut r1 = SymbolInstance::new(
            "elec-seed:R",
            Placement {
                position: Point { x: Millimetres(0.0), y: Millimetres(0.0) },
                rotation: Default::default(),
                mirror: None,
            },
        );
        r1.properties.push(cw_core::schematic::Property {
            name: "Reference".into(),
            value: "R1".into(),
            hidden: false,
        });
        r1.properties.push(cw_core::schematic::Property {
            name: "Value".into(),
            value: "10k".into(),
            hidden: false,
        });
        r1.pins.push(cw_core::schematic::PinInstance::new("1"));
        r1.pins.push(cw_core::schematic::PinInstance::new("2"));
        let r1_uuid = r1.uuid;
        let mut r2 = r1.clone();
        r2.uuid = uuid::Uuid::new_v4();
        r2.properties[0].value = "R2".into();
        r2.properties[1].value = "20k".into();
        list.symbols.push(r1);
        list.symbols.push(r2);
        // Nets: VCC (R1.1 + source), n2 (R1.2 + R2.1), GND (R2.2).
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![cw_netlist::PinRef { symbol: r1_uuid, number: "1".into() }],
            name: "VCC".into(),
        });
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![
                cw_netlist::PinRef { symbol: r1_uuid, number: "2".into() },
                cw_netlist::PinRef { symbol: list.symbols[1].uuid, number: "1".into() },
            ],
            name: "n2".into(),
        });
        list.nets.push(cw_netlist::Net {
            items: Vec::new(),
            pins: vec![cw_netlist::PinRef { symbol: list.symbols[1].uuid, number: "2".into() }],
            name: "GND".into(),
        });
        list
    }

    #[test]
    fn a_part_that_is_not_fitted_is_left_out() {
        let mut list = divider();
        list.symbols[1].dnp = true;
        let emitted = emit(&list, &[]);
        assert!(emitted.text.contains("R1 n1 0 10k") && !emitted.text.contains("R2 "), "{}", emitted.text);
        list.symbols[1].lib_id = "elec-seed:unknown".into();
        assert_eq!(not_simulated(&list), [""; 0]);
    }

    #[test]
    fn emits_devices_and_ground() {
        let list = divider();
        let emitted = emit(&list, &[]);
        assert!(emitted.text.contains("R1 n1 0 10k"), "{}", emitted.text);
        assert!(emitted.text.contains("R2 n1 n2 20k"), "{}", emitted.text);
        assert!(emitted.text.contains(OPTIONS), "{}", emitted.text);
    }

    /// A divider with a named VCC net: R1 from VCC to n2, R2 from n2 to GND.
    /// The input net must get a 5V source so the op point is solvable.
    #[test]
    fn divider_with_source_net_emits_supply() {
        let list = divider_with_vcc();
        let emitted = emit(&list, &[]);
        assert!(emitted.text.contains("R1 n1 n2 10k"), "{}", emitted.text);
        assert!(emitted.text.contains("R2 n2 0 20k"), "{}", emitted.text);
        assert!(emitted.text.contains("V_VCC n1 0 DC 5"), "{}", emitted.text);
    }

    #[test]
    fn op_analysis_emits_control_block() {
        let list = divider();
        let emitted = emit(&list, &[AnalysisSpec::new("op")]);
        assert!(emitted.text.contains(".control"), "{}", emitted.text);
        assert!(emitted.text.contains("op\n"), "{}", emitted.text);
        assert!(emitted.text.contains("print all"), "{}", emitted.text);
        assert!(emitted.text.contains("quit"), "{}", emitted.text);
        assert!(emitted.text.contains(".endc"), "{}", emitted.text);
    }

    #[test]
    fn tran_analysis_emits_sweep() {
        let list = divider();
        let emitted = emit(&list, &[AnalysisSpec::new("tran").param("t", vec!["1u".into(), "1m".into()])]);
        assert!(emitted.text.contains("tran 1u 1m"), "{}", emitted.text);
    }

    #[test]
    fn a_transient_takes_its_times_by_place_or_by_name() {
        let sweep = |params: &[(&str, &[&str])]| {
            let params: Vec<(String, Vec<String>)> = params
                .iter()
                .map(|(k, v)| (k.to_string(), v.iter().map(|v| v.to_string()).collect()))
                .collect();
            tran_sweep(&params)
        };
        assert_eq!(sweep(&[("t", &["1u", "1m"])]), ("1u".into(), "1m".into()));
        let (step, stop) = sweep(&[("t0", &["0"]), ("t1", &["2m"]), ("steps", &["1000"])]);
        assert_eq!((spice_num(&step).is_ok() || step.contains('e'), stop.as_str()), (true, "2m"));
        assert!((step.parse::<f64>().unwrap() - 2e-6).abs() < 1e-12);
        assert_eq!(sweep(&[]).1, "1m");
        // As the language writes 3 s: a thousand steps, not three million.
        assert_eq!(sweep(&[("t", &["3e0"])]), ("3e-3".into(), "3e0".into()));
        assert_eq!(sweep(&[("t", &["2.5e-3"])]).0, "2.5e-6");
    }

    #[test]
    fn a_sweep_of_two_frequencies_is_from_one_to_the_other() {
        let params = [("t".to_string(), vec!["10Hz".to_string(), "10kHz".to_string()])];
        assert_eq!(dec_sweep(&params, 10.0, 1.0, 1e6), ("10".into(), "10".into(), "10000".into()));
    }

    #[test]
    fn a_sweep_takes_numbers_as_the_language_writes_them() {
        let params = |values: [&str; 3]| [("t".to_string(), values.map(String::from).to_vec())];
        let ac = dec_sweep(&params(["2e1", "1e1", "1e4"]), 10.0, 1.0, 1e6);
        assert_eq!(ac, ("20".into(), "10".into(), "10000".into()));
        let dc = sweep3(&params(["-1e0", "3.3e0", "1e-1"]), 0.0, 5.0, 0.1);
        assert_eq!(dc, ("-1".into(), "3.3".into(), "0.1".into()));
        assert_eq!((spice_num("1meg"), spice_num("10kHz"), spice_num("2E3")), (Ok(1e6), Ok(1e4), Ok(2e3)));
    }

    #[test]
    fn unsupported_analysis_is_a_comment() {
        let list = divider();
        let emitted = emit(&list, &[AnalysisSpec::new("noise")]);
        assert!(emitted.text.contains("* analysis noise"), "{}", emitted.text);
    }

    #[test]
    fn values_mean_to_ngspice_what_they_mean_on_the_sheet() {
        let mut netlist = divider();
        netlist.symbols[0].properties[1].value = "1M".into();
        netlist.symbols[1].properties[1].value = "4k7".into();
        let text = emit(&netlist, &[]).text;
        let value = |part: &str| {
            let line = text.lines().find(|line| line.starts_with(part)).expect("emitted");
            line.split(' ').next_back().unwrap().to_string()
        };
        assert_eq!((value("R1"), value("R2")), ("1e6".into(), "4.7e3".into()));
    }

    /// Gives a part the fields that name its model.
    fn with_model(symbol: &mut SymbolInstance, device: &str, name: &str, pins: &str) {
        for (field, value) in [("Sim.Device", device), ("Sim.Name", name), ("Sim.Pins", pins)] {
            symbol.properties.push(cw_core::schematic::Property {
                name: field.into(),
                value: value.into(),
                hidden: true,
            });
        }
    }

    #[test]
    fn a_part_with_a_model_becomes_what_the_model_is() {
        let models = ".subckt buf in out sense\nR1 in out 1\n.ends\n.MODEL N1 NMOS(VTO=2)\n";
        let mut netlist = divider();
        netlist.symbols[1].lib_id = "elec-part:buf".into();
        netlist.symbols[1].properties[0].value = "U2".into();
        with_model(&mut netlist.symbols[1], "SUBCKT", "buf", "2=in 1=out 5=sense");
        let emitted = emit_with(&netlist, models, &[]);
        let line = emitted.text.lines().find(|line| line.starts_with('X')).expect("an instance");
        let words: Vec<&str> = line.split(' ').collect();
        assert_eq!((words[0], words[4]), ("XU2", "buf"), "{}", emitted.text);
        // Each connection is reached through a source that measures it.
        let node = |inner: &str| {
            let to = |line: &&str| line.starts_with("Vs_") && line.split(' ').nth(2) == Some(inner);
            emitted.text.lines().find(to).unwrap().split(' ').nth(1).unwrap().to_string()
        };
        assert_eq!(node(words[1]), emitted.nodes["n2"]);
        assert_eq!(node(words[2]), emitted.nodes["n1"]);
        // A pin that is on no net is alone, not on ground.
        assert!(![emitted.nodes["n1"].as_str(), "0"].contains(&node(words[3]).as_str()));
        assert!(emitted.text.contains(models.trim()), "{}", emitted.text);
        assert_eq!(not_simulated_with(&netlist, models), Vec::<String>::new());
        assert_eq!(not_simulated(&netlist), ["U2"], "the model has to be there");

        // A MOSFET without a pin for its bulk has it at its source.
        let mut netlist = divider();
        with_model(&mut netlist.symbols[1], "NMOS", "N1", "1=D 2=G 2=S");
        let text = emit_with(&netlist, models, &[]).text;
        let line = text.lines().find(|line| line.starts_with("MR2 ")).expect("a MOSFET");
        let words: Vec<&str> = line.split(' ').collect();
        assert_eq!((words[3], words[5]), (words[4], "N1"), "{line}");
    }

    #[test]
    fn a_modelled_parts_power_is_what_flows_into_it() {
        let mut netlist = divider();
        with_model(&mut netlist.symbols[1], "SUBCKT", "x", "1=a 2=b");
        let emitted = emit_with(&netlist, ".subckt x a b\nR1 a b 1k\n.ends\n", &[]);
        let (n1, n2) = (&emitted.nodes["n1"], &emitted.nodes["n2"]);
        let said = format!("{n1} = 5.0\n{n2} = 2.0\nvs_r2_1#branch = 3e-3\nvs_r2_2#branch = -3e-3\n");
        let point = emitted.op_point(&said);
        assert!((point.powers["R2"] - 9e-3).abs() < 1e-12, "{point:?}");
        assert!((point.currents["R2"] - 3e-3).abs() < 1e-12);
    }

    #[test]
    fn parts_without_a_model_are_told() {
        let mut netlist = divider();
        assert_eq!(not_simulated(&netlist), Vec::<String>::new());
        netlist.symbols[1].lib_id = "elec-part:ne555".into();
        assert_eq!(not_simulated(&netlist), ["R2"]);
    }
}
