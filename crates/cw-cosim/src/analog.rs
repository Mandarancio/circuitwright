//! The voltages that chips look at: of most nets those that [`Circuit`]
//! makes, and of the ones marked `analog` those of ngspice, which goes along.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::OnceLock;

use cw_netlist::Netlist;
use cw_sim::outside::{Loose, Move, Outside};

use crate::circuit::{Circuit, property};
use crate::engine::{Time, seconds};
use crate::worker::{OURS, WORKER};

/// The nets that ngspice works out, and what may change in the circuit.
#[derive(Debug, Clone)]
pub struct Marked {
    pub netlist: Netlist,
    /// The text of the parts' SPICE models.
    pub models: String,
    pub nets: Vec<String>,
    /// What the tests change. Its pins are filled in here.
    pub loose: Loose,
}

static ARGUMENTS: OnceLock<Vec<String>> = OnceLock::new();

/// By which arguments this program becomes the worker, when it is not one of
/// ours: a test that calls [`crate::worker::work`].
pub fn worker_arguments(arguments: &[&str]) {
    let _ = ARGUMENTS.set(arguments.iter().map(|argument| argument.to_string()).collect());
}

/// Set for the worker, so that such a test knows when it is meant.
pub const MEANT: &str = "CIRCUITWRIGHT_ANALOG_WORKER";

fn is_supply(netlist: &Netlist, net: &str) -> bool {
    let named = |name: &str| name.strip_prefix('V').is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
    let flags = netlist.symbols.iter().filter(|symbol| symbol.lib_id.ends_with(":PWR_FLAG"));
    ["GND", "VCC", "VDD"].contains(&net) || named(net) || flags.into_iter().any(|flag| property(flag, "Value") == Some(net))
}

/// The part of a circuit that has to do with these nets, and its nets: a
/// supply is what it is, and so is the pin of a chip with a program. What else
/// the chips do, such as a fast bus, then costs ngspice nothing.
fn around(netlist: &Netlist, nets: &[String], chips: &[&str]) -> (Netlist, BTreeSet<String>) {
    let is_chip = |symbol: &cw_core::schematic::SymbolInstance| {
        property(symbol, "Reference").is_some_and(|reference| chips.contains(&reference))
    };
    let apart: BTreeSet<uuid::Uuid> = netlist.symbols.iter().filter(|symbol| is_chip(symbol)).map(|symbol| symbol.uuid).collect();
    let mut near: BTreeSet<String> = nets.iter().cloned().collect();
    let mut parts: BTreeSet<uuid::Uuid> = BTreeSet::new();
    loop {
        let before = (near.len(), parts.len());
        for net in &netlist.nets {
            let pins = net.pins.iter().map(|pin| pin.symbol).filter(|symbol| !apart.contains(symbol));
            if near.contains(&net.name) {
                parts.extend(pins);
            } else if !is_supply(netlist, &net.name) && pins.into_iter().any(|symbol| parts.contains(&symbol)) {
                near.insert(net.name.clone());
            }
        }
        if (near.len(), parts.len()) == before {
            break;
        }
    }
    let mut part = netlist.clone();
    part.symbols.retain(|symbol| parts.contains(&symbol.uuid) || symbol.lib_id.ends_with(":PWR_FLAG"));
    (part, near)
}

/// ngspice in its process.
struct Analog {
    deck: Outside,
    child: Child,
    input: BufWriter<ChildStdin>,
    output: BufReader<ChildStdout>,
    now: Time,
    begun: bool,
    /// The nets by their numbers in the circuit, and their volts.
    nets: Vec<(usize, f64)>,
    error: Option<String>,
}

impl Drop for Analog {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Analog {
    fn new(marked: &Marked, circuit: &Circuit) -> Result<Analog, String> {
        let names: Vec<&str> = circuit.nets().collect();
        let chips: Vec<&str> = circuit.chips.iter().map(|chip| chip.reference.as_str()).collect();
        let (netlist, near) = around(&marked.netlist, &marked.nets, &chips);
        let mut loose = marked.loose.clone();
        loose.drives.retain(|net| near.contains(net) || is_supply(&netlist, net));
        // What is on ground is left out.
        let pin = |net: usize| if near.contains(names[net]) { names[net] } else { "GND" }.to_string();
        loose.pins = circuit.chips.iter().flat_map(|chip| &chip.pins).map(|chip| pin(chip.net)).collect();
        let deck = Outside::new(&netlist, &marked.models, &loose);
        let mut nets = Vec::new();
        let mut nodes = Vec::new();
        for net in &marked.nets {
            let known = circuit.net(net).zip(deck.nodes.get(net));
            let (net, node) = known.ok_or_else(|| format!("nothing on `{net}` is simulated, so it cannot be `analog`"))?;
            nets.push((net, 0.0));
            nodes.push(node.clone());
        }
        if let Some(word) = cw_sim::ngspice::refused(&deck.text) {
            return Err(format!("a model has `{word}`, which could run a program on this computer: that is not simulated"));
        }
        let program = std::env::current_exe().map_err(|error| format!("this program is not found: {error}"))?;
        // ngspice runs what is in a file `.spiceinit` of the folder that it is in:
        // that must not be the project, where we may have been started. In this
        // one it looks anyway, or it is that of our program.
        let folder = std::env::home_dir().filter(|home| home.is_absolute() && home.is_dir()).or_else(|| Some(program.parent()?.to_path_buf()));
        let mut command = Command::new(program);
        command.current_dir(folder.ok_or("there is no folder to run ngspice in")?);
        match ARGUMENTS.get() {
            Some(arguments) => command.args(arguments),
            None => command.arg(WORKER),
        };
        let child = command.env(MEANT, "1").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = child.map_err(|error| format!("ngspice's process does not start: {error}"))?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err("ngspice's process has no pipes".into());
        };
        let mut new = Analog {
            child,
            input: BufWriter::new(input),
            output: BufReader::new(output),
            now: 0,
            begun: false,
            nets,
            error: None,
            deck,
        };
        // As the whole run has it that follows.
        let dialect = if marked.models.is_empty() { "-" } else { "ltpsa" };
        let mut head = format!("circuit {dialect} {}\n{}", new.deck.text.lines().count(), new.deck.text);
        new.deck.sources.iter().for_each(|(name, volts)| head += &format!("start {name} {volts:e}\n"));
        nodes.iter().for_each(|node| head += &format!("net {node}\n"));
        new.write(&(head + "go\n"));
        Ok(new)
    }

