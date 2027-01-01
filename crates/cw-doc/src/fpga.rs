//! The ports of an FPGA's design: which pin each is on, by the nets of the
//! board, and the file that tells the maker's tools.

use std::fmt::Write;
use std::path::PathBuf;

use cw_kicad::sch::{LibPin, PinType};
use cw_lang::ast::Pull;
use cw_lang::{Diagnostic, Span};

use crate::Lowered;

/// `fpga U5 { … }`, with the nets as the schematic has them.
#[derive(Debug, Clone, PartialEq)]
pub struct Fpga {
    pub reference: String,
    pub top: Option<String>,
    pub sources: Vec<(PathBuf, Span)>,
    pub ports: Vec<Port>,
    /// Where the code names the part.
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Port {
    pub name: String,
    pub net: String,
    pub pull: Option<Pull>,
    /// In amperes.
    pub drive: Option<f64>,
    /// The frequency of the clock that comes in there, in hertz.
    pub clock: Option<f64>,
    pub span: Span,
}

/// What a file of constraints is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Lattice iCE40, for nextpnr-ice40.
    Pcf,
    /// Lattice ECP5, for nextpnr-ecp5.
    Lpf,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Pcf => "pcf",
            Format::Lpf => "lpf",
        }
    }
}

/// The FPGA that a symbol is, by the names it goes by, and the format of its
/// constraints if we can write that.
pub fn family(lib_id: &str, value: &str) -> Option<(&'static str, Option<Format>)> {
    let library = lib_id.split(':').next().unwrap_or_default();
    let names = [lib_id.rsplit(':').next().unwrap_or_default().to_uppercase(), value.to_uppercase()];
    let begins = |starts: &[&str]| names.iter().any(|name| starts.iter().any(|start| name.starts_with(start)));
    Some(match () {
        () if begins(&["ICE40", "ICE5LP"]) => ("Lattice iCE40", Some(Format::Pcf)),
        () if begins(&["LFE5U", "ECP5"]) => ("Lattice ECP5", Some(Format::Lpf)),
        () if begins(&["GW1N", "GW2A", "GW5A"]) => ("Gowin", None),
        () if begins(&["XC7", "XC6S", "XC3S"]) => ("AMD Xilinx", None),
        () if begins(&["10M0", "10M1", "10M2", "10M4", "10M5", "EP4CE", "5CE"]) => ("Intel", None),
        () if library.starts_with("FPGA_") => ("FPGA", None),
        () => return None,
    })
}

/// Whether a pin is for signals of the design, and not for the supply or for
/// loading the design.
pub(crate) fn is_free(pin: &LibPin) -> bool {
    let name = pin.name.to_uppercase();
    let bank = |start: &str| name.strip_prefix(start).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
    let is_io = name.starts_with("IO") || ["PL", "PR", "PT", "PB", "RGB"].into_iter().any(bank);
    let power = matches!(pin.pin_type, PinType::PowerIn | PinType::PowerOut | PinType::NoConnect);
    let loads = name.contains("SPI") || ["_SS", "_SCK", "_SDO", "_SDI"].iter().any(|end| name.ends_with(end));
    is_io && !power && !loads
}

/// The name of the pin that feeds the bank of a pin, as far as it is known: by
/// the name of the pin itself, by the units of KiCad's symbol, or for an iCE40
/// by the side it is on.
pub(crate) fn bank_feed(lib_id: &str, value: &str, pin: &LibPin, all: &[&LibPin]) -> Option<String> {
    let (family, _) = family(lib_id, value)?;
    let name = pin.name.to_uppercase();
    let feed = |number: &str| {
        let is = |name: &str| {
            let digits = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
            cw_kicad::installed::feeds_bank(name) && &name[digits..] == number
        };
        all.iter().find(|pin| is(&pin.name.to_uppercase())).map(|pin| pin.name.clone())
    };
    // `IO_L6P_T0_16` of AMD is in bank 16.
    if family == "AMD Xilinx" {
        return feed(name.rsplit('_').next()?);
    }
    let drawn = cw_kicad::installed::symbol(lib_id).ok();
    if let Some(feed) = drawn.and_then(|drawn| drawn.banks.get(&pin.number).cloned()) {
        return Some(feed);
    }
    if family != "Lattice iCE40" {
        return None;
    }
    let (side, rest) = name.split_once('_')?;
    let place: u32 = rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()?;
    let names = [lib_id.rsplit(':').next().unwrap_or_default().to_uppercase(), value.to_uppercase()];
    // These have banks at the top and the bottom alone, two of them there.
    let small = names.iter().any(|name| ["ICE40UP", "ICE5LP"].iter().any(|start| name.starts_with(start)));
    feed(match side {
        "IOT" => "0",
        "IOB" if small && place < 10 => "2",
        "IOB" if small => "1",
        "IOR" => "1",
        "IOB" => "2",
        "IOL" => "3",
        _ => return None,
    })
}

