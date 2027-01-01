//! The firmware of a design as it runs, on a thread of its own: as fast as
//! the real chip where the computer can, and never skipping anything.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use cw_cosim::gdb::{Server, Wish};
use cw_cosim::{Cosim, SECOND, TroubleKind, seconds};
use cw_doc::Lowered;

use crate::firmware;

/// How much time passes between two looks at what the user does.
const SLICE: u64 = SECOND / 500;
/// How often the views get something new.
const SHOW: Duration = Duration::from_millis(16);
/// How often it is looked whether the program was built anew.
const LOOK: Duration = Duration::from_millis(500);
/// How long a trace goes back, in seconds, and the most points in it.
pub const PAST: f64 = 10.0;
const POINTS: usize = 40_000;
/// The most that is kept of what a program has said, in bytes.
const SAID: usize = 200_000;

pub use cw_cosim::Trace;

/// What there is to see.
#[derive(Debug, Clone, Default)]
pub struct State {
    /// The simulated time, in seconds.
    pub time: f64,
    /// How fast that passes: 1 is as on the desk.
    pub speed: f64,
    /// The mean current through each light, in amperes.
    pub lamps: BTreeMap<String, f64>,
    /// The buttons and switches, and whether each is closed.
    pub contacts: BTreeMap<String, bool>,
    /// The potentiometers and where each stands, 0 to 1.
    pub pots: BTreeMap<String, f64>,
    /// What the models of chips measure, by the chip and its name.
    pub senses: BTreeMap<(String, String), Sense>,
    /// The voltage of each net, or none when nothing holds it.
    pub volts: BTreeMap<String, Option<f64>>,
    /// The nets asked for with [`Live::watch`].
    pub traces: BTreeMap<String, Trace>,
    /// What each chip has said.
    pub said: BTreeMap<String, String>,
    /// The transfers that each chip on a bus had, a line for each.
    pub passed: BTreeMap<String, String>,
    /// What is wrong between the programs and the board.
    pub troubles: Vec<String>,
    /// The chips that have crashed.
    pub stopped: Vec<String>,
    /// Those that the user has stopped.
    pub off: BTreeSet<String>,
    /// How often a program was loaded anew.
    pub loads: usize,
    /// Whether the design of an FPGA is being built.
    pub building: bool,
    /// The servers for debuggers, by chip, while these are wanted.
    pub debug: BTreeMap<String, Debug>,
    /// Why it does not run, or not as the files are now.
    pub error: Option<String>,
}

/// The server for a debugger of one chip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Debug {
    /// Where GDB finds it, `127.0.0.1:3333`.
    pub address: String,
    pub program: std::path::PathBuf,
    pub connected: bool,
    /// Whether the board stands still for it.
    pub halted: bool,
}

/// Something that a model measures, and what it is set to.
#[derive(Debug, Clone, PartialEq)]
pub struct Sense {
    pub unit: String,
    pub range: [f64; 2],
    pub value: f64,
}

#[derive(Debug, Clone)]
enum Order {
    Contact(String, bool),
    Set(String, f64),
    Feel(String, String, f64),
    Send(String, String),
    Watch(Vec<String>),
    /// How fast to go, or as fast as it can.
    Speed(Option<f64>),
    Reset,
    ResetOne(String),
    Power(String, bool),
    /// Whether debuggers may look into the chips, from which port on.
    Debug(Option<u16>),
}

/// A design whose firmware runs. It stops when this is dropped.
pub struct Live {
    orders: Sender<Order>,
    state: Arc<Mutex<State>>,
    chips: Vec<String>,
    thread: std::thread::JoinHandle<()>,
}

impl std::fmt::Debug for Live {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("Live").finish_non_exhaustive()
    }
}

impl Live {
    pub fn start(lowered: Lowered) -> Live {
        let (orders, taken) = channel();
        let state = Arc::new(Mutex::new(State::default()));
        let shown = state.clone();
        let chips = firmware::chips(&lowered);
        let thread = std::thread::spawn(move || {
            let mut bench = Bench::new(lowered, shown);
            if let Err(error) = bench.run(&taken) {
                lock(&bench.shown).error = Some(error);
            }
        });
        Live { orders, state, chips, thread }
    }

    /// The chips that run something.
    pub fn chips(&self) -> &[String] {
        &self.chips
    }

    /// Whether it has ended, by an error that the state tells.
    pub fn is_over(&self) -> bool {
        self.thread.is_finished()
    }

    /// What the chips have said since the last call, which the state then
    /// forgets.
    pub fn take_said(&self) -> BTreeMap<String, String> {
        std::mem::take(&mut lock(&self.state).said)
    }