    fn write(&mut self, text: &str) {
        // Why it is gone is in what it said last.
        let _ = self.input.write_all(text.as_bytes());
    }

    fn change(&mut self, at: Time, change: &Move) {
        let at = at.max(self.now);
        for (source, volts) in self.deck.sources_of(change) {
            self.write(&format!("s {source} {:e} {volts:e}\n", seconds(at)));
        }
    }

    /// Lets it come as far as that.
    fn run(&mut self, until: Time) {
        if self.error.is_some() || self.begun && until <= self.now {
            return;
        }
        (self.now, self.begun) = (until.max(self.now), true);
        self.write(&format!("g {:e}\n", seconds(self.now)));
        let _ = self.input.flush();
        loop {
            let mut line = Vec::new();
            match self.output.read_until(b'\n', &mut line) {
                Ok(count) if count > 0 => {}
                _ => {
                    self.error = Some("ngspice's process has ended by itself".into());
                    return;
                }
            }
            let line = String::from_utf8_lossy(&line);
            // Something may be printed before it on the same line.
            let Some((_, ours)) = line.trim_end().split_once(OURS) else { continue };
            match ours.split_at_checked(2) {
                Some(("v ", volts)) => {
                    let volts = volts.split(' ').map(|volts| volts.parse().unwrap_or(0.0));
                    self.nets.iter_mut().zip(volts).for_each(|(net, volts)| net.1 = volts);
                }
                _ => self.error = Some(ours.get(2..).unwrap_or_default().to_string()),
            }
            return;
        }
    }
}

/// What the nets have, for whoever looks at one at a time of its own.
#[derive(Default)]
pub struct Volts {
    /// By the circuit, at once.
    still: Vec<f64>,
    analog: Option<Analog>,
}

impl Volts {
    pub(crate) fn new(circuit: &Circuit, marked: Option<&Marked>) -> Result<Volts, String> {
        let still = (0..circuit.nets().count()).map(|net| circuit.volts(net).unwrap_or(0.0)).collect();
        let marked = marked.filter(|marked| !marked.nets.is_empty());
        Ok(Volts { still, analog: marked.map(|marked| Analog::new(marked, circuit)).transpose()? })
    }

    pub(crate) fn is_analog(&self) -> bool {
        self.analog.is_some()
    }

    pub(crate) fn set(&mut self, net: usize, volts: f64) {
        self.still[net] = volts;
    }

    pub(crate) fn change(&mut self, at: Time, change: &Move) {
        if let Some(analog) = &mut self.analog {
            analog.change(at, change);
        }
    }

    /// The analog nets at a time.
    pub(crate) fn nets(&mut self, at: Time) -> Result<&[(usize, f64)], String> {
        let Some(analog) = &mut self.analog else { return Ok(&[]) };
        analog.run(at);
        match &analog.error {
            Some(error) => Err(error.clone()),
            None => Ok(&analog.nets),
        }
    }

    fn at(&mut self, net: usize, at: Time) -> f64 {
        // What goes wrong is told by the next look at all.
        let analog = self.nets(at).ok().and_then(|nets| nets.iter().find(|known| known.0 == net)).map(|known| known.1);
        analog.unwrap_or(self.still[net])
    }
}

/// The voltage at one pin.
#[derive(Clone)]
pub struct Probe {
    volts: Rc<RefCell<Volts>>,
    net: usize,
}

impl Probe {
    pub(crate) fn new(volts: &Rc<RefCell<Volts>>, net: usize) -> Probe {
        Probe { volts: volts.clone(), net }
    }

    /// What it is then. Asked for a time before the last, it is that of the last.
    pub fn at(&self, time: Time) -> f64 {
        self.volts.borrow_mut().at(self.net, time)
    }
}
