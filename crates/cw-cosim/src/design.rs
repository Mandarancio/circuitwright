//! The design of an FPGA, which Verilator makes a program of. It runs apart
//! from ours, so that a crash there stays there.

use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use cw_core::tools;

use crate::engine::{Bits, Condition, Engine, Pins, Time};

const HARNESS: &str = include_str!("design.cpp");
/// Has Verilator say of a port that goes both ways whether the design drives
/// it. That of Ubuntu 24.04, 5.020, does not know it.
const INOUTS: &str = "--pins-inout-enables";
/// The most ports, for they are the bits of one number.
pub const PORTS: usize = Bits::BITS as usize;
/// Our models of the cells that a maker's FPGA has, for designs that name them.
const PRIMITIVES: &str = include_str!("primitives.v");
/// Those of other makers than Lattice, which use the PLL of the others.
const MAKERS: &str = include_str!("makers.v");
/// Those of all that make a clock or wait, for which the design needs a time of
/// its own.
const CLOCKS: [&str; 16] = [
    "SB_PLL40_CORE", "SB_PLL40_PAD", "SB_HFOSC", "SB_LFOSC", "MMCME2_ADV", "MMCME2_BASE", "PLLE2_ADV", "PLLE2_BASE", "CC_PLL", "CC_USR_RSTN",
    "rPLL", "PLLVR", "OSC", "OSCH", "OSCZ", "OSCO",
];

/// Whether a text has one of these as a word.
fn names_one(text: &str, words: &[&str]) -> bool {
    text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| words.contains(&word))
}

/// The modules that a file of ours has.
fn modules(text: &str) -> Vec<&str> {
    text.lines().filter_map(|line| line.strip_prefix("module ")?.split([' ', '(', '#']).next()).collect()
}

/// A port of a design that is on a net of the board.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Port {
    /// As the design has it: `led`, or `d[3]`.
    pub name: String,
    /// The number of its pin on the part.
    pub pin: String,
    /// The frequency of a clock that comes in there, in hertz.
    pub clock: Option<f64>,
    pub up: bool,
    pub down: bool,
}

/// A design that is ready to run.
#[derive(Debug, Clone, PartialEq)]
pub struct Design {
    program: PathBuf,
    /// Where the files that it reads are looked for.
    folder: PathBuf,
    pub ports: Vec<Port>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Way {
    In,
    Out,
    Both,
    /// Both, by a Verilator that does not tell which: before `INOUTS`.
    Unknown,
}

/// What a design may not have: it runs as a program on this computer, and
/// opening someone's project is not to run their commands or write files.
fn refused(text: &str) -> Option<&'static str> {
    // A text or a word may go on in the next line.
    let text = &text.replace("\\\r\n", "").replace("\\\n", "");
    // `import "DPI-C"` calls any function of this computer, `system` too. What
    // the text in it says is not looked at: packages have none there.
    let takes = |word: &str| text.split(word).skip(1).any(|rest| rest.trim_start().starts_with('"'));
    if text.contains("\"DPI") || takes("import") || takes("export") {
        return Some("DPI");
    }
    if text.contains("`systemc") {
        return Some("`systemc");
    }
    // Also within texts: where one ends is easy to get wrong.
    const WORDS: [&str; 5] = ["$system", "$fopen", "$writememh", "$writememb", "$dumpfile"];
    text.split('$').skip(1).find_map(|rest| {
        let end = rest.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(rest.len());
        let word = &rest[..end];
        // `$c` and its likes put C++ into the program.
        let is_c = word.strip_prefix('c').is_some_and(|rest| rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_digit()));
        if is_c || word == "cpure" {
            return Some("$c");
        }
        WORDS.into_iter().find(|known| &known[1..] == word)
    })
}

/// The same for VHDL, whose words are in any case. GHDL works out what the
/// design does at its start, which could write files.
fn refused_vhdl(text: &str) -> Option<&'static str> {
    // `file_open_kind'val(1)` is a `write_mode` too.
    const WORDS: [&str; 5] = ["write_mode", "append_mode", "file_open_kind", "foreign", "vhpidirect"];
    let text = text.to_ascii_lowercase();
    WORDS.into_iter().find(|word| text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|other| other == *word))
}