    /// What there is to see now. Hold it only for as long as it is drawn.
    pub fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.state)
    }

    // The thread may have ended by an error, which the state tells.
    fn order(&self, order: Order) {
        let _ = self.orders.send(order);
    }

    /// Closes or opens a button or a switch.
    pub fn contact(&self, reference: &str, closed: bool) {
        self.order(Order::Contact(reference.into(), closed));
    }

    /// Turns a potentiometer, 0 to 1.
    pub fn set(&self, reference: &str, to: f64) {
        self.order(Order::Set(reference.into(), to));
    }

    /// Gives what the model of a chip measures a value.
    pub fn feel(&self, reference: &str, input: &str, to: f64) {
        self.order(Order::Feel(reference.into(), input.into(), to));
    }

    /// Sends text to the serial port of a chip, as it is.
    pub fn send(&self, reference: &str, text: &str) {
        self.order(Order::Send(reference.into(), text.into()));
    }

    /// The nets to keep traces of.
    pub fn watch(&self, nets: Vec<String>) {
        self.order(Order::Watch(nets));
    }

    /// How fast to go at most; `Some(0.0)` stands still.
    pub fn speed(&self, most: Option<f64>) {
        self.order(Order::Speed(most));
    }

    /// Lets debuggers on this computer look into the chips, one port for each
    /// from this one on, or no longer.
    pub fn debug(&self, port: Option<u16>) {
        self.order(Order::Debug(port));
    }

    /// Resets one chip, while the others go on.
    pub fn reset_one(&self, reference: &str) {
        self.order(Order::ResetOne(reference.into()));
    }

    /// Stops a chip, or starts it anew, while the others go on.
    pub fn power(&self, reference: &str, on: bool) {
        self.order(Order::Power(reference.into(), on));
    }

    /// Resets the chips.
    pub fn reset(&self) {
        self.order(Order::Reset);
    }
}

fn lock(state: &Mutex<State>) -> MutexGuard<'_, State> {
    state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

struct Bench {
    lowered: Lowered,
    shown: Arc<Mutex<State>>,
    watched: Vec<String>,
    most: Option<f64>,
    /// What the user has set, for a program that is loaded anew.
    contacts: BTreeMap<String, bool>,
    settings: BTreeMap<String, f64>,
    senses: BTreeMap<(String, String), f64>,
    off: BTreeSet<String>,
    /// The time that ran before the last load.
    before: f64,
    servers: Vec<Server>,
}

impl Bench {
    fn new(lowered: Lowered, shown: Arc<Mutex<State>>) -> Bench {
        Bench {
            lowered,
            shown,
            watched: Vec::new(),
            most: Some(1.0),
            contacts: BTreeMap::new(),
            settings: BTreeMap::new(),
            senses: BTreeMap::new(),
            off: BTreeSet::new(),
            before: 0.0,
            servers: Vec::new(),
        }
    }

    fn load(&self) -> Result<Cosim, String> {
        let netlist = cw_netlist::resolve(&self.lowered.schematic, &self.lowered.library);
        lock(&self.shown).building = !self.lowered.fpgas.is_empty();
        let boards = firmware::boards(&self.lowered, &netlist);
        lock(&self.shown).building = false;
        let boards = boards?;
        let mut cosim = boards.start(true)?;
        let mut senses = BTreeMap::new();
        for (chip, model) in boards.models() {
            for (name, input) in &model.inputs {
                let key = (chip.to_string(), name.clone());
                let value = self.senses.get(&key).copied().unwrap_or(input.start).clamp(input.range[0], input.range[1]);
                cosim.feel(chip, name, value);
                senses.insert(key, Sense { unit: input.unit.clone(), range: input.range, value });
            }
        }
        lock(&self.shown).senses = senses;
        self.contacts.iter().for_each(|(part, closed)| cosim.contact(part, *closed));
        self.settings.iter().for_each(|(part, to)| cosim.set(part, *to));
        self.off.iter().for_each(|chip| cosim.power(chip, false));
        Ok(cosim)
    }

    /// When the files of the programs were written, and how long they are.
    fn files(&self) -> Vec<Option<(SystemTime, u64)>> {
        let file = |file: &std::path::PathBuf| {
            let file = std::fs::metadata(file).ok()?;
            Some((file.modified().ok()?, file.len()))
        };
        let designs = self.lowered.fpgas.iter().flat_map(|fpga| fpga.sources.iter().map(|(file, _)| file));
        self.lowered.firmware.iter().chain(&self.lowered.behaviours).map(|program| &program.file).chain(designs).map(file).collect()
    }