/// The nets on the pins of a part, each with the numbers of its pins and
/// whether these are free for the design.
fn wired<'a>(lowered: &'a Lowered, reference: &str) -> Vec<(&'a cw_netlist::Net, Vec<&'a LibPin>)> {
    let netlist = &lowered.netlist;
    let Some(symbol) = netlist.symbols.iter().find(|symbol| crate::lower::symbol_reference(symbol).as_deref() == Some(reference))
    else {
        return Vec::new();
    };
    let Some(kind) = lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id) else { return Vec::new() };
    let on = netlist.nets.iter().map(|net| {
        let numbers = net.pins.iter().filter(|pin| pin.symbol == symbol.uuid);
        let pins = numbers.filter_map(|pin| kind.pins.iter().find(|known| known.number == pin.number));
        (net, pins.collect::<Vec<_>>())
    });
    on.filter(|(_, pins)| !pins.is_empty()).collect()
}

/// The nets of a part that a design could use: those with a name, and how
/// many have none.
pub fn free_nets(lowered: &Lowered, reference: &str) -> (Vec<String>, usize) {
    let nets = wired(lowered, reference);
    let free = nets.iter().filter(|(net, pins)| net.pins.len() > pins.len() && pins.iter().any(|pin| is_free(pin)));
    let (mut named, others): (Vec<_>, Vec<_>) = free.map(|(net, _)| net.name.clone()).partition(|name| is_named(name));
    // The netlist has them in no order.
    named.sort();
    (named, others.len())
}

/// Whether the code gives a net its name.
pub fn is_named(net: &str) -> bool {
    !net.is_empty() && !net.contains('.') && uuid::Uuid::parse_str(net).is_err()
}

fn format_of(lowered: &Lowered, reference: &str) -> Option<(&'static str, Option<Format>)> {
    let symbols = &mut lowered.netlist.symbols.iter();
    let symbol = symbols.find(|symbol| crate::lower::symbol_reference(symbol).as_deref() == Some(reference))?;
    let value = symbol.properties.iter().find(|property| property.name == "Value");
    family(&symbol.lib_id, value.map_or("", |value| value.value.as_str()))
}

/// The names that the part of an FPGA goes by, in capitals: that of its symbol
/// and its value.
pub fn names(lowered: &Lowered, fpga: &Fpga) -> Vec<String> {
    let mut symbols = lowered.netlist.symbols.iter();
    let Some(symbol) = symbols.find(|symbol| crate::lower::symbol_reference(symbol).as_deref() == Some(&fpga.reference)) else {
        return Vec::new();
    };
    let value = symbol.properties.iter().find(|property| property.name == "Value").map(|value| value.value.as_str());
    let names = [symbol.lib_id.rsplit(':').next(), value];
    names.into_iter().flatten().map(str::to_uppercase).collect()
}

/// What an FPGA is called, for a message about it: `Lattice iCE40`.
pub fn maker(lowered: &Lowered, fpga: &Fpga) -> Option<(&'static str, Option<Format>)> {
    format_of(lowered, &fpga.reference)
}

/// Whether a pin reaches the clock lines of the chip at once, by its name:
/// `IOT_46b_G0`, `IOB_35_GBIN5`, `PB19A/PCLKT5_0`.
pub(crate) fn takes_clock(pin: &LibPin) -> bool {
    pin.name.to_uppercase().split(['_', '/']).any(|word| {
        let digit = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
        ["G", "GBIN", "PCLKT"].iter().any(|start| word.strip_prefix(start).is_some_and(digit))
    })
}

/// The number of the pin that a port is on.
pub fn pin_of(lowered: &Lowered, fpga: &Fpga, port: &Port) -> Option<String> {
    let nets = wired(lowered, &fpga.reference);
    let pins = nets.iter().find(|(net, _)| net.name == port.net).map(|(_, pins)| pins)?;
    Some(pins.iter().find(|pin| is_free(pin)).or(pins.first())?.number.clone())
}

