//! ST's microcontrollers with an Arm core, by Renode: it has the processor, and
//! `stm32.cs`, which it is started with, all that is at the pins. `remote.rs`
//! has the talk with it, over a socket of this computer.

use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use cw_core::tools;

use crate::image::Image;
use crate::remote::{Link, Process, Remote};

const HARNESS: &str = include_str!("stm32.cs");
/// Which signals a pin can have, by its alternate function, and of an F1 by
/// the remap of the part. Made from ST's STM32_open_pin_data: BSD licence,
/// Copyright (c) 2020, STMicroelectronics.
const PINS: &str = include_str!("stm32.txt");
/// Renode is slow to start, and slower yet on a computer that is busy.
const PATIENCE: Duration = Duration::from_secs(60);
/// That of which we know that it does.
const KNOWN: &str = "1.17";
/// The most memory that Renode may take for its own, in hexadecimal: 1 GB.
const MEMORY: &str = "40000000";

/// Chips with the same things at the same places.
#[derive(Debug, PartialEq)]
struct Kind {
    /// Their name without the letters for the package and the size.
    name: &'static str,
    /// What `stm32.cs` calls the family.
    family: &'static str,
    /// Their part of `PINS`.
    pins: &'static str,
    /// How much memory they have, in KB, from a size of the flash on.
    ram: &'static [(u32, u32)],
}

const fn kind(name: &'static str, family: &'static str, pins: &'static str, ram: &'static [(u32, u32)]) -> Kind {
    Kind { name, family, pins, ram }
}