    /// Runs until the window lets go of it.
    fn run(&mut self, orders: &Receiver<Order>) -> Result<(), String> {
        let mut loaded = self.files();
        let mut seen = loaded.clone();
        let mut cosim = self.load()?;
        let (mut shown, mut looked) = (Instant::now(), Instant::now());
        // Where the two clocks were the same, and for the speed.
        let mut start = (Instant::now(), cosim.now());
        let mut measured = start;
        self.show(&mut cosim, None);
        loop {
            // What the user does; it may have to wait for the clock.
            let halts = self.servers.iter().any(Server::halts);
            let ahead = match self.most {
                _ if halts => Duration::ZERO,
                Some(most) if most <= 0.0 => SHOW,
                Some(most) => {
                    let due = start.0 + Duration::from_secs_f64(seconds(cosim.now() - start.1) / most);
                    due.saturating_duration_since(Instant::now()).min(SHOW)
                }
                None => Duration::ZERO,
            };
            match orders.recv_timeout(ahead) {
                Ok(order) => {
                    let paces = matches!(order, Order::Speed(_));
                    self.take(order, &mut cosim);
                    if paces {
                        start = (Instant::now(), cosim.now());
                        measured = start;
                    }
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {}
            }
            if self.debug(&mut cosim) {
                // The time that the board stands still is not to catch up.
                start = (Instant::now(), cosim.now());
                measured = start;
            }
            let is_due = match self.most {
                _ if self.servers.iter().any(Server::halts) => false,
                Some(most) if most <= 0.0 => false,
                Some(most) => {
                    let passed = start.0.elapsed().as_secs_f64() * most;
                    // What cannot keep up is not to catch up later.
                    if passed - seconds(cosim.now() - start.1) > 0.1 {
                        start = (Instant::now(), cosim.now());
                    }
                    seconds(cosim.now() - start.1) <= passed
                }
                None => true,
            };
            if is_due {
                cosim.run(cosim.now() + SLICE)?;
                self.servers.iter_mut().for_each(|server| server.tell(&mut cosim));
            }
            if looked.elapsed() > LOOK {
                looked = Instant::now();
                let now = self.files();
                // Once it is no longer being written.
                if now != loaded && now == seen && now.iter().all(Option::is_some) {
                    loaded = now.clone();
                    self.reload(&mut cosim);
                    start = (Instant::now(), cosim.now());
                    measured = start;
                }
                seen = now;
            }
            if shown.elapsed() > SHOW {
                shown = Instant::now();
                let passed = measured.0.elapsed().as_secs_f64();
                let speed = (passed > 0.4).then(|| {
                    let speed = seconds(cosim.now() - measured.1) / passed;
                    measured = (Instant::now(), cosim.now());
                    speed
                });
                self.show(&mut cosim, speed);
            }
        }
    }

    /// Does what the debuggers ask. Returns whether the board stands still for
    /// one of them.
    fn debug(&mut self, cosim: &mut Cosim) -> bool {
        let halts = self.servers.iter().any(Server::halts);
        for server in &mut self.servers {
            // One that looks at a chip asks again at once.
            let wait = if server.halts() { Duration::from_millis(5) } else { Duration::ZERO };
            if server.serve(cosim, wait) == Wish::Reset {
                cosim.reset();
                lock(&self.shown).stopped.clear();
            }
        }
        halts
    }

    /// Starts or ends the servers for debuggers.
    fn serve(&mut self, port: Option<u16>, cosim: &mut Cosim) {
        for server in std::mem::take(&mut self.servers) {
            cosim.debug(server.chip(), None);
        }
        let Some(mut port) = port else { return };
        for firmware in &self.lowered.firmware {
            if cosim.inspect(&firmware.reference).is_none() {
                continue;
            }
            match Server::listen(&firmware.reference, port) {
                Ok(server) => {
                    port = server.address().map_or(port, |address| address.port()).saturating_add(1);
                    self.servers.push(server);
                }
                Err(error) => lock(&self.shown).error = Some(error),
            }
        }
    }

    fn reload(&mut self, cosim: &mut Cosim) {
        self.show(cosim, None);
        match self.load() {
            Ok(new) => {
                self.before += seconds(cosim.now());
                *cosim = new;
                // What they know is the program from before.
                self.servers.iter_mut().for_each(Server::part);
                let mut state = lock(&self.shown);
                state.error = None;
                state.loads += 1;
                state.troubles.clear();
                state.stopped.clear();
            }
            Err(error) => lock(&self.shown).error = Some(format!("{error}. The program from before runs on")),
        }
    }

    fn take(&mut self, order: Order, cosim: &mut Cosim) {
        match order {
            Order::Contact(part, closed) => {
                cosim.contact(&part, closed);
                self.contacts.insert(part, closed);
            }
            Order::Set(part, to) => {
                cosim.set(&part, to);
                self.settings.insert(part, to);
            }
            Order::Feel(chip, input, to) => {
                cosim.feel(&chip, &input, to);
                if let Some(sense) = lock(&self.shown).senses.get_mut(&(chip.clone(), input.clone())) {
                    sense.value = to;
                }
                self.senses.insert((chip, input), to);
            }
            Order::Send(chip, text) => cosim.send(&chip, text.as_bytes()),
            Order::Watch(nets) => {
                let mut state = lock(&self.shown);
                state.traces.retain(|net, _| nets.contains(net));
                let now = self.before + seconds(cosim.now());
                for net in &nets {
                    let volts = cosim.circuit.net(net).and_then(|net| cosim.circuit.volts(net));
                    state.traces.entry(net.clone()).or_insert_with(|| vec![(now, volts)]);
                }
                self.watched = nets;
            }
            Order::Speed(most) => self.most = most,
            Order::Debug(port) => self.serve(port, cosim),
            Order::ResetOne(chip) => {
                cosim.reset_one(&chip);
                lock(&self.shown).stopped.retain(|stopped| *stopped != chip);
            }
            Order::Power(chip, on) => {
                cosim.power(&chip, on);
                if on { self.off.remove(&chip) } else { self.off.insert(chip.clone()) };
                let mut state = lock(&self.shown);
                state.stopped.retain(|stopped| *stopped != chip);
                state.off = self.off.clone();
            }
            Order::Reset => {
                cosim.reset();
                lock(&self.shown).stopped.clear();
            }
        }
    }

    /// Puts what has happened where the window finds it.
    fn show(&self, cosim: &mut Cosim, speed: Option<f64>) {
        let (lamps, said, troubles, traces) = (cosim.lamps(), cosim.said(), cosim.troubles(), cosim.take_traces());
        let mut state = lock(&self.shown);
        state.time = self.before + seconds(cosim.now());
        let served = self.servers.iter().filter_map(|server| {
            let program = self.lowered.firmware.iter().find(|firmware| firmware.reference == server.chip())?.file.clone();
            let address = server.address()?.to_string();
            Some((server.chip().to_string(), Debug { address, program, connected: server.has_debugger(), halted: server.halts() }))
        });
        state.debug = served.collect();
        if let Some(speed) = speed {
            state.speed = speed;
        }
        for lamp in lamps {
            // As lazy as an eye, so that a slow PWM does not flicker.
            let glow = state.lamps.entry(lamp.reference).or_insert(lamp.amps);
            *glow += 0.5 * (lamp.amps - *glow);
        }
        state.contacts = cosim.circuit.contacts().map(|(part, closed)| (part.to_string(), closed)).collect();
        state.pots = cosim.circuit.pots().map(|(part, at)| (part.to_string(), at)).collect();
        for (index, net) in cosim.circuit.nets().enumerate() {
            match state.volts.get_mut(net) {
                Some(volts) => *volts = cosim.circuit.volts(index),
                None => {
                    state.volts.insert(net.to_string(), cosim.circuit.volts(index));
                }
            }
        }
        for said in said {
            let all = state.said.entry(said.reference).or_default();
            add(all, &String::from_utf8_lossy(&said.bytes).replace('\r', ""));
        }
        for (chip, text) in cosim.passed() {
            add(state.passed.entry(chip).or_default(), &text);
        }
        for trouble in troubles {
            if trouble.kind == TroubleKind::Stopped {
                state.stopped.push(trouble.reference);
            }
            state.troubles.push(trouble.text);
        }
        let first = state.time - PAST;
        for (net, changes) in traces.into_iter().filter(|(net, _)| self.watched.contains(net)) {
            if let Some(trace) = state.traces.get_mut(&net) {
                trace.extend(changes.into_iter().map(|(at, volts)| (self.before + at, volts)));
            }
        }
        for trace in state.traces.values_mut() {
            // The last one before is what it was at the edge.
            let old = trace.partition_point(|(at, _)| *at < first).saturating_sub(1);
            trace.drain(..old.max(trace.len().saturating_sub(POINTS)));
        }
    }
}

/// Adds to a text of which only the end is kept.
fn add(all: &mut String, more: &str) {
    all.push_str(more);
    if all.len() > SAID {
        let cut = (all.len() - SAID / 2..all.len()).find(|at| all.is_char_boundary(*at));
        all.drain(..cut.unwrap_or(0));
    }
}