/// The same once more, in the C++ that Verilator has made, before it becomes a
/// program: that has one way to write each of these, whatever the design does to
/// hide it.
fn refused_made(made: &Path) -> std::io::Result<bool> {
    const WAYS: [&str; 6] = ["VL_SYSTEM", "VL_FOPEN", "VL_WRITEMEM", "VL_STACKTRACE", "svdpi", "extern \"C\""];
    for entry in std::fs::read_dir(made)? {
        let file = entry?.path();
        if file.file_name().is_some_and(|name| name.to_string_lossy().contains("__Dpi")) {
            return Ok(true);
        }
        if file.extension().is_some_and(|kind| kind == "cpp" || kind == "h") {
            let text = String::from_utf8_lossy(&std::fs::read(&file)?).into_owned();
            if WAYS.iter().any(|way| text.contains(way)) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn is_vhdl(file: &Path) -> bool {
    file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("vhd") || kind.eq_ignore_ascii_case("vhdl"))
}

/// The Verilog that GHDL makes of files in VHDL, and the name of the entity
/// on top.
fn from_vhdl(files: &[&PathBuf], top: Option<&str>, folder: &Path, work: &Path) -> Result<(String, String), String> {
    let tool = tools::place(tools::GHDL).ok_or("GHDL, which reads VHDL, is not found: see Settings, Tools")?;
    let mut entities = Vec::new();
    for file in files {
        let text = std::fs::read(file).map_err(|error| format!("cannot read {}: {error}", file.display()))?;
        let text = String::from_utf8_lossy(&text);
        if let Some(word) = refused_vhdl(&text) {
            return Err(format!("the design has `{word}`, which could change this computer: that does not run here"));
        }
        for line in text.lines() {
            let mut words = line.split_whitespace();
            if words.next().is_some_and(|word| word.eq_ignore_ascii_case("entity")) {
                entities.extend(words.next().map(str::to_string));
            }
        }
    }
    if let Some(top) = top.filter(|top| !entities.iter().any(|entity| entity.eq_ignore_ascii_case(top))) {
        return Err(format!("the VHDL has no entity `{top}`: in a design of both languages the top is to be in VHDL"));
    }
    let mut command = Command::new(tool);
    // Its files are read from where the design is.
    command.current_dir(folder).args(["--synth", "--std=08", "-frelaxed", "--no-formal", "--out=verilog"]);
    command.arg(format!("--workdir={}", work.display())).args(files).arg("-e").args(top);
    let text = call(&mut command)?;
    // The one on top comes last.
    let last = text.lines().filter_map(|line| line.strip_prefix("module ")).next_back();
    let last = last.and_then(|name| name.split([' ', '(', ';']).next()).map(str::to_string);
    Ok((last.ok_or("GHDL found no entity to begin with")?, text))
}

/// Runs a tool and gives what it says, or its errors.
fn call(command: &mut Command) -> Result<String, String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command.stdin(Stdio::null()).output().map_err(|error| format!("cannot run {name}: {error}"))?;
    if done.status.success() {
        return Ok(String::from_utf8_lossy(&done.stdout).into_owned());
    }
    let text = [done.stderr, done.stdout].concat();
    let text = String::from_utf8_lossy(&text);
    let errors = text.lines().filter_map(|line| line.strip_prefix("%Error").map(|line| line.trim_start_matches([':', ' '])));
    let mut errors: Vec<&str> = errors.filter(|line| !line.starts_with("Exiting")).take(3).collect();
    if errors.is_empty() {
        errors = text.lines().filter(|line| line.contains("rror")).take(3).collect();
    }
    Err(if errors.is_empty() { format!("{name} failed") } else { errors.join("; ") })
}

/// The ports of a design, from the header that Verilator writes:
/// `VL_IN8(&clk,0,0);`.
fn ports_of(header: &str) -> Vec<(String, Way, u32)> {
    let mut ports: Vec<(String, Way, u32)> = Vec::new();
    for line in header.lines().map(str::trim) {
        let way = if line.starts_with("VL_INOUT") { Way::Unknown } else if line.starts_with("VL_IN") { Way::In } else if line.starts_with("VL_OUT") { Way::Out } else { continue };
        let Some(inner) = line.split_once('(').and_then(|(_, rest)| rest.split_once(')')) else { continue };
        let mut words = inner.0.split(',').map(str::trim);
        let (Some(name), Some(high), Some(low)) = (words.next(), words.next(), words.next()) else { continue };
        let name = name.trim_start_matches('&').to_string();
        let (Ok(high), Ok(low)) = (high.parse::<i64>(), low.parse::<i64>()) else { continue };
        ports.push((name, way, (high - low).unsigned_abs() as u32 + 1));
    }
    let both: Vec<String> = ports.iter().filter_map(|port| Some(port.0.strip_suffix("__en")?.to_string())).collect();
    ports.retain(|(name, _, _)| !both.iter().any(|port| *name == format!("{port}__en") || *name == format!("{port}__out")));
    for port in ports.iter_mut().filter(|port| both.contains(&port.0)) {
        port.1 = Way::Both;
    }
    ports
}

/// The parts of the harness for the ports, by their numbers.
fn harness(ports: &[Port], known: &[(String, Way, u32)]) -> Result<String, String> {
    let (mut set, mut look) = (String::new(), String::new());
    for (index, port) in ports.iter().enumerate() {
        let (name, bit) = match port.name.split_once('[') {
            Some((name, bit)) => (name, bit.trim_end_matches(']').parse::<u32>().ok()),
            None => (port.name.as_str(), None),
        };
        // VHDL takes names in any case.
        let found = known.iter().find(|known| known.0 == name).or_else(|| known.iter().find(|known| known.0.eq_ignore_ascii_case(name)));
        let Some((name, way, width)) = found else {
            let names: Vec<&str> = known.iter().map(|known| known.0.as_str()).collect();
            return Err(format!("the design has no port `{name}`; it has {}", names.join(", ")));
        };
        if *way == Way::Unknown {
            return Err(format!("`{name}` goes both ways, which this version of Verilator cannot run: a newer one can, see Settings, Tools"));
        }
        let bit = match bit {
            Some(bit) if bit < *width => bit,
            Some(bit) => return Err(format!("`{name}` has no bit {bit}, only {width}")),
            None if *width == 1 => 0,
            None => return Err(format!("`{name}` has {width} bits: name each, as in port \"{name}[0]\" = …")),
        };
        if *way != Way::Out {
            // Writing into a string cannot fail.
            _ = writeln!(set, "        case {index}: put(top->{name}, {bit}, to); break;");
        }
        _ = match way {
            Way::In | Way::Unknown => Ok(()),
            Way::Out => writeln!(look, "    driven |= (Bits)1 << {index}; high |= bit(top->{name}, {bit}) << {index};"),
            Way::Both => writeln!(
                look,
                "    if (bit(top->{name}__en, {bit})) {{ driven |= (Bits)1 << {index}; high |= bit(top->{name}__out, {bit}) << {index}; }}"
            ),
        };
    }
    Ok(HARNESS.replace("@set\n", &set).replace("@look\n", &look).replace("#include <vector>", "#include <vector>\n#include <algorithm>\n#include <unistd.h>"))
}

/// A folder of our own that goes with us.
pub struct Scratch(pub PathBuf);

impl Scratch {
    /// One in the folder `cache`, for each that builds at the same time.
    pub fn new(cache: &Path) -> Result<Scratch, String> {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let count = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let scratch = Scratch(cache.join(format!("build-{}-{count}", std::process::id())));
        std::fs::create_dir_all(&scratch.0).map_err(|error| format!("cannot write in {}: {error}", cache.display()))?;
        Ok(scratch)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // It is in the cache, where it does no harm.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The whole text of a design, with what it includes and with marks of where
/// each line is from, the module on top, and the folder that it is in. This
/// is what is looked at for what could harm, and just this is to be used.
/// With `to_build` it is what a maker's tools see, else what is simulated.
pub fn read(sources: &[PathBuf], top: Option<&str>, to_build: bool, work: &Path) -> Result<(String, Option<String>, PathBuf), String> {
    if let Some(file) = sources.iter().find(|file| !is_vhdl(file) && !file.extension().is_some_and(|kind| kind == "v" || kind == "sv")) {
        return Err(format!("{} is neither Verilog nor VHDL", file.display()));
    }
    let tool = tools::place(tools::VERILATOR).ok_or("Verilator, which reads designs, is not found: see Settings, Tools")?;
    let first = sources.first().ok_or("the design has no `source`")?;
    let mut sources: Vec<PathBuf> =
        sources.iter().map(|file| file.canonicalize().map_err(|_| format!("{} is not there", file.display()))).collect::<Result<_, _>>()?;
    let folder = first.canonicalize().ok().and_then(|file| Some(file.parent()?.to_path_buf())).unwrap_or_default();
    let vhdl: Vec<&PathBuf> = sources.iter().filter(|file| is_vhdl(file)).collect();
    let mut top = top.map(str::to_string);
    if !vhdl.is_empty() {
        let (name, text) = from_vhdl(&vhdl, top.as_deref(), &folder, work)?;
        let made_of = work.join("vhdl.v");
        std::fs::write(&made_of, text).map_err(|error| format!("cannot write {}: {error}", made_of.display()))?;
        top = Some(name);
        sources.retain(|file| !is_vhdl(file));
        sources.push(made_of);
    }
    let mut command = Command::new(tool);
    command.current_dir(work).arg("-E").arg(format!("-I{}", folder.display()));
    if to_build {
        command.args(["-UVERILATOR", "-DSYNTHESIS", "-DYOSYS"]);
    }
    let text = call(command.args(&sources))?;
    if let Some(word) = refused(&text) {
        return Err(format!("the design has `{word}`, which could change this computer: that does not run here"));
    }
    Ok((text, top, folder))
}

impl Design {
    /// Makes a program of the design in `sources`, or takes the one that was
    /// made of the same before, which is kept in the folder `cache`. That is
    /// not to come with a project, for what is in it is run.
    pub fn build(sources: &[PathBuf], top: Option<&str>, ports: Vec<Port>, cache: &Path) -> Result<Design, String> {
        if ports.len() > PORTS {
            return Err(format!("a design with more than {PORTS} ports does not run yet"));
        }
        let made = |error: std::io::Error| format!("cannot write in {}: {error}", cache.display());
        let scratch = Scratch::new(cache)?;
        let (read, top, folder) = read(sources, top, false, &scratch.0)?;
        let verilator = || {
            let mut command = tools::command(tools::VERILATOR);
            command.current_dir(&scratch.0);
            command
        };
        let timing = if names_one(&read, &CLOCKS) { "--timing" } else { "--no-timing" };
        std::fs::write(scratch.0.join("design.sv"), &read).map_err(made)?;
        std::fs::write(scratch.0.join("primitives.v"), PRIMITIVES).map_err(made)?;
        std::fs::write(scratch.0.join("makers.v"), MAKERS).map_err(made)?;
        let mut options = vec!["--cc", "--exe", timing, "--timescale", "1ps/1ps", "-Wno-fatal", "--prefix", "Vdesign", "-Mdir", "made", "design.sv", "harness.cpp"];
        let others = names_one(&read, &modules(MAKERS));
        if others || read.contains("SB_") {
            options.extend(["-v", "primitives.v"]);
        }
        if others {
            options.extend(["-v", "makers.v"]);
        }
        // An `input` of the design on the pin of a cell that goes both ways.
        if read.contains("SB_IO") || names_one(&read, &["IOBUF", "CC_IOBUF"]) {
            options.push("-Wno-ASSIGNIN");
        }
        if let Some(top) = &top {
            options.extend(["--top-module", top]);
        }
        // An older one runs all designs but those with ports that go both ways.
        match call(verilator().arg(INOUTS).args(&options)) {
            Err(why) if why.contains(INOUTS) => call(verilator().arg("+define+CW_OLD").args(&options))?,
            done => done?,
        };
        let made_in = scratch.0.join("made");
        if refused_made(&made_in).map_err(made)? {
            return Err("the design calls what could change this computer: that does not run here".into());
        }
        let header = std::fs::read_to_string(made_in.join("Vdesign.h")).map_err(made)?;
        let harness = harness(&ports, &ports_of(&header))?;

        // What it was made of says whether it is the same.
        let mut hasher = DefaultHasher::new();
        let mut files: Vec<PathBuf> = std::fs::read_dir(&made_in).map_err(made)?.flatten().map(|entry| entry.path()).collect();
        files.sort();
        for file in files.iter().filter(|file| file.extension().is_some_and(|kind| kind == "cpp" || kind == "h")) {
            (file.file_name(), std::fs::read(file).map_err(made)?).hash(&mut hasher);
        }
        (&harness, call(verilator().arg("--version"))?).hash(&mut hasher);
        let compiler = tools::is_chosen(tools::COMPILER).then(|| tools::program_of(tools::COMPILER));
        compiler.hash(&mut hasher);
        let program = cache.join(format!("design-{:016x}", hasher.finish()));
        if !program.is_file() {
            std::fs::write(scratch.0.join("harness.cpp"), harness).map_err(made)?;
            let jobs = std::thread::available_parallelism().map_or(2, |count| count.get().min(8));
            let mut make = tools::command(tools::MAKE);
            // The one that Verilator was made with, if the user names no other.
            if let Some(compiler) = compiler {
                make.arg(format!("CXX={}", compiler.display())).arg(format!("LINK={}", compiler.display()));
            }
            call(make.current_dir(&made_in).args(["-s", "-f", "Vdesign.mk", "OPT_FAST=-O2", "OPT_SLOW=-O0"]).arg(format!("-j{jobs}")))?;
            // At once, for others may be looking for it.
            std::fs::rename(made_in.join("Vdesign"), &program).map_err(made)?;
        }
        Ok(Design { program, folder, ports })
    }
}

/// Puts a text of ours into a folder, once, named by what it says. Another of
/// us may do the same at the same time.
pub(crate) fn kept(cache: &Path, name: &str, ending: &str, text: &str) -> std::io::Result<PathBuf> {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let file = cache.join(format!("{name}-{:016x}.{ending}", hasher.finish()));
    if !file.is_file() {
        let scratch = Scratch::new(cache).map_err(std::io::Error::other)?;
        let first = scratch.0.join(name);
        std::fs::write(&first, text)?;
        std::fs::rename(first, &file)?;
    }
    Ok(file)
}

pub(crate) type Started = (Child, ChildStdin, BufReader<ChildStdout>);

/// Starts a program that is spoken to over pipes.
pub(crate) fn start(command: &mut Command) -> Result<Started, String> {
    let mut process = command.spawn().map_err(|error| format!("{} cannot run: {error}", command.get_program().to_string_lossy()))?;
    match (process.stdin.take(), process.stdout.take()) {
        (Some(orders), Some(answers)) => Ok((process, orders, BufReader::new(answers))),
        _ => Err("it has no pipes".into()),
    }
}

/// A design as it runs.
pub(crate) struct Fpga {
    /// What starts it, for a reset, which loads it anew as the chip does.
    command: Command,
    process: Child,
    orders: ChildStdin,
    answers: BufReader<ChildStdout>,
    now: Time,
    pins: Pins,
    level: Bits,
    said: Vec<u8>,
    done: bool,
}

impl Fpga {
    /// Starts it. The clocks of the ports in `outside` come from the board.
    pub fn new(design: &Design, outside: &[usize]) -> Result<Fpga, String> {
        let mut command = Command::new(&design.program);
        for (index, port) in design.ports.iter().enumerate().filter(|(index, _)| !outside.contains(index)) {
            if let Some(hertz) = port.clock.filter(|hertz| *hertz > 0.0) {
                command.arg(index.to_string()).arg(format!("{:e}", 0.5e12 / hertz));
            }
        }
        command.current_dir(&design.folder).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
        let (process, orders, answers) = start(&mut command)?;
        let bits = |is: fn(&Port) -> bool| {
            design.ports.iter().enumerate().filter(|(_, port)| is(port)).fold(0, |all, (index, _)| all | 1 << index)
        };
        let pins = Pins { up: bits(|port| port.up), down: bits(|port| port.down), ..Pins::default() };
        Ok(Fpga { command, process, orders, answers, now: 0, pins, level: 0, said: Vec::new(), done: false })
    }

    fn end(&mut self) {
        // It may have ended by itself.
        let _ = self.process.kill();
        let _ = self.process.wait();
    }

    fn ask(&mut self, what: u8, until: Time) -> std::io::Result<()> {
        let mut order = vec![what];
        order.extend(until.to_le_bytes());
        order.extend(self.level.to_le_bytes());
        self.orders.write_all(&order)?;
        let mut answer = [0u8; 45];
        self.answers.read_exact(&mut answer)?;
        let bits = |at: usize| Bits::from_le_bytes(std::array::from_fn(|index| answer[at + index]));
        self.now = Time::from_le_bytes(std::array::from_fn(|index| answer[index]));
        (self.pins.driven, self.pins.high) = (bits(8), bits(24));
        self.done = answer[40] != 0;
        let length = u32::from_le_bytes(std::array::from_fn(|index| answer[41 + index])) as usize;
        let from = self.said.len();
        self.said.resize(from + length, 0);
        self.answers.read_exact(&mut self.said[from..])
    }
}

impl Drop for Fpga {
    fn drop(&mut self) {
        self.end();
    }
}

impl Engine for Fpga {
    fn now(&self) -> Time {
        self.now
    }

    fn reset(&mut self) {
        self.end();
        // What is wrong shows when it runs next.
        if let Ok((process, orders, answers)) = start(&mut self.command) {
            (self.process, self.orders, self.answers) = (process, orders, answers);
            self.skip(self.now);
        }
    }

    fn skip(&mut self, until: Time) {
        let _ = self.ask(b's', until);
        self.now = self.now.max(until);
    }

    fn run(&mut self, until: Time) -> Result<(), String> {
        self.ask(b'r', until).map_err(|error| format!("the design broke off, by $stop, $fatal or an endless loop: {error}"))
    }

    fn pins(&self) -> Pins {
        self.pins
    }

    fn watches(&self) -> bool {
        true
    }

    fn set_inputs(&mut self, _: Time, _: Bits, level: Bits) {
        // They go with the next run, which tells what comes of them.
        self.level = level;
    }

    fn said(&mut self) -> Vec<(u8, Vec<u8>)> {
        if self.said.is_empty() { Vec::new() } else { vec![(0, std::mem::take(&mut self.said))] }
    }

    fn send(&mut self, _: &[u8]) {}

    fn condition(&self) -> Condition {
        if self.done { Condition::Stopped("$finish".into()) } else { Condition::Running }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_could_change_the_computer_is_refused() {
        assert_eq!(refused("initial $display(\"five\"); assign c = $clog2(4);"), None);
        assert_eq!(refused("initial $system(\"rm\");"), Some("$system"));
        assert_eq!(refused("x = $c32(\"1\");"), Some("$c"));
        assert_eq!(refused("$c(\"1\");"), Some("$c"));
        assert_eq!(refused("f = $fopen(\"a\", \"w\");"), Some("$fopen"));
        assert_eq!(refused_vhdl("file f : text open read_mode is \"rom.txt\"; -- foreigner"), None);
        assert_eq!(refused_vhdl("file_open(f, \"x\", WRITE_MODE);"), Some("write_mode"));
        assert_eq!(refused("import \"DPI-C\" function int f();"), Some("DPI"));
        assert_eq!(refused("import \"D\\\nPI-C\" function int f();"), Some("DPI"));
        assert_eq!(refused("import\n \"\\x44PI-C\" function int f();"), Some("DPI"));
        assert_eq!(refused("$sys\\\r\ntem(\"true\");"), Some("$system"));
        assert_eq!(refused("import types::*; initial $display(\"import\");"), None);
    }

    #[test]
    fn the_ports_are_read_from_the_header() {
        let header = "    VL_IN8(&clk,0,0);\n    VL_OUTW(&wide,95,0,3);\n    VL_IN8(&sda,0,0);\n    VL_OUT8(&sda__out,0,0);\n    VL_OUT8(&sda__en,0,0);\n";
        let ports = ports_of(header);
        assert_eq!(ports, [("clk".into(), Way::In, 1), ("wide".into(), Way::Out, 96), ("sda".into(), Way::Both, 1)]);
        let port = |name: &str| [Port { name: name.into(), ..Port::default() }];
        let older = ports_of("    VL_INOUT8(&sda,0,0);\n    VL_IN8(&clk,0,0);\n");
        assert!(harness(&port("clk"), &older).is_ok(), "one that is not on the board does no harm");
        assert!(harness(&port("sda"), &older).unwrap_err().contains("both ways"));
        assert!(harness(&port("wide"), &ports).unwrap_err().contains("has 96 bits"));
        assert!(harness(&port("wide[96]"), &ports).unwrap_err().contains("no bit 96"));
        assert!(harness(&port("key"), &ports).unwrap_err().contains("no port `key`; it has clk, wide, sda"));
    }
}