/// Only those whose family passes the programs of `tests/stm32.rs`.
const KINDS: [Kind; 77] = [
    kind("STM32F030", "f0", "f0", &[(16, 4), (64, 8), (256, 32)]),
    kind("STM32F031", "f0", "f031", &[(16, 4)]),
    kind("STM32F042", "f0", "f042", &[(16, 6)]),
    kind("STM32F051", "f0", "f0", &[(16, 8)]),
    kind("STM32F070", "f0", "f0", &[(32, 6), (128, 16)]),
    kind("STM32F071", "f0", "f0", &[(64, 16)]),
    kind("STM32F072", "f0", "f0", &[(64, 16)]),
    kind("STM32F091", "f0", "f0", &[(128, 32)]),
    kind("STM32F103", "f1", "f1", &[(16, 6), (32, 10), (64, 20), (256, 48), (384, 64), (768, 96)]),
    kind("STM32F401", "f4", "f4", &[(128, 64), (384, 96)]),
    kind("STM32F405", "f4", "f4", &[(512, 128)]),
    kind("STM32F407", "f4", "f4", &[(512, 128)]),
    kind("STM32F411", "f4", "f4", &[(256, 128)]),
    kind("STM32F415", "f4", "f4", &[(1024, 128)]),
    kind("STM32F417", "f4", "f4", &[(512, 128)]),
    kind("STM32F446", "f4", "f4", &[(256, 128)]),
    kind("STM32G030", "g0", "g0", &[(32, 8)]),
    kind("STM32G031", "g0", "g0", &[(16, 8)]),
    kind("STM32G041", "g0", "g0", &[(32, 8)]),
    kind("STM32G050", "g0", "g0", &[(32, 18)]),
    kind("STM32G051", "g0", "g0", &[(32, 18)]),
    kind("STM32G061", "g0", "g0", &[(32, 18)]),
    kind("STM32G070", "g0", "g0", &[(128, 36)]),
    kind("STM32G071", "g0", "g0", &[(16, 36)]),
    kind("STM32G081", "g0", "g0", &[(128, 36)]),
    kind("STM32G0B0", "g0", "g0", &[(512, 144)]),
    kind("STM32G0B1", "g0", "g0", &[(128, 144)]),
    kind("STM32G0C1", "g0", "g0", &[(256, 144)]),
    kind("STM32L011", "l0", "l021", &[(8, 2)]),
    kind("STM32L021", "l0", "l021", &[(8, 2)]),
    kind("STM32L031", "l0", "l031", &[(16, 8)]),
    kind("STM32L041", "l0", "l031", &[(16, 8)]),
    kind("STM32L051", "l0", "l0", &[(32, 8)]),
    kind("STM32L052", "l0", "l0", &[(32, 8)]),
    kind("STM32L053", "l0", "l0", &[(32, 8)]),
    kind("STM32L062", "l0", "l0", &[(32, 8)]),
    kind("STM32L063", "l0", "l0", &[(32, 8)]),
    kind("STM32L071", "l0", "l0", &[(64, 20)]),
    kind("STM32L072", "l0", "l0", &[(64, 20)]),
    kind("STM32L073", "l0", "l0", &[(64, 20)]),
    kind("STM32L081", "l0", "l0", &[(64, 20)]),
    kind("STM32L082", "l0", "l0", &[(64, 20)]),
    kind("STM32L083", "l0", "l0", &[(64, 20)]),
    kind("STM32L412", "l4", "l4", &[(64, 40)]),
    kind("STM32L422", "l4", "l4", &[(64, 40)]),
    kind("STM32L431", "l4", "l4", &[(128, 64)]),
    kind("STM32L432", "l4", "l4", &[(128, 64)]),
    kind("STM32L433", "l4", "l4", &[(128, 64)]),
    kind("STM32L442", "l4", "l4", &[(128, 64)]),
    kind("STM32L443", "l4", "l4", &[(128, 64)]),
    kind("STM32L451", "l4", "l4", &[(256, 160)]),
    kind("STM32L452", "l4", "l4", &[(256, 160)]),
    kind("STM32L462", "l4", "l4", &[(256, 160)]),
    kind("STM32L471", "l4", "l4", &[(256, 96)]),
    kind("STM32L475", "l4", "l4", &[(256, 96)]),
    kind("STM32L476", "l4", "l4", &[(256, 96)]),
    kind("STM32L486", "l4", "l4", &[(256, 96)]),
    kind("STM32L496", "l4", "l4", &[(512, 320)]),
    kind("STM32L4A6", "l4", "l4", &[(512, 320)]),
    kind("STM32G431", "g4", "g4", &[(32, 32)]),
    kind("STM32G441", "g4", "g4", &[(128, 32)]),
    kind("STM32G471", "g4", "g4", &[(256, 128)]),
    kind("STM32G473", "g4", "g4", &[(128, 128)]),
    kind("STM32G474", "g4", "g4", &[(128, 128)]),
    kind("STM32G483", "g4", "g4", &[(512, 128)]),
    kind("STM32G484", "g4", "g4", &[(512, 128)]),
    kind("STM32G491", "g4", "g4", &[(256, 112)]),
    kind("STM32G4A1", "g4", "g4", &[(512, 112)]),
    kind("STM32H723", "h7", "h72", &[(128, 128)]),
    kind("STM32H725", "h7", "h72", &[(128, 128)]),
    kind("STM32H730", "h7", "h72", &[(128, 128)]),
    kind("STM32H733", "h7", "h72", &[(128, 128)]),
    kind("STM32H735", "h7", "h72", &[(128, 128)]),
    kind("STM32H742", "h7", "h7", &[(128, 128)]),
    kind("STM32H743", "h7", "h7", &[(128, 128)]),
    kind("STM32H750", "h7", "h7", &[(128, 128)]),
    kind("STM32H753", "h7", "h7", &[(128, 128)]),
];

/// The flash by the letter for it, in KB.
fn size_of(letter: u8) -> Option<u32> {
    Some(match letter {
        b'3' => 8,
        b'4' => 16,
        b'6' => 32,
        b'8' => 64,
        b'B' => 128,
        b'Z' => 192,
        b'C' => 256,
        b'D' => 384,
        b'E' => 512,
        b'F' => 768,
        b'G' => 1024,
        b'I' => 2048,
        _ => return None,
    })
}

