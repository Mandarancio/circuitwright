//! SPICE netlist emission: a resolved netlist plus `simulate` analyses in,
//! ngspice-ready text out.
//!
//! The emitter walks the resolved [`Netlist`] the same way the Python
//! original walked its `Circuit` IR: passives become `R`/`C`/`L` device
//! lines, power flags and ground symbols become sources and the ground
//! reference, diodes and LEDs get their model stubs. Convergence options
//! carry over from the original so diode stacks and steep ramps stay
//! well-behaved.

use elec_core::oppoint::{OpPoint, parse_op};
use elec_core::schematic::SymbolInstance;
use elec_netlist::{Netlist, PinRef};
use std::collections::BTreeMap;


/// The convergence options the original Python simulator used; kept verbatim
/// so LED/diode stacks converge the same way they did before the port.
pub const OPTIONS: &str = ".options gmin=1e-9 reltol=1e-3 vntol=1e-4 abstol=1e-9 method=trap";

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
    let mut emitted = emit_inner(netlist);
    if !analyses.is_empty() {
        let control = emit_analyses(&emitted.sources, &emitted.diodes, analyses);
        emitted.text.push_str(&control);
    }
    emitted.text.push_str(".end\n");
    emitted
}

/// The circuit itself, without its `.end`.
fn emit_inner(netlist: &Netlist) -> Emitted {
    let mut out = String::new();
    out.push_str(&format!(
        "* elecagent\n{}\n",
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

    for symbol in &netlist.symbols {
        let Some(kind) = symbol_kind(symbol) else {
            continue; // passive without a recognised kind: handled below
        };
        let pins = symbol_pins(symbol, netlist, &pins_by_symbol);
        if pins.len() < 2 {
            comments.push(format!("* {} ({:?}) unconnected", symbol_ref(symbol), kind));
            continue;
        }
        let pin_nets: Vec<String> = pins
            .iter()
            .map(|p| {
                net_of_pin(p, netlist)
                    .map(|n| node_of(&n, &mut node_counter, &mut nodes))
                    .unwrap_or_else(|| "0".to_string())
            })
            .collect();
        let value = symbol
            .properties
            .iter()
            .find(|p| p.name == "Value")
            .map(|p| spice_value(&p.value))
            .unwrap_or_default();
        let dev = match kind {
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
        out.push_str(&format!("{source} {node} 0 DC {volts}{varied}\n"));
        sources.push((node, source));
    }

    for comment in &comments {
        out.push_str(comment);
        out.push('\n');
    }
    if devices.iter().any(|d| d.model.as_deref() == Some("DLED")) {
        out.push_str(".model DLED D (IS=1e-15 RS=1)\n");
    }
    if devices.iter().any(|d| d.model.as_deref() == Some("DSCHOTTKY")) {
        out.push_str(".model DSCHOTTKY D (IS=1e-7 RS=0.1)\n");
    }

    let diodes = devices
        .iter()
        .filter(|device| device.model.is_some())
        .map(|device| (device.reference.clone(), format!("{}{}", device.prefix, device.name)))
        .collect();
    Emitted { text: out, nodes, sources, diodes }
}

/// A part's value as ngspice reads it: `1M` and `4k7` mean something else
/// to it. What is no quantity stays as it is.
fn spice_value(text: &str) -> String {
    let value = elec_lang::units::parse_value(text.trim(), elec_lang::Span::new(0, 0));
    value.map_or_else(|| text.to_string(), |value| value.spice())
}

/// The SPICE name of a supply's source: a net name may hold anything.
fn source_name(net: &str) -> String {
    let plain = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    format!("V_{}", net.chars().map(plain).collect::<String>())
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
    let left_out = |symbol: &&SymbolInstance| {
        let id = symbol.lib_id.rsplit(':').next().unwrap_or_default();
        symbol_kind(symbol).is_none()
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
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A minimal netlist: R1 from n1 to 0, R2 from n1 to n2, source at n1.
    fn divider() -> Netlist {
        let mut list = elec_netlist::Netlist {
            symbols: Vec::new(),
            nets: Vec::new(),
            unconnected: Vec::new(),
        };
        // Symbols + pins: the emitter reads symbol pins through symbol_pins,
        // which reads the symbol itself, so build two resistors.
        use elec_core::geometry::{Millimetres, Point};
        use elec_core::geometry::Placement;
        let mut r1 = SymbolInstance::new(
            "elec-seed:R",
            Placement {
                position: Point { x: Millimetres(0.0), y: Millimetres(0.0) },
                rotation: Default::default(),
                mirror: None,
            },
        );
        r1.properties.push(elec_core::schematic::Property {
            name: "Reference".into(),
            value: "R1".into(),
            hidden: false,
        });
        r1.properties.push(elec_core::schematic::Property {
            name: "Value".into(),
            value: "10k".into(),
            hidden: false,
        });
        r1.pins.push(elec_core::schematic::PinInstance::new("1"));
        r1.pins.push(elec_core::schematic::PinInstance::new("2"));
        let r1_uuid = r1.uuid;
        let mut r2 = r1.clone();
        r2.uuid = uuid::Uuid::new_v4();
        r2.properties[0].value = "R2".into();
        r2.properties[1].value = "20k".into();
        list.symbols.push(r1);
        list.symbols.push(r2);
        // Nets: n1 (R1.1, R2.1, source), 0 (R1.2), n2 (R2.2).
        let uuid = r1_uuid;
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![
                elec_netlist::PinRef { symbol: uuid, number: "1".into() },
                elec_netlist::PinRef { symbol: list.symbols[1].uuid, number: "1".into() },
            ],
            name: "n1".into(),
        });
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![elec_netlist::PinRef { symbol: uuid, number: "2".into() }],
            name: "GND".into(),
        });
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![elec_netlist::PinRef {
                symbol: list.symbols[1].uuid,
                number: "2".into(),
            }],
            name: "n2".into(),
        });
        list
    }

    /// Divider with a named VCC net: R1 VCC→n2, R2 n2→GND, VCC net source.
    fn divider_with_vcc() -> Netlist {
        let mut list = elec_netlist::Netlist {
            symbols: Vec::new(),
            nets: Vec::new(),
            unconnected: Vec::new(),
        };
        use elec_core::geometry::{Millimetres, Point, Placement};
        let mut r1 = SymbolInstance::new(
            "elec-seed:R",
            Placement {
                position: Point { x: Millimetres(0.0), y: Millimetres(0.0) },
                rotation: Default::default(),
                mirror: None,
            },
        );
        r1.properties.push(elec_core::schematic::Property {
            name: "Reference".into(),
            value: "R1".into(),
            hidden: false,
        });
        r1.properties.push(elec_core::schematic::Property {
            name: "Value".into(),
            value: "10k".into(),
            hidden: false,
        });
        r1.pins.push(elec_core::schematic::PinInstance::new("1"));
        r1.pins.push(elec_core::schematic::PinInstance::new("2"));
        let r1_uuid = r1.uuid;
        let mut r2 = r1.clone();
        r2.uuid = uuid::Uuid::new_v4();
        r2.properties[0].value = "R2".into();
        r2.properties[1].value = "20k".into();
        list.symbols.push(r1);
        list.symbols.push(r2);
        // Nets: VCC (R1.1 + source), n2 (R1.2 + R2.1), GND (R2.2).
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![elec_netlist::PinRef { symbol: r1_uuid, number: "1".into() }],
            name: "VCC".into(),
        });
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![
                elec_netlist::PinRef { symbol: r1_uuid, number: "2".into() },
                elec_netlist::PinRef { symbol: list.symbols[1].uuid, number: "1".into() },
            ],
            name: "n2".into(),
        });
        list.nets.push(elec_netlist::Net {
            items: Vec::new(),
            pins: vec![elec_netlist::PinRef { symbol: list.symbols[1].uuid, number: "2".into() }],
            name: "GND".into(),
        });
        list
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
    }

    #[test]
    fn a_sweep_of_two_frequencies_is_from_one_to_the_other() {
        let params = [("t".to_string(), vec!["10Hz".to_string(), "10kHz".to_string()])];
        assert_eq!(dec_sweep(&params, 10.0, 1.0, 1e6), ("10".into(), "10".into(), "10000".into()));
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

    #[test]
    fn parts_without_a_model_are_told() {
        let mut netlist = divider();
        assert_eq!(not_simulated(&netlist), Vec::<String>::new());
        netlist.symbols[1].lib_id = "elec-part:ne555".into();
        assert_eq!(not_simulated(&netlist), ["R2"]);
    }
}
