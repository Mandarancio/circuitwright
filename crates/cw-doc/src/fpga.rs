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
    /// AMD's 7 series, for openXC7 and Vivado.
    Xdc,
    /// Cologne Chip's GateMate, for nextpnr-himbaechel and its own p_r.
    Ccf,
    /// Gowin, for nextpnr-himbaechel and its own tools.
    Cst,
}

/// The families that a file of pins is written for.
pub const SUPPORTED: &str = "Lattice's iCE40 and ECP5, AMD's 7 series, Cologne Chip's GateMate and Gowin's GW1N, GW2A and GW5A";

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Pcf => "pcf",
            Format::Lpf => "lpf",
            Format::Xdc => "xdc",
            Format::Ccf => "ccf",
            Format::Cst => "cst",
        }
    }

    /// What a pin can be told to drive, in milliamperes; none when any number
    /// is passed on.
    fn drives(self) -> &'static [u32] {
        match self {
            Format::Pcf | Format::Lpf => &[],
            Format::Xdc => &[4, 8, 12, 16],
            Format::Ccf => &[3, 6, 9, 12],
            Format::Cst => &[4, 8, 12, 16, 24],
        }
    }

    /// The one that does for so many amperes, and whether it is just that.
    fn drive(self, amps: f64) -> (u32, bool) {
        let asked = (amps * 1e3).round() as u32;
        let steps = self.drives();
        let taken = steps.iter().copied().find(|step| *step >= asked).or(steps.last().copied()).unwrap_or(asked);
        (taken, taken == asked)
    }

    /// Whether the clocks go into a file of their own, in the words of
    /// Synopsys: `U5.sdc`.
    pub fn clocks_apart(self) -> bool {
        matches!(self, Format::Ccf | Format::Cst)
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
        () if begins(&["GW1N", "GW2A", "GW5A"]) => ("Gowin", Some(Format::Cst)),
        () if begins(&["CCGM1"]) => ("Cologne Chip GateMate", Some(Format::Ccf)),
        () if begins(&["XC7A", "XC7K", "XC7S", "XC7Z"]) => ("AMD Xilinx", Some(Format::Xdc)),
        () if begins(&["XC7", "XC6", "XC3S"]) => ("AMD Xilinx", None),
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
    // `CLK0/IO_SB_A8` of a GateMate.
    let is_io = name.starts_with("IO") || name.split('/').any(|word| word.starts_with("IO_")) || ["PL", "PR", "PT", "PB", "RGB"].into_iter().any(bank);
    let power = matches!(pin.pin_type, PinType::PowerIn | PinType::PowerOut | PinType::NoConnect);
    // What the three other makers call the pins of the flash, of JTAG and of the
    // start.
    const LOADS: [&str; 19] = [
        "MOSI", "DIN", "FCS", "D02", "D03", "PUDC", "JTAG", "CFG", "POR", "JTAGSEL", "TMS", "TCK", "TDI", "TDO", "MCLK", "MCS", "DONE", "READY",
        "RECONFIG",
    ];
    let loads = name.contains("SPI")
        || ["_SS", "_SCK", "_SDO", "_SDI"].iter().any(|end| name.ends_with(end))
        || name.split(['/', '_', '{', '}', '~']).any(|word| LOADS.contains(&word));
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
    // `IO_SB_A8` is in the bank SB.
    if family == "Cologne Chip GateMate" {
        let bank = format!("VDD_{}", pad_of(&name)?.split('_').nth(1)?);
        return all.iter().any(|pin| pin.name.to_uppercase() == bank).then_some(bank);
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

/// What the GateMate's tools call a pin: `IO_SB_A8` of `CLK0/IO_SB_A8`.
fn pad_of(name: &str) -> Option<String> {
    let name = name.to_uppercase();
    name.split('/').find(|word| word.starts_with("IO_")).map(str::to_string)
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
/// `IOT_46b_G0`, `IOB_35_GBIN5`, `PB19A/PCLKT5_0`, `IO_L12P_T1_MRCC_14`,
/// `CLK0/IO_SB_A8`, `IOL11A/GCLKT_6`. Of a pair it is the positive one.
pub(crate) fn takes_clock(pin: &LibPin) -> bool {
    let name = pin.name.to_uppercase();
    if let Some(pair) = name.strip_prefix("IO_L").filter(|name| name.contains("_MRCC") || name.contains("_SRCC")) {
        return pair.split('_').next().is_some_and(|pair| pair.ends_with('P'));
    }
    name.split(['_', '/']).any(|word| {
        let digit = |rest: &str| rest.starts_with(|c: char| c.is_ascii_digit());
        word == "GCLKT" || ["G", "GBIN", "PCLKT", "GCLKT", "CLK"].iter().any(|start| word.strip_prefix(start).is_some_and(digit))
    })
}

/// The number of the pin that a port is on.
pub fn pin_of(lowered: &Lowered, fpga: &Fpga, port: &Port) -> Option<String> {
    let nets = wired(lowered, &fpga.reference);
    let pins = nets.iter().find(|(net, _)| net.name == port.net).map(|(_, pins)| pins)?;
    Some(pins.iter().find(|pin| is_free(pin)).or(pins.first())?.number.clone())
}

/// The voltage of the bank that a pin is in, as far as the code tells it: by
/// the pin that feeds it, or when all banks have the same.
fn volts_of(lowered: &Lowered, reference: &str, number: &str) -> Option<f64> {
    let nets = wired(lowered, reference);
    let netlist = &lowered.netlist;
    let symbol = netlist.symbols.iter().find(|symbol| crate::lower::symbol_reference(symbol).as_deref() == Some(reference))?;
    let kind = lowered.library.iter().find(|kind| kind.lib_id == symbol.lib_id)?;
    let value = symbol.properties.iter().find(|property| property.name == "Value").map_or("", |value| value.value.as_str());
    let all: Vec<&LibPin> = kind.pins.iter().collect();
    let pin = all.iter().find(|pin| pin.number == number)?;
    let stated = crate::lint::voltages(&lowered.schematic);
    let on = |is: &dyn Fn(&LibPin) -> bool| -> Vec<f64> {
        nets.iter().filter(|(_, pins)| pins.iter().any(|pin| is(pin))).filter_map(|(net, _)| stated.get(&net.name).copied()).collect()
    };
    if let Some(feed) = bank_feed(&symbol.lib_id, value, pin, &all) {
        return on(&|pin| pin.name.eq_ignore_ascii_case(&feed)).first().copied();
    }
    let feeds = on(&|pin| cw_kicad::installed::feeds_bank(&pin.name.to_uppercase()));
    feeds.first().copied().filter(|first| feeds.iter().all(|volts| volts == first))
}

/// What AMD and Gowin call the levels of a pin at such a voltage.
fn standard(volts: f64) -> Option<&'static str> {
    [(3.3, "LVCMOS33"), (2.5, "LVCMOS25"), (1.8, "LVCMOS18"), (1.5, "LVCMOS15"), (1.2, "LVCMOS12")]
        .into_iter()
        .find(|known| (volts - known.0).abs() <= known.0 * 0.06)
        .map(|known| known.1)
}

/// The clocks that come in from the board, for the tools whose files of pins
/// have no word for them.
pub fn clocks(fpga: &Fpga) -> String {
    let clocks = fpga.ports.iter().filter_map(|port| Some((&port.name, port.clock.filter(|hertz| *hertz > 0.0)?)));
    clocks.map(|(name, hertz)| format!("create_clock -name {{{name}}} -period {:.3} [get_ports {{{name}}}]\n", 1e9 / hertz)).collect()
}

/// The file of constraints of a design, and its format.
pub fn constraints(lowered: &Lowered, fpga: &Fpga) -> Option<(Format, String)> {
    let format = format_of(lowered, &fpga.reference)?.1?;
    let mark = if format == Format::Cst { "//" } else { "#" };
    let mut text = format!("{mark} The pins of {}, by Circuitwright: change the board or the code, not this.\n", fpga.reference);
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
            Format::Xdc => {
                // Without its levels a pin is refused.
                let levels = volts_of(lowered, &fpga.reference, &number).and_then(standard).unwrap_or("LVCMOS33");
                let pull = port.pull.map(|pull| if pull == Pull::Up { "PULLUP" } else { "PULLDOWN" });
                let all = [
                    ("PACKAGE_PIN", Some(number)),
                    ("IOSTANDARD", Some(levels.to_string())),
                    ("PULLTYPE", pull.map(str::to_string)),
                    ("DRIVE", port.drive.map(|amps| format.drive(amps).0.to_string())),
                ];
                for (word, value) in all.into_iter().filter_map(|(word, value)| Some((word, value?))) {
                    _ = writeln!(text, "set_property {word} {value} [get_ports {{{name}}}]");
                }
                mhz.map_or(Ok(()), |mhz| writeln!(text, "create_clock -period {:.3} [get_ports {{{name}}}]", 1e3 / mhz))
            }
            Format::Ccf => {
                let Some(pad) = pad_at(lowered, fpga, &number) else { continue };
                let pull = port.pull.map_or("", |pull| if pull == Pull::Up { " | PULLUP=true" } else { " | PULLDOWN=true" });
                let drive = port.drive.map_or(String::new(), |amps| format!(" | DRIVE={}", format.drive(amps).0));
                writeln!(text, "Net \"{name}\" Loc = \"{pad}\"{pull}{drive};")
            }
            Format::Cst => {
                _ = writeln!(text, "IO_LOC \"{name}\" {number};");
                let levels = volts_of(lowered, &fpga.reference, &number).and_then(standard).map(|levels| format!(" IO_TYPE={levels}"));
                let pull = port.pull.map(|pull| format!(" PULL_MODE={}", if pull == Pull::Up { "UP" } else { "DOWN" }));
                let drive = port.drive.map(|amps| format!(" DRIVE={}", format.drive(amps).0));
                let all: String = [levels, pull, drive].into_iter().flatten().collect();
                if all.is_empty() { Ok(()) } else { writeln!(text, "IO_PORT \"{name}\"{all};") }
            }
        };
    }
    Some((format, text))
}