/// An STM32 that we know.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Chip {
    kind: &'static Kind,
    /// In KB.
    flash: u32,
}

impl Chip {
    /// The chip that a part is, by the name of its symbol or its value:
    /// `STM32F103C8T6`, `STM32F401CCUx`.
    pub fn of(name: &str) -> Option<Chip> {
        // KiCad's libraries have such a name too: `MCU_ST_STM32F1`.
        let name = name.rsplit(':').next()?.to_uppercase();
        let after = &name[name.find("STM32")?..];
        let (line, rest) = (after.get(..9)?, after.get(9..)?.as_bytes());
        // Of a G0 with two letters after its line the second is the size too.
        let flash = rest.get(1).copied().and_then(size_of)?;
        KINDS.iter().find(|kind| kind.name == line).map(|kind| Chip { kind, flash })
    }

    /// As one writes it: `STM32F103`.
    pub fn name(&self) -> &'static str {
        self.kind.name
    }

    /// `f1`, as ST calls its packages of drivers.
    pub fn family(&self) -> &'static str {
        self.kind.family
    }

    /// The lines that run here, as one writes them.
    pub fn all() -> impl Iterator<Item = &'static str> {
        KINDS.iter().map(|kind| kind.name)
    }

    /// Where its first two serial ports can send: the port, the pin and the
    /// function that the pin needs.
    pub fn consoles(&self) -> Vec<(u8, u8, u8)> {
        let lines = PINS.lines().filter_map(|line| line.strip_prefix(self.kind.pins)?.strip_prefix(' '));
        let places = lines.filter_map(|line| {
            let (signal, places) = line.split_once(' ')?;
            let unit = signal.strip_prefix('U')?.strip_suffix('T')?.parse().ok().filter(|unit| *unit < 3)?;
            Some(places.split(' ').filter_map(move |place| {
                let (pin, function) = place.split_once(':')?;
                // At its usual place an F1 needs nothing.
                Some((unit, self.pin(pin)?.0, function.parse().ok()?))
            }))
        });
        places.flatten().filter(|(_, _, function)| self.kind.family != "f1" || *function == 0).collect()
    }

    /// The number of a pin and what it is called, by its name in a symbol:
    /// `PA5`, `PC14-OSC32_IN`.
    pub fn pin(&self, name: &str) -> Option<(u8, String)> {
        name.to_uppercase().split(['/', '-', '_', '(', ')', ' ']).find_map(|word| {
            let rest = word.strip_prefix('P')?;
            let port = *rest.as_bytes().first().filter(|port| (b'A'..=b'H').contains(port))?;
            let bit: u8 = rest.get(1..)?.parse().ok().filter(|bit| *bit < 16)?;
            Some((16 * (port - b'A') + bit, word.to_string()))
        })
    }

    /// Where its crystal is.
    pub fn crystal(&self) -> u8 {
        match self.kind.family {
            "f1" => 3 * 16,
            "f4" | "l0" | "l4" | "h7" => 7 * 16,
            _ => 5 * 16,
        }
    }

    /// The flash and the memory, in KB.
    pub fn sizes(&self) -> (u32, u32) {
        let ram = self.kind.ram.iter().rev().find(|(from, _)| *from <= self.flash).unwrap_or(&self.kind.ram[0]);
        (self.flash, ram.1)
    }
}

/// A chip that is ready to run its program.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub chip: Chip,
    /// Of its crystal, 0 if nothing says so.
    crystal: f64,
    flash: Vec<u8>,
    renode: PathBuf,
    /// A folder of the user's, for what Renode keeps.
    cache: PathBuf,
}

