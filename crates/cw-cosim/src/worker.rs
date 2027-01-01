//! ngspice as a library, in a process of its own: it keeps one circuit to a
//! process, and where it crashes only that is gone. The circuit and what
//! changes in it come over the standard input, the voltages go back:
//!
//! - `circuit <dialect> <lines>`, then the deck, `start <source> <volts>` and
//!   `net <node>` for each, and `go`;
//! - `s <source> <time> <volts>`: a source becomes that, from then on;
//! - `g <time>`: go on until then, and tell the voltages of the nets.
//!
//! What ngspice itself prints is none of our lines: those begin with [`OURS`].

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{CStr, CString, c_char, c_double, c_int, c_void};
use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::Mutex;

use cw_sim::stimulus::EDGE;
use libloading::{Library, Symbol};

/// The argument by which our programs become this.
pub(crate) const WORKER: &str = "--analog-worker";
pub(crate) const OURS: &str = "@cw ";
/// The longest step, in seconds. A change is at the start of one.
const STEP: f64 = 2e-5;
/// Times closer than this part of them are the same.
const SAME: f64 = 1e-12;

/// Whether this process is to be the worker: the first thing that `main` asks.
pub fn is_worker() -> bool {
    std::env::args().nth(1).is_some_and(|argument| argument == WORKER)
}

#[repr(C)]
struct Value {
    name: *const c_char,
    real: c_double,
    imaginary: c_double,
    is_scale: bool,
    is_complex: bool,
}

#[repr(C)]
struct Values {
    count: c_int,
    index: c_int,
    all: *const *const Value,
}

/// A source: what it goes from, since when and to what.
#[derive(Default)]
struct Source {
    steps: Vec<(f64, f64, f64)>,
}

impl Source {
    fn at(&self, time: f64) -> f64 {
        let step = self.steps.iter().rev().find(|step| step.0 <= time).or(self.steps.first());
        step.map_or(0.0, |(since, from, to)| from + (to - from) * ((time - since) / EDGE).clamp(0.0, 1.0))
    }

    fn add(&mut self, time: f64, to: f64) {
        let from = self.at(time);
        // What ngspice is through with.
        let old = self.steps.partition_point(|step| step.0 + EDGE < time).saturating_sub(64);
        self.steps.drain(..old);
        self.steps.push((time, if time <= 0.0 { to } else { from }, to));
    }
}

#[derive(Default)]
struct Worker {
    sources: BTreeMap<String, Source>,
    /// The times at which a step must end, by their bits, which are in order.
    ends: BTreeSet<u64>,
    nodes: Vec<String>,
    /// Where each of them, and the time, is in what ngspice gives.
    places: Option<(usize, Vec<Option<usize>>)>,
    goal: f64,
    complaint: String,
}

static WORK: Mutex<Option<Worker>> = Mutex::new(None);

/// Does something with what the worker knows. ngspice calls from one thread.
fn with<T>(act: impl FnOnce(&mut Worker) -> T) -> T {
    let mut work = WORK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    act(work.get_or_insert_with(Worker::default))
}

fn tell(text: &str) {
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{OURS}{text}").and_then(|()| out.flush()).is_err() {
        std::process::exit(0);
    }
}

fn line() -> String {
    let mut line = String::new();
    match std::io::stdin().lock().read_line(&mut line) {
        Ok(count) if count > 0 => line.trim_end_matches(['\r', '\n']).to_string(),
        // Nobody asks any more.
        _ => std::process::exit(0),
    }
}

impl Worker {
    /// Takes in what changes until it is told to go on.
    fn listen(&mut self) {
        loop {
            let line = line();
            let words: Vec<&str> = line.split(' ').collect();
            let number = |at: usize| words.get(at).and_then(|word| word.parse::<f64>().ok()).unwrap_or(0.0);
            match words[0] {
                "s" => {
                    let time = number(2);
                    self.sources.entry(words[1].into()).or_default().add(time, number(3));
                    if time > 0.0 {
                        self.ends.extend([time.to_bits(), (time + EDGE).to_bits()]);
                    }
                }
                "g" => {
                    self.goal = number(1);
                    self.ends.insert(self.goal.to_bits());
                    return;
                }
                _ => {}
            }
        }
    }