/// What the GateMate's tools call the pin with this number.
fn pad_at(lowered: &Lowered, fpga: &Fpga, number: &str) -> Option<String> {
    let nets = wired(lowered, &fpga.reference);
    nets.iter().flat_map(|(_, pins)| pins).find(|pin| pin.number == number).and_then(|pin| pad_of(&pin.name))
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
                tell(fpga.span, format!("no file of the pins of `{name}` is written: {family} is not supported, only {SUPPORTED}"));
            }
            _ => {}
        }
        for (file, span) in fpga.sources.iter().filter(|(file, _)| !file.is_file()) {
            tell(*span, format!("{} is not there", file.display()));
        }
        let nets = wired(lowered, &fpga.reference);
        let mut unknown: Vec<(String, Option<f64>)> = Vec::new();
        for port in &fpga.ports {
            match nets.iter().find(|(net, _)| net.name == port.net) {
                None => tell(port.span, format!("`{}` has no pin: `{name}` is not on its net", port.name)),
                Some((_, pins)) if pins.len() > 1 => {
                    let numbers: Vec<&str> = pins.iter().map(|pin| pin.number.as_str()).collect();
                    tell(port.span, format!("the net of `{}` is on several pins of `{name}`, {}: only one is used", port.name, numbers.join(", ")));
                }
                _ => {}
            }
            if let (Some(format), Some(amps)) = (format.filter(|format| !format.drives().is_empty()), port.drive) {
                let steps: Vec<String> = format.drives().iter().map(u32::to_string).collect();
                if let (taken, false) = format.drive(amps) {
                    tell(port.span, format!("a pin of `{name}` drives {} mA, not {}: {taken} mA is taken", steps.join(", "), (amps * 1e3).round()));
                }
            }
            let number = nets.iter().find(|(net, _)| net.name == port.net).and_then(|_| pin_of(lowered, fpga, port));
            if let Some(number) = &number {
                if format == Some(Format::Ccf) && pad_at(lowered, fpga, number).is_none() {
                    tell(port.span, format!("`{}` is not in the file of pins: pin {number} of `{name}` needs the name that its maker gives it, such as IO_SB_A8", port.name));
                }
                let volts = volts_of(lowered, &fpga.reference, number);
                if format == Some(Format::Xdc) && volts.and_then(standard).is_none() {
                    unknown.push((port.name.clone(), volts));
                }
            }
            if format == Some(Format::Pcf) {
                let unsaid = [(port.pull == Some(Pull::Down), "pull down"), (port.drive.is_some(), "drive")];
                for (_, what) in unsaid.iter().filter(|unsaid| unsaid.0) {
                    tell(port.span, format!("a PCF file has no word for `{what}`: set it in the design"));
                }
            }
        }
        // One for all: most often a whole bank is without.
        if let Some((port, volts)) = unknown.first() {
            let why = volts.map_or("the code does not tell the voltage of its bank".into(), |volts| format!("there are none for the {volts} V of its bank"));
            let others = match unknown.len() {
                1 => String::new(),
                2 => " and one other".into(),
                count => format!(" and {} others", count - 1),
            };
            tell(fpga.span, format!("the levels of `{port}`{others} on `{name}` are taken as LVCMOS33, for {why}"));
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
