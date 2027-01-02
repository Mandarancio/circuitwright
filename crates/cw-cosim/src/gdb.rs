//! A server for GDB, by its remote protocol, for one chip of a [`Cosim`]. While
//! the debugger looks at the chip no time passes on the whole board.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::time::{Duration, Instant};

use crate::cosim::Cosim;
use crate::debug::{Arch, Stops};
use crate::engine::{Condition, SECOND};

/// The longest packet: as much as GDB is told.
const PACKET: usize = 0x1000;
/// How long the program is stepped through in one go to watch a variable.
const PURSUIT: Duration = Duration::from_millis(10);
/// As far as the board goes on, at most, before a chip can be looked into: a
/// transfer on I2C may be long.
const TO_READY: u64 = SECOND / 5;
/// The signals of a breakpoint or a step, of Ctrl+C, and of a fault.
const TRAP: u8 = 5;
const INTERRUPT: u8 = 2;
const FAULT: u8 = 11;

pub struct Server {
    listener: TcpListener,
    chip: String,
    talk: Option<Talk>,
}

/// With one debugger.
struct Talk {
    stream: TcpStream,
    input: Vec<u8>,
    at: BTreeSet<u32>,
    /// The memory that is watched, by its address and length, as it was. No
    /// chip tells of a change, so it is stepped and its memory compared.
    watched: BTreeMap<(u32, usize), Vec<u8>>,
    /// What it has asked for: one step, or to go on.
    steps: bool,
    /// The core that it speaks of.
    core: usize,
    /// It has let the chip go on, and waits for it to stop.
    runs: bool,
    /// Neither side says any more that it has got a packet.
    quiet: bool,
    last: u8,
}

/// What a debugger wants of the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wish {
    Nothing,
    Reset,
}

impl Server {
    /// Listens on this computer alone, at `port` or, when that is taken, one
    /// of the next.
    pub fn listen(chip: &str, port: u16) -> Result<Server, String> {
        let free = (port..port.saturating_add(50)).find_map(|port| TcpListener::bind((Ipv4Addr::LOCALHOST, port)).ok());
        let listener = free.ok_or_else(|| format!("no port from {port} on is free for the debugger"))?;
        listener.set_nonblocking(true).map_err(|error| error.to_string())?;
        Ok(Server { listener, chip: chip.into(), talk: None })
    }

    pub fn chip(&self) -> &str {
        &self.chip
    }

    pub fn address(&self) -> Option<SocketAddr> {
        self.listener.local_addr().ok()
    }

    pub fn has_debugger(&self) -> bool {
        self.talk.is_some()
    }

    /// Whether the board has to stand still.
    pub fn halts(&self) -> bool {
        self.talk.as_ref().is_some_and(|talk| !talk.runs)
    }

    /// Lets go of the debugger, whose program is no longer the one that runs.
    pub fn part(&mut self) {
        self.talk = None;
    }

    /// Does what the debugger asks, and waits for it at most as long as
    /// `wait`, if there is one.
    pub fn serve(&mut self, cosim: &mut Cosim, wait: Duration) -> Wish {
        if let Ok((stream, _)) = self.listener.accept() {
            // One at a time: the newest, for the one before may have crashed.
            let ready = stream.set_nonblocking(false).and_then(|()| stream.set_nodelay(true));
            if ready.is_ok() {
                get_ready(cosim, &self.chip);
                self.talk = Some(Talk {
                    stream,
                    input: Vec::new(),
                    at: BTreeSet::new(),
                    watched: BTreeMap::new(),
                    steps: false,
                    core: 0,
                    runs: false,
                    quiet: false,
                    last: TRAP,
                });
            }
        }
        let Some(talk) = &mut self.talk else { return Wish::Nothing };
        match talk.serve(cosim, &self.chip, wait) {
            Ok(wish) => wish,
            // It has gone: the chip runs on, without its breakpoints.
            Err(_) => {
                self.talk = None;
                cosim.debug(&self.chip, None);
                Wish::Nothing
            }
        }
    }

