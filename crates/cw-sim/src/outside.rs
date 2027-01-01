//! The circuit for an ngspice that something outside drives while it runs:
//! firmware on its pins, a hand on its buttons. What may change is a source
//! whose voltage is asked for at each step.

use std::collections::BTreeMap;

use cw_netlist::Netlist;

use crate::spice::{SymbolInstanceKind, emit_inner, plain};
use crate::stimulus::{PinSource, Signal, Steps, Stimulus};

/// What may change, besides contacts and potentiometers, which all may.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Loose {
    /// Resistors whose ohms are set.
    pub settings: Vec<String>,
    /// Nets that are driven.
    pub drives: Vec<String>,
    /// Parts that break, or are bridged.
    pub open: Vec<String>,
    pub short: Vec<String>,
    /// The net of each pin that runs a program.
    pub pins: Vec<String>,
}

/// A change from outside.
#[derive(Debug, Clone, PartialEq)]
pub enum Move<'a> {
    Contact(&'a str, bool),
    /// The ohms of a resistor, or where a potentiometer stands.
    Set(&'a str, f64),
    Drive(&'a str, f64),
    Open(&'a str),
    Short(&'a str),
    /// The pin of that number in [`Loose::pins`]: its volts and ohms, or none
    /// when it does nothing.
    Pin(usize, Option<(f64, f64)>),
}

/// The deck, without an analysis.
#[derive(Debug, Clone, PartialEq)]
pub struct Outside {
    pub text: String,
    /// The node of each net.
    pub nodes: BTreeMap<String, String>,
    /// The sources that are asked for, in small letters as ngspice says them,
    /// and their volts at the start.
    pub sources: BTreeMap<String, f64>,
    /// The whole track of each potentiometer, in ohms.
    tracks: BTreeMap<String, f64>,
}

const NOTHING: f64 = 1e-12;
/// Even at its end the wiper of a potentiometer has some resistance.
const END: f64 = 1e-3;

fn quantity(text: &str) -> Option<f64> {
    cw_lang::units::parse_value(text.trim(), cw_lang::Span::new(0, 0)).map(|value| value.scaled())
}

impl Outside {
    pub fn new(netlist: &Netlist, models: &str, loose: &Loose) -> Outside {
        let mut stimulus = Stimulus::default();
        // Two steps make a part one that changes.
        let changes = |value: f64| -> Steps { vec![(0.0, value), (1e9, value)] };
        let mut start = BTreeMap::new();
        let mut tracks = BTreeMap::new();
        for symbol in netlist.symbols.iter().filter(|symbol| !symbol.dnp) {
            let property = |name: &str| {
                symbol.properties.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| p.value.as_str())
            };
            let (Some(reference), Some(kind)) = (property("Reference"), SymbolInstanceKind::from_lib_id(&symbol.lib_id)) else {
                continue;
            };
            let (tag, value) = (plain(reference).to_lowercase(), property("Value").and_then(quantity));
            match (kind, value) {
                (SymbolInstanceKind::Contact, _) => {
                    start.insert(format!("vk_{tag}"), 0.0);
                }
                (SymbolInstanceKind::Potentiometer, Some(ohms)) => {
                    let at = property("position").and_then(quantity).unwrap_or(0.5).clamp(0.0, 1.0);
                    stimulus.settings.insert(reference.into(), changes(at));
                    tracks.insert(reference.to_string(), ohms);
                    start.insert(format!("vr_{tag}_1"), ohms * at.max(END));
                    start.insert(format!("vr_{tag}_2"), ohms * (1.0 - at).max(END));
                }
                (SymbolInstanceKind::Resistor, Some(ohms)) if loose.settings.iter().any(|known| known == reference) => {
                    stimulus.settings.insert(reference.into(), changes(ohms));
                    start.insert(format!("vr_{tag}"), ohms);
                }
                _ => {}
            }
        }
        for net in &loose.drives {
            stimulus.drives.insert(net.clone(), vec![(0.0, Signal::Points(vec![(0.0, 0.0)]))]);
            start.insert(format!("vk_drive_{}", plain(net).to_lowercase()), 0.0);
        }
        for reference in &loose.open {
            stimulus.open.insert(reference.clone(), 1e9);
            start.insert(format!("vk_open_{}", plain(reference).to_lowercase()), 1.0);
        }
        for reference in &loose.short {
            stimulus.short.insert(reference.clone(), 1e9);
            start.insert(format!("vk_short_{}", plain(reference).to_lowercase()), 0.0);
        }
        for (index, net) in loose.pins.iter().enumerate() {
            stimulus.pins.push(PinSource { net: net.clone(), volts: vec![(0.0, 0.0)], ohms: vec![(0.0, 1.0 / NOTHING)] });
            start.insert(format!("vpin_{index}"), 0.0);
            start.insert(format!("vpg_{index}"), NOTHING);
        }
        let emitted = emit_inner(netlist, models, &stimulus);
        for net in &loose.drives {
            let tag = plain(net).to_lowercase();
            // A supply has its own signal first.
            let words = emitted.text.lines().map(|line| line.to_lowercase().split_whitespace().map(String::from).collect::<Vec<_>>());
            let lines: Vec<Vec<String>> = words.filter(|words| words.first().is_some_and(|word| word.starts_with(&format!("vw_{tag}_")))).collect();
            let own = lines.iter().find(|words| words[0] == format!("vw_{tag}_0"));
            let volts = own.filter(|_| lines.len() > 1).and_then(|words| words.get(4)?.parse().ok());
            start.insert(format!("vw_{tag}_{}", lines.len().saturating_sub(1)), volts.unwrap_or(0.0));
        }
        let (mut text, mut sources, mut inside) = (String::new(), BTreeMap::new(), false);
        for line in emitted.text.lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            let first = words.first().map(|word| word.to_lowercase()).unwrap_or_default();
            inside = first == ".subckt" || inside && first != ".ends";
            match start.get(&first).filter(|_| !inside) {
                Some(volts) => {
                    text += &format!("{} 0 external\n", words[..3].join(" "));
                    sources.insert(first, *volts);
                }
                None => {
                    text += line;
                    text.push('\n');
                }
            }
        }
        Outside { text, nodes: emitted.nodes, sources, tracks }
    }

    /// The sources that a change is made of, and what they become.
    pub fn sources_of(&self, change: &Move) -> Vec<(String, f64)> {
        let closed = |is: bool| f64::from(u8::from(is));
        let all = match change {
            Move::Contact(reference, is) => vec![(format!("vk_{}", plain(reference)), closed(*is))],
            Move::Set(reference, to) => match self.tracks.get(*reference) {
                Some(ohms) => {
                    let (tag, at) = (plain(reference), to.clamp(0.0, 1.0));
                    vec![(format!("vr_{tag}_1"), ohms * at.max(END)), (format!("vr_{tag}_2"), ohms * (1.0 - at).max(END))]
                }
                None => vec![(format!("vr_{}", plain(reference)), to.max(END))],
            },
            Move::Drive(net, volts) => {
                let tag = plain(net);
                vec![(format!("vw_{tag}_0"), *volts), (format!("vw_{tag}_1"), *volts), (format!("vk_drive_{tag}"), 1.0)]
            }
            Move::Open(reference) => vec![(format!("vk_open_{}", plain(reference)), 0.0)],
            Move::Short(reference) => vec![(format!("vk_short_{}", plain(reference)), 1.0)],
            Move::Pin(index, Some((volts, ohms))) => vec![(format!("vpin_{index}"), *volts), (format!("vpg_{index}"), 1.0 / ohms)],
            // Its volts do not matter then.
            Move::Pin(index, None) => vec![(format!("vpg_{index}"), NOTHING)],
        };
        let all = all.into_iter().map(|(name, volts)| (name.to_lowercase(), volts));
        all.filter(|(name, _)| self.sources.contains_key(name)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_changes_is_asked_for() {
        let code = "VCC = 5V\nR1 = 1k\nR2 = 2k\nRV1 = pot 10k\nSW1 = button\nC1 = 1uF\n\
                    VCC -- R1 -- out -- R2 -- GND\nout -- SW1 -- GND\nout -- C1 -- GND\nRV1.1 -- VCC\nRV1.2 -- mid\nRV1.3 -- GND\n";
        let lowered = cw_doc::lower(&cw_lang::parse(code).0).unwrap();
        let loose = Loose { settings: vec!["R2".into()], drives: vec!["VCC".into(), "mid".into()], open: vec!["R1".into()], short: vec!["C1".into()], pins: vec!["out".into()] };
        let deck = Outside::new(&lowered.netlist, "", &loose);
        let external: Vec<&str> = deck.text.lines().filter(|line| line.ends_with(" external")).collect();
        assert_eq!(external.len(), deck.sources.len(), "{}", deck.text);
        let of = |change: Move| deck.sources_of(&change);
        assert_eq!(of(Move::Contact("SW1", true)), [("vk_sw1".to_string(), 1.0)]);
        assert_eq!(of(Move::Set("R2", 500.0)), [("vr_r2".to_string(), 500.0)]);
        assert_eq!(of(Move::Set("RV1", 0.25)), [("vr_rv1_1".to_string(), 2500.0), ("vr_rv1_2".to_string(), 7500.0)]);
        // A supply is driven in place of itself, another net by a contact.
        assert_eq!(of(Move::Drive("VCC", 3.0)), [("vw_vcc_1".to_string(), 3.0)]);
        assert_eq!(of(Move::Drive("mid", 3.0)), [("vw_mid_0".to_string(), 3.0), ("vk_drive_mid".to_string(), 1.0)]);
        assert_eq!(deck.sources["vw_vcc_1"], 5.0);
        assert_eq!(of(Move::Pin(0, Some((3.3, 40.0)))), [("vpin_0".to_string(), 3.3), ("vpg_0".to_string(), 0.025)]);
        assert_eq!((of(Move::Open("R1")).len(), of(Move::Short("C1")).len(), of(Move::Set("R1", 1.0)).len()), (1, 1, 0));
    }
}