impl Board {
    /// Puts a program on a chip with a crystal of so many hertz.
    pub fn new(chip: Chip, image: &Image, crystal: Option<f64>, cache: &Path) -> Result<Board, String> {
        const FLASH: u32 = 0x0800_0000;
        let renode = tools::place(tools::RENODE).ok_or("Renode, which runs the programs of STM32 chips, is not found: see Settings, Tools")?;
        let end = |(at, bytes): &(u32, Vec<u8>)| at.saturating_sub(FLASH) as usize + bytes.len();
        let size = image.parts.iter().map(end).max().unwrap_or(0);
        if size > chip.flash as usize * 1024 {
            return Err(format!("the program has {} KB, and the {} there has {} KB of flash", size.div_ceil(1024), chip.name(), chip.flash));
        }
        if image.parts.iter().all(|(at, _)| *at != FLASH) {
            return Err("the program does not begin where the flash does: one that a bootloader starts does not run here".into());
        }
        let mut flash = vec![0xff; size];
        for (at, bytes) in &image.parts {
            let at = (at - FLASH) as usize;
            flash[at..at + bytes.len()].copy_from_slice(bytes);
        }
        let crystal = crystal.unwrap_or(0.0);
        if crystal != 0.0 && !(1e6..=50e6).contains(&crystal) {
            return Err(format!("an {} takes a crystal of 4 to 48 MHz, not one of {crystal} Hz", chip.name()));
        }
        Ok(Board { chip, crystal, flash, renode, cache: cache.to_path_buf() })
    }
}

/// Reads what Renode has to say, as long as it runs, and passes on the first
/// of it: why it ends, if it does.
fn listen(said: Option<impl Read + Send + 'static>) -> Receiver<String> {
    let (tell, why) = channel();
    std::thread::spawn(move || {
        let lines = said.into_iter().flat_map(|said| BufReader::new(said).split(b'\n')).map_while(Result::ok);
        for line in lines.filter(|line| !line.trim_ascii().is_empty()) {
            let _ = tell.send(String::from_utf8_lossy(&line).trim().chars().take(300).collect());
        }
    });
    why
}