/// The file of constraints of a design, and its format.
pub fn constraints(lowered: &Lowered, fpga: &Fpga) -> Option<(Format, String)> {
    let format = format_of(lowered, &fpga.reference)?.1?;
    let mut text = format!("# The pins of {}, by Circuitwright: change the board or the code, not this.\n", fpga.reference);
    for port in &fpga.ports {
        let Some(number) = pin_of(lowered, fpga, port) else { continue };
        let name = &port.name;
        let mhz = port.clock.map(|hertz| hertz / 1e6);
        // Writing into a string cannot fail.
        _ = match format {
            Format::Pcf => {
                let pull = if port.pull == Some(Pull::Up) { "-pullup yes " } else { "" };
                _ = writeln!(text, "set_io {pull}{name} {number}");
                mhz.map_or(Ok(()), |mhz| writeln!(text, "set_frequency {name} {mhz}"))
            }
            Format::Lpf => {
                _ = writeln!(text, "LOCATE COMP \"{name}\" SITE \"{number}\";");
                let pull = port.pull.map(|pull| match pull {
                    Pull::Up => " PULLMODE=UP".to_string(),
                    Pull::Down => " PULLMODE=DOWN".to_string(),
                });
                let drive = port.drive.map(|amps| format!(" DRIVE={}", (amps * 1e3).round()));
                if pull.is_some() || drive.is_some() {
                    let (pull, drive) = (pull.unwrap_or_default(), drive.unwrap_or_default());
                    _ = writeln!(text, "IOBUF PORT \"{name}\"{pull}{drive};");
                }
                mhz.map_or(Ok(()), |mhz| writeln!(text, "FREQUENCY PORT \"{name}\" {mhz} MHZ;"))
            }
        };
    }
    Some((format, text))
}

/// What is wrong with the ports, or cannot be told to the tools.
pub fn problems(lowered: &Lowered) -> Vec<Diagnostic> {
    let mut found = Vec::new();
    for fpga in &lowered.fpgas {
        let name = lowered.paths.get(&fpga.reference).unwrap_or(&fpga.reference);
        let mut tell = |span: Span, message: String| found.push(Diagnostic::warning(span, message));
        let known = format_of(lowered, &fpga.reference);
        let format = known.and_then(|known| known.1);
        match known {
            None => tell(fpga.span, format!("`{name}` is no FPGA that is known here: no file of its pins is written")),
            Some((family, None)) => {
                tell(fpga.span, format!("no file of the pins of `{name}` is written: {family} is not supported yet, only Lattice's iCE40 and ECP5"));
            }
            _ => {}
        }
        for (file, span) in fpga.sources.iter().filter(|(file, _)| !file.is_file()) {
            tell(*span, format!("{} is not there", file.display()));
        }
        let nets = wired(lowered, &fpga.reference);
        for port in &fpga.ports {
            match nets.iter().find(|(net, _)| net.name == port.net) {
                None => tell(port.span, format!("`{}` has no pin: `{name}` is not on its net", port.name)),
                Some((_, pins)) if pins.len() > 1 => {
                    let numbers: Vec<&str> = pins.iter().map(|pin| pin.number.as_str()).collect();
                    tell(port.span, format!("the net of `{}` is on several pins of `{name}`, {}: only one is used", port.name, numbers.join(", ")));
                }
                _ => {}
            }
            if format == Some(Format::Pcf) {
                let unsaid = [(port.pull == Some(Pull::Down), "pull down"), (port.drive.is_some(), "drive")];
                for (_, what) in unsaid.iter().filter(|unsaid| unsaid.0) {
                    tell(port.span, format!("a PCF file has no word for `{what}`: set it in the design"));
                }
            }
        }
        let open = nets.iter().filter(|(net, pins)| {
            net.pins.len() > pins.len() && pins.iter().any(|pin| is_free(pin)) && !fpga.ports.iter().any(|port| port.net == net.name)
        });
        let mut open: Vec<String> = open.map(|(net, pins)| match is_named(&net.name) {
            true => format!("`{}`", net.name),
            false => format!("pin {}", pins[0].number),
        }).collect();
        open.sort();
        if !open.is_empty() {
            tell(fpga.span, format!("`{name}` has no port for {}", open.join(", ")));
        }
    }
    found
}