    /// Tells the debugger that the chip has stopped, if it has.
    pub fn tell(&mut self, cosim: &mut Cosim) {
        let Some(talk) = self.talk.as_mut().filter(|talk| talk.runs) else { return };
        let begin = Instant::now();
        while let Some(core) = cosim.halted(&self.chip) {
            if let Some(at) = talk.changed(cosim, &self.chip) {
                talk.core = core;
                return talk.stopped(TRAP, &format!("watch:{at:x};"));
            }
            if talk.watched.is_empty() || talk.steps || talk.is_at_break(cosim, &self.chip) {
                break;
            }
            // That was only a step to compare.
            talk.release(cosim, &self.chip, Some(talk.core), false);
            // What is wrong shows when it runs next.
            if begin.elapsed() > PURSUIT || cosim.run(cosim.now() + SECOND / 1000).is_err() {
                return;
            }
        }
        let signal = match cosim.halted(&self.chip) {
            Some(core) => {
                talk.core = core;
                TRAP
            }
            None => match cosim.condition(&self.chip) {
                Some(Condition::Stopped(why)) => {
                    talk.say(&format!("O{}", hex(format!("The program stopped at {why}\n").as_bytes())));
                    FAULT
                }
                _ => return,
            },
        };
        talk.stopped(signal, "");
    }
}