/// Starts a chip whose converter has `full` volts as its reference.
pub(crate) fn run(board: &Board, full: f64) -> Result<Remote, String> {
    let io = |error: std::io::Error| format!("Renode did not start: {error}");
    std::fs::create_dir_all(&board.cache).map_err(io)?;
    // Next to what is ours there, so that two versions of us do not meet.
    let harness = crate::design::kept(&board.cache, "stm32", "cs", HARNESS).map_err(io)?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(io)?;
    listener.set_nonblocking(true).map_err(io)?;
    let port = listener.local_addr().map_err(io)?.port();
    // Whoever else calls there does not know this.
    let word = format!("{:016x}{:016x}", RandomState::new().hash_one(port), RandomState::new().hash_one(std::process::id()));
    // It goes on after an error, to its end.
    let config = crate::design::kept(&board.cache, "renode", "config", "[monitor]\nbreak-script-on-exception = False\n").map_err(io)?;
    let quoted = harness.display().to_string().replace(' ', "\\ ");
    let mut command = tools::command(tools::RENODE);
    // Never with its console: that takes all of the memory once nobody is at
    // the other end.
    command.args(["--disable-xwt", "--plain", "--hide-log", "--port", "-1", "--config"]).arg(config);
    command.arg("-e").arg(format!("logLevel 3; i @{quoted}; emulation Circuitwright {port} \"{word}\"; quit"));
    command.env("DOTNET_GCHeapHardLimit", MEMORY);
    command.current_dir(&board.cache).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    let process = command.spawn().map_err(|error| format!("{} cannot run: {error}", board.renode.display()))?;
    let mut process = Process(process);
    let wrong = listen(process.0.stderr.take());
    let end = Instant::now() + PATIENCE;
    let stream = loop {
        match listener.accept() {
            Ok((mut stream, _)) => {
                let mut told = vec![0; word.len()];
                stream.set_nonblocking(false).and_then(|()| stream.set_read_timeout(Some(Duration::from_secs(5)))).map_err(io)?;
                if stream.read_exact(&mut told).is_ok() && told == word.as_bytes() {
                    stream.set_read_timeout(None).and_then(|()| stream.set_nodelay(true)).map_err(io)?;
                    break stream;
                }
            }
            Err(_) => {
                let why = match process.0.try_wait().map_err(io)? {
                    Some(status) => wrong.recv_timeout(Duration::from_secs(1)).unwrap_or(format!("it ended with {status}, as one of another version than {KNOWN} may")),
                    _ if Instant::now() > end => "it takes too long".into(),
                    None => {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                };
                return Err(format!("Renode did not start: {why}; see Settings, Tools"));
            }
        }
    };
    let (kind, (flash, ram)) = (board.chip.kind, board.chip.sizes());
    let mut facts = format!("{} {} {:.0} {full} {} {}", kind.family, ram * 1024, board.crystal, flash * 1024, kind.name);
    for line in PINS.lines().filter_map(|line| line.strip_prefix(kind.pins)?.strip_prefix(' ')) {
        facts += "\n";
        facts += line;
    }
    let mut orders = stream.try_clone().map_err(io)?;
    for bytes in [facts.as_bytes(), &board.flash] {
        orders.write_all(&(bytes.len() as u32).to_le_bytes()).and_then(|()| orders.write_all(bytes)).map_err(io)?;
    }
    let answers = Box::new(BufReader::new(stream));
    let arch = crate::debug::Arch::CortexM { floats: ["f4", "l4", "g4", "h7"].contains(&board.chip.family()) };
    Remote::new(Link { name: "Renode", _process: process, orders: Box::new(orders), answers, fixed: None, analog: Vec::new(), arch, cores: 1, words: Default::default() })
        .map_err(|error| wrong.recv_timeout(Duration::from_secs(1)).map_or_else(|_| io(error), |why| format!("Renode did not start: {why}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chip_is_known_by_its_names() {
        let sizes = |text: &str| Chip::of(text).map(|chip| (chip.name(), chip.sizes()));
        for (text, name, flash, ram) in [
            ("MCU_ST_STM32F1:STM32F103C8Tx", "STM32F103", 64, 20),
            ("stm32f103rb", "STM32F103", 128, 20),
            ("STM32F103VET6", "STM32F103", 512, 64),
            ("STM32F401CCUx", "STM32F401", 256, 64),
            ("STM32F411CEU6", "STM32F411", 512, 128),
            ("STM32F030F4P6", "STM32F030", 16, 4),
            ("STM32G031K8Tx", "STM32G031", 64, 8),
        ] {
            assert_eq!(sizes(text), Some((name, (flash, ram))), "{text}");
        }
        for text in ["STM32H747XI", "STM32F103", "ATmega328P", "STM32"] {
            assert_eq!(sizes(text), None, "{text}");
        }
        let chip = Chip::of("STM32F103C8T6").unwrap();
        let pin = |name: &str| chip.pin(name);
        assert_eq!(pin("PB6"), Some((22, "PB6".into())));
        assert_eq!(pin("PC14-OSC32_IN"), Some((46, "PC14".into())));
        assert_eq!([pin("PDR_ON"), pin("VDD"), pin("PI3"), pin("PA16")], [None, None, None, None]);
    }

    /// Each signal of a family is at some pin of the chip.
    #[test]
    fn the_pins_are_those_of_the_chips() {
        let all: Vec<&str> = PINS.lines().map(|line| line.split(' ').next().unwrap()).collect();
        assert!(KINDS.iter().all(|kind| all.contains(&kind.pins)));
        let line = |start: &str| PINS.lines().find_map(|line| line.strip_prefix(start)).unwrap();
        assert_eq!(line("f1 U1T"), " PA9:0 PB6:1");
        assert_eq!(line("f4 I1C"), " PB6:4 PB8:4");
    }
}