    /// Where the step after `time` must end at the latest.
    fn next(&mut self, time: f64) -> f64 {
        let after = time * (1.0 + SAME) + 1e-18;
        self.ends = self.ends.split_off(&after.to_bits());
        self.ends.first().map_or(f64::INFINITY, |bits| f64::from_bits(*bits))
    }

    /// Takes the voltages of a step, and waits at the goal.
    fn take(&mut self, values: &[*const Value]) {
        // SAFETY: ngspice gives as many as it says, good for this call.
        let value = |at: usize| unsafe { (*values[at]).real };
        if self.places.is_none() {
            let name = |at: usize| unsafe { CStr::from_ptr((*values[at]).name) }.to_string_lossy().to_lowercase();
            let names: Vec<String> = (0..values.len()).map(name).collect();
            let place = |wanted: &str| names.iter().position(|name| name == wanted);
            let nodes = self.nodes.iter().map(|node| place(node).or_else(|| place(&format!("v({node})")))).collect();
            self.places = place("time").map(|time| (time, nodes));
        }
        let Some((time, nodes)) = &self.places else { return };
        let now = value(*time);
        let volts: Vec<String> = nodes.iter().map(|at| at.map_or(0.0, value).to_string()).collect();
        while now >= self.goal * (1.0 - SAME) {
            tell(&format!("v {}", volts.join(" ")));
            self.listen();
        }
    }
}

extern "C" fn said(text: *mut c_char, _: c_int, _: *mut c_void) -> c_int {
    // SAFETY: a text of ngspice's.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned();
    let lower = text.to_lowercase();
    if ["error", "too small", "singular", "unknown", "can't find", "failed", "no such"].iter().any(|word| lower.contains(word)) {
        with(|work| {
            if work.complaint.len() < 400 {
                let text = text.trim_start_matches("stderr ").trim_start_matches("stdout ").trim();
                work.complaint += &format!("{}{text}", if work.complaint.is_empty() { "" } else { "; " });
            }
        });
    }
    0
}

extern "C" fn status(_: *mut c_char, _: c_int, _: *mut c_void) -> c_int {
    0
}

extern "C" fn leave(_: c_int, _: bool, _: bool, _: c_int, _: *mut c_void) -> c_int {
    give_up("ngspice has given up");
}

extern "C" fn data(values: *mut Values, _: c_int, _: c_int, _: *mut c_void) -> c_int {
    // SAFETY: as ngspice's header has it.
    let values = unsafe { std::slice::from_raw_parts((*values).all, (*values).count.max(0) as usize) };
    with(|work| work.take(values));
    0
}

extern "C" fn first(_: *mut c_void, _: c_int, _: *mut c_void) -> c_int {
    0
}

extern "C" fn running(_: bool, _: c_int, _: *mut c_void) -> c_int {
    0
}

extern "C" fn volts(value: *mut c_double, time: c_double, name: *mut c_char, _: c_int, _: *mut c_void) -> c_int {
    // SAFETY: as above.
    let name = unsafe { CStr::from_ptr(name) }.to_string_lossy().to_lowercase();
    let volts = with(|work| work.sources.get(&name).map_or(0.0, |source| source.at(time)));
    unsafe { *value = volts };
    0
}

extern "C" fn amps(value: *mut c_double, _: c_double, _: *mut c_char, _: c_int, _: *mut c_void) -> c_int {
    unsafe { *value = 0.0 };
    0
}

/// Cuts a step short where something changes.
extern "C" fn step(time: c_double, delta: *mut c_double, _: c_double, redo: c_int, _: c_int, place: c_int, _: *mut c_void) -> c_int {
    if redo != 0 && place == 0 {
        return 0;
    }
    let left = with(|work| work.next(time)) - time;
    // SAFETY: as above.
    unsafe {
        // A change is followed closely.
        if left <= EDGE * 1.001 && *delta > EDGE / 2.0 {
            *delta = EDGE / 2.0;
        }
        if *delta > left {
            *delta = left;
        }
    }
    0
}