/// Lets the board go on until the chip can be looked into.
fn get_ready(cosim: &mut Cosim, chip: &str) {
    let end = cosim.now() + TO_READY;
    while cosim.now() < end && cosim.inspect(chip).is_some_and(|inside| !inside.is_ready()) {
        // What is wrong shows when it runs next.
        if cosim.run(cosim.now() + SECOND / 100_000).is_err() {
            return;
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    let digits = hex.as_bytes();
    let pairs = digits.len().is_multiple_of(2).then(|| digits.chunks(2));
    pairs?.map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()).collect()
}

/// Two numbers as in `2000,40`.
fn two(text: &str) -> Option<(u32, usize)> {
    let (at, length) = text.split_once(',')?;
    Some((u32::from_str_radix(at, 16).ok()?, usize::from_str_radix(length, 16).ok()?))
}

/// The core of a thread, which GDB counts from 1: `1`, or `-1` for all.
fn core_of(thread: &str) -> Option<usize> {
    usize::from_str_radix(thread, 16).ok()?.checked_sub(1)
}

/// What GDB is told of a processor's registers.
fn description(arch: Arch) -> Option<String> {
    let floats = match arch {
        Arch::CortexM { floats } => floats,
        Arch::RiscV => {
            let mut text = String::from(
                "<?xml version=\"1.0\"?><!DOCTYPE target SYSTEM \"gdb-target.dtd\"><target version=\"1.0\"><architecture>riscv:rv32</architecture>\
                 <feature name=\"org.gnu.gdb.riscv.cpu\">",
            );
            (0..32).for_each(|n| text += &format!("<reg name=\"x{n}\" bitsize=\"32\" type=\"int\"/>"));
            return Some(text + "<reg name=\"pc\" bitsize=\"32\" type=\"code_ptr\"/></feature></target>");
        }
        _ => return None,
    };
    let register = |name: &str, bits: u32, kind: &str| format!("<reg name=\"{name}\" bitsize=\"{bits}\" type=\"{kind}\"/>");
    let mut text = String::from(
        "<?xml version=\"1.0\"?><!DOCTYPE target SYSTEM \"gdb-target.dtd\"><target version=\"1.0\"><architecture>arm</architecture>\
         <feature name=\"org.gnu.gdb.arm.m-profile\">",
    );
    (0..13).for_each(|n| text += &register(&format!("r{n}"), 32, "uint32"));
    for (name, kind) in [("sp", "data_ptr"), ("lr", "int"), ("pc", "code_ptr"), ("xpsr", "int")] {
        text += &register(name, 32, kind);
    }
    text += "</feature><feature name=\"org.gnu.gdb.arm.m-system\">";
    ["msp", "psp"].iter().for_each(|name| text += &register(name, 32, "data_ptr"));
    text += "</feature>";
    if floats {
        text += "<feature name=\"org.gnu.gdb.arm.vfp\">";
        (0..16).for_each(|n| text += &register(&format!("d{n}"), 64, "ieee_double"));
        text += &register("fpscr", 32, "int");
        text += "</feature>";
    }
    Some(text + "</target>")
}

impl Talk {
    /// Sends a packet.
    fn say(&mut self, text: &str) {
        let sum = text.bytes().fold(0u8, u8::wrapping_add);
        // That it has gone shows at the next read.
        let _ = self.stream.set_nonblocking(false);
        let _ = self.stream.write_all(format!("${text}#{sum:02x}").as_bytes());
    }

    fn stopped(&mut self, signal: u8, why: &str) {
        (self.runs, self.last) = (false, signal);
        self.say(&format!("T{signal:02x}{why}thread:{:x};", self.core + 1));
    }

    /// The next packet of what has come, or `Some(None)` for Ctrl+C.
    fn packet(&mut self) -> Option<Option<String>> {
        loop {
            match *self.input.first()? {
                3 => {
                    self.input.remove(0);
                    return Some(None);
                }
                b'$' => {
                    let end = self.input.iter().position(|byte| *byte == b'#').filter(|end| self.input.len() >= end + 3)?;
                    let text: Vec<u8> = self.input.drain(..end + 3).skip(1).take(end - 1).collect();
                    if !self.quiet {
                        let _ = self.stream.write_all(b"+");
                    }
                    return Some(Some(String::from_utf8_lossy(&text).into_owned()));
                }
                // That it has got ours.
                _ => drop(self.input.remove(0)),
            }
        }
    }

    fn serve(&mut self, cosim: &mut Cosim, chip: &str, wait: Duration) -> std::io::Result<Wish> {
        let mut wish = Wish::Nothing;
        loop {
            // Each time, for an answer is written without this.
            self.stream.set_nonblocking(wait.is_zero())?;
            if !wait.is_zero() {
                self.stream.set_read_timeout(Some(wait))?;
            }
            let mut some = [0; PACKET];
            match self.stream.read(&mut some) {
                Ok(0) => return Err(ErrorKind::ConnectionReset.into()),
                Ok(count) => self.input.extend(&some[..count]),
                Err(error) if [ErrorKind::WouldBlock, ErrorKind::TimedOut, ErrorKind::Interrupted].contains(&error.kind()) => return Ok(wish),
                Err(error) => return Err(error),
            }
            while let Some(packet) = self.packet() {
                match packet {
                    None if self.runs => {
                        get_ready(cosim, chip);
                        self.stopped(INTERRUPT, "");
                    }
                    None => {}
                    Some(packet) => {
                        if matches!(packet.as_str(), "D" | "k") || packet.starts_with("D;") || packet.starts_with("vKill") {
                            self.say("OK");
                            return Err(ErrorKind::ConnectionReset.into());
                        }
                        if let Some(command) = packet.strip_prefix("qRcmd,") {
                            let command = bytes(command).unwrap_or_default();
                            match String::from_utf8_lossy(&command).split_whitespace().next() {
                                Some("reset") => {
                                    wish = Wish::Reset;
                                    self.say("OK");
                                }
                                _ => self.say(&format!("O{}", hex(b"There is only `monitor reset`\n"))),
                            }
                            if wish == Wish::Reset {
                                return Ok(wish);
                            }
                            self.say("OK");
                            continue;
                        }
                        if let Some(answer) = self.answer(cosim, chip, &packet) {
                            self.say(&answer);
                        }
                        if self.runs {
                            return Ok(wish);
                        }
                    }
                }
            }
        }
    }

    /// Lets the chip go on.
    fn go(&mut self, cosim: &mut Cosim, chip: &str, step: Option<usize>, alone: bool) -> Option<String> {
        if let Some(inside) = cosim.inspect(chip) {
            for ((at, length), was) in &mut self.watched {
                *was = inside.read(*at, *length).unwrap_or_default();
            }
        }
        (self.runs, self.steps) = (true, step.is_some());
        self.release(cosim, chip, step.or((!self.watched.is_empty()).then_some(self.core)), alone);
        None
    }

    fn release(&self, cosim: &mut Cosim, chip: &str, step: Option<usize>, alone: bool) {
        cosim.debug(chip, Some(&Stops { at: self.at.iter().copied().collect(), step, alone }));
    }

    /// Where the memory that is watched is no longer as it was.
    fn changed(&self, cosim: &mut Cosim, chip: &str) -> Option<u32> {
        let inside = cosim.inspect(chip).filter(|_| !self.watched.is_empty())?;
        let mut all = self.watched.iter();
        all.find(|((at, length), was)| inside.read(*at, *length).is_ok_and(|now| now != **was)).map(|((at, _), _)| *at)
    }

    fn is_at_break(&self, cosim: &mut Cosim, chip: &str) -> bool {
        let Some(inside) = cosim.inspect(chip).filter(|_| !self.at.is_empty()) else { return false };
        let arch = inside.arch();
        let from: usize = arch.registers()[..arch.counter()].iter().sum();
        let all = inside.registers(self.core).unwrap_or_default();
        let counter = all.get(from..from + 4).and_then(|bytes| bytes.try_into().ok()).map(u32::from_le_bytes);
        counter.is_some_and(|counter| self.at.contains(&counter))
    }

    /// Does what a packet asks. Without an answer the chip goes on, and the
    /// answer comes when it stops.
    fn answer(&mut self, cosim: &mut Cosim, chip: &str, packet: &str) -> Option<String> {
        const WRONG: &str = "E01";
        let wrong = || Some(WRONG.to_string());
        let well = |done: Result<(), String>| Some(if done.is_ok() { "OK" } else { WRONG }.to_string());
        let Some(inside) = cosim.inspect(chip) else { return wrong() };
        let (arch, cores) = (inside.arch(), inside.cores());
        let core = self.core.min(cores - 1);
        let (first, rest) = packet.split_at(packet.chars().next().map_or(0, char::len_utf8));
        Some(match first {
            "?" => format!("T{:02x}thread:{:x};", self.last, core + 1),
            "!" => "OK".into(),
            "g" => inside.registers(core).map_or(WRONG.into(), |all| hex(&all)),
            "G" => return well(bytes(rest).ok_or_else(String::new).and_then(|all| inside.set_registers(core, &all))),
            "p" | "P" => {
                let (number, value) = rest.split_once('=').map_or((rest, None), |(number, value)| (number, Some(value)));
                let (lengths, Ok(number)) = (arch.registers(), usize::from_str_radix(number, 16)) else { return wrong() };
                if lengths.is_empty() {
                    return match value {
                        None => Some(inside.register(core, number).map_or(WRONG.into(), |value| hex(&value))),
                        Some(value) => well(bytes(value).ok_or_else(String::new).and_then(|value| inside.set_register(core, number, &value))),
                    };
                }
                let (Some(length), Ok(mut all)) = (lengths.get(number), inside.registers(core)) else { return wrong() };
                let from: usize = lengths[..number].iter().sum();
                match value {
                    None => hex(&all[from..from + length]),
                    Some(value) => {
                        let Some(value) = bytes(value).filter(|value| value.len() == *length) else { return wrong() };
                        all[from..from + length].copy_from_slice(&value);
                        return well(inside.set_registers(core, &all));
                    }
                }
            }
            "m" => {
                let Some((at, length)) = two(rest) else { return wrong() };
                match inside.read(at, length.min(PACKET / 2 - 4)) {
                    Ok(found) if !found.is_empty() || length == 0 => hex(&found),
                    _ => WRONG.into(),
                }
            }
            "M" => {
                let parts = rest.split_once(':').and_then(|(at, data)| Some((two(at)?, bytes(data)?)));
                let Some(((at, _), data)) = parts else { return wrong() };
                return well(inside.write(at, &data));
            }
            "H" => {
                // `Hg` is for what comes next, and `Hc` is older than `vCont`.
                if let Some(core) = rest.strip_prefix('g').and_then(core_of).filter(|core| *core < cores) {
                    self.core = core;
                }
                "OK".into()
            }
            "T" => if core_of(rest).is_some_and(|core| core < cores) { "OK" } else { WRONG }.into(),
            "c" => return self.go(cosim, chip, None, false),
            "s" => return self.go(cosim, chip, Some(core), false),
            // In software or in hardware: here these are the same.
            "Z" | "z" if rest.starts_with("0,") || rest.starts_with("1,") => {
                let Some((at, _)) = two(&rest[2..]) else { return wrong() };
                if first == "Z" { self.at.insert(at) } else { self.at.remove(&at) };
                "OK".into()
            }
            "Z" | "z" if rest.starts_with("2,") => {
                let Some((at, length)) = two(&rest[2..]) else { return wrong() };
                if first == "z" {
                    self.watched.remove(&(at, length));
                } else {
                    let Ok(now) = inside.read(at, length) else { return wrong() };
                    self.watched.insert((at, length), now);
                }
                "OK".into()
            }
            "v" if rest == "Cont?" => "vCont;c;C;s;S".into(),
            "v" if rest.starts_with("Cont;") => {
                let mut acts = rest["Cont;".len()..].split(';').map(|act| act.split_once(':').unwrap_or((act, "-1")));
                let step = acts.clone().find(|(act, _)| act.starts_with(['s', 'S']));
                let others_go = acts.any(|(act, _)| act.starts_with(['c', 'C']));
                let step = step.map(|(_, thread)| core_of(thread).filter(|core| *core < cores).unwrap_or(core));
                return self.go(cosim, chip, step, !others_go);
            }
            "q" | "Q" => return Some(self.query(arch, cores, packet)),
            _ => String::new(),
        })
    }

    fn query(&mut self, arch: Arch, cores: usize, packet: &str) -> String {
        if packet.starts_with("qSupported") {
            let more = if description(arch).is_some() { ";qXfer:features:read+" } else { "" };
            return format!("PacketSize={PACKET:x};QStartNoAckMode+;vContSupported+{more}");
        }
        if let Some(part) = packet.strip_prefix("qXfer:features:read:target.xml:") {
            let (Some(text), Some((from, length))) = (description(arch), two(part)) else { return "E00".into() };
            let rest = text.get(from as usize..).unwrap_or_default();
            let length = length.min(PACKET - 8);
            return if rest.len() > length { format!("m{}", &rest[..length]) } else { format!("l{rest}") };
        }
        if let Some(thread) = packet.strip_prefix("qThreadExtraInfo,") {
            return hex(format!("Core {}", core_of(thread).unwrap_or(0)).as_bytes());
        }
        match packet {
            "QStartNoAckMode" => {
                // GDB says so to the answer as well, which is passed over.
                self.quiet = true;
                "OK".into()
            }
            "qC" => format!("QC{:x}", self.core + 1),
            "qfThreadInfo" => {
                let all: Vec<String> = (1..=cores).map(|thread| format!("{thread:x}")).collect();
                format!("m{}", all.join(","))
            }
            "qsThreadInfo" => "l".into(),
            "qAttached" => "1".into(),
            "qOffsets" => "Text=0;Data=0;Bss=0".into(),
            _ => String::new(),
        }
    }
}