fn give_up(why: &str) -> ! {
    // It may be ngspice's own call in which this is.
    let complaint = WORK.try_lock().ok().and_then(|work| Some(work.as_ref()?.complaint.clone())).unwrap_or_default();
    let why = if complaint.is_empty() { why.to_string() } else { format!("{why}: {complaint}") };
    tell(&format!("e {}", why.replace(['\r', '\n'], " ")));
    std::process::exit(1)
}

type Callback = *const c_void;
type Init = unsafe extern "C" fn(Callback, Callback, Callback, Callback, Callback, Callback, *mut c_void) -> c_int;
type InitSync = unsafe extern "C" fn(Callback, Callback, Callback, *mut c_int, *mut c_void) -> c_int;
type Command = unsafe extern "C" fn(*mut c_char) -> c_int;
type Circ = unsafe extern "C" fn(*mut *mut c_char) -> c_int;

fn library() -> Result<Library, String> {
    for file in cw_core::tools::ngspice_library() {
        // SAFETY: what it does as it is loaded is ngspice's affair.
        if let Ok(library) = unsafe { Library::new(&file) }
            && unsafe { library.get::<Init>(b"ngSpice_Init\0") }.is_ok()
        {
            return Ok(library);
        }
    }
    Err(cw_core::tools::NO_LIBRARY.into())
}

/// Serves until the other side closes its end.
pub fn work() -> ExitCode {
    match serve() {
        Ok(()) => give_up("ngspice has stopped"),
        Err(why) => give_up(&why),
    }
}

fn serve() -> Result<(), String> {
    let first_line = line();
    let words: Vec<&str> = first_line.split(' ').collect();
    let ["circuit", dialect, count] = words[..] else { return Err("no circuit came".into()) };
    let deck: Vec<String> = (0..count.parse().unwrap_or(0)).map(|_| line()).collect();
    let mut nodes = Vec::new();
    loop {
        let line = line();
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["start", source, volts] => {
                let volts = volts.parse().unwrap_or(0.0);
                with(|work| work.sources.entry(source.into()).or_default().add(0.0, volts));
            }
            ["net", node] => nodes.push(node.to_string()),
            ["go"] => break,
            _ => return Err(format!("`{line}` means nothing here")),
        }
    }
    let library = library()?;
    let missing = |error: libloading::Error| format!("this ngspice cannot be used as a library: {error}");
    // SAFETY: these are the functions of ngspice's sharedspice.h, and the
    // callbacks have the types that it names.
    unsafe {
        let init: Symbol<Init> = library.get(b"ngSpice_Init\0").map_err(missing)?;
        let init_sync: Symbol<InitSync> = library.get(b"ngSpice_Init_Sync\0").map_err(missing)?;
        let command: Symbol<Command> = library.get(b"ngSpice_Command\0").map_err(missing)?;
        let circ: Symbol<Circ> = library.get(b"ngSpice_Circ\0").map_err(missing)?;
        let none = std::ptr::null_mut();
        let order = |text: &str| {
            let text = CString::new(text).map(CString::into_raw).unwrap_or(std::ptr::null_mut());
            command(text)
        };
        let (said, status, leave) = (said as Callback, status as Callback, leave as Callback);
        init(said, status, leave, data as Callback, first as Callback, running as Callback, none);
        init_sync(volts as Callback, amps as Callback, step as Callback, std::ptr::null_mut(), none);
        if dialect != "-" {
            order(&format!("set ngbehavior={dialect}"));
        }
        let save = nodes.iter().map(|node| format!(" {node}")).collect::<String>();
        let more = [format!(".save time{save}"), format!(".tran {STEP:e} 1e5 0 {STEP:e}"), ".end".into()];
        let lines: Result<Vec<CString>, _> = deck.into_iter().chain(more).map(CString::new).collect();
        let lines = lines.map_err(|_| "the circuit has a zero byte in it")?;
        let mut lines: Vec<*mut c_char> = lines.into_iter().map(CString::into_raw).collect();
        lines.push(std::ptr::null_mut());
        if circ(lines.as_mut_ptr()) != 0 {
            return Err("ngspice does not take the circuit".into());
        }
        with(|work| {
            work.nodes = nodes;
            // What is said of the circuit before is no reason to stop.
            work.complaint.clear();
            work.listen();
        });
        order("run");
    }
    Ok(())
}
