//! Whether the design of an FPGA is fast enough: Yosys makes cells of it,
//! nextpnr puts them on the chip with our file of pins, and its report has
//! the fastest clock.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use cw_cosim::design::{Scratch, read};
use cw_core::tools;
use cw_doc::fpga::{Format, constraints, maker, names};
use cw_doc::{Fpga, Lowered};
use cw_lang::Diagnostic;
use serde::Serialize;
use serde_json::Value;

pub const RULE: &str = "fpga-timing";
/// What a clock that nobody asks anything of is given, in MHz: one that any
/// design reaches, for else nextpnr takes 12.
const ANY: &str = "0.001";

/// A clock of a design, in hertz.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Clock {
    pub name: String,
    pub reached: f64,
    /// What the code asks for, or what a PLL makes of that.
    pub asked: Option<f64>,
}

impl Clock {
    pub fn is_met(&self) -> bool {
        self.asked.is_none_or(|asked| self.reached >= asked)
    }
}

/// How much of a kind of cell is used.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Used {
    pub cell: String,
    pub used: u64,
    pub of: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Timing {
    pub part: String,
    pub clocks: Vec<Clock>,
    pub used: Vec<Used>,
    /// Whether there are ways through a multiplier without a clock, which
    /// nextpnr does not count: the clocks are slower than it says.
    pub partial: bool,
}

/// The chip as nextpnr and Yosys are told.
#[derive(Debug, Clone, PartialEq)]
struct Chip {
    options: Vec<String>,
    /// The kind for Yosys, of an iCE40.
    kind: &'static str,
}

/// Finds the chip by what the part is called, in capitals: `ICE40UP5K-SG48ITR`,
/// `LFE5U-85F-6BG381X`.
fn chip(names: &[String]) -> Option<Chip> {
    let letters = |text: &str| text.chars().take_while(char::is_ascii_uppercase).collect::<String>();
    let digits = |text: &str| text.chars().take_while(char::is_ascii_digit).collect::<String>();
    // `SG48` of `SG48ITR`.
    let package = |text: &str| {
        let kind = letters(text);
        let pins = digits(&text[kind.len()..]);
        (!kind.is_empty() && !pins.is_empty()).then_some((kind, pins))
    };
    names.iter().find_map(|name| {
        let (chip, rest) = name.split_once('-')?;
        if let Some(size) = chip.strip_prefix("ICE40").or_else(|| chip.strip_prefix("ICE5LP").map(|_| &chip[4..])) {
            let (kind, pins) = package(rest)?;
            let size = match size.strip_prefix("LP").filter(|_| chip.starts_with("ICE5")) {
                Some(size) => format!("u{}", size.to_lowercase()),
                None => size.to_lowercase(),
            };
            let kind_of = if size.starts_with("hx") { "hx" } else if size.starts_with("lp") { "lp" } else { "u" };
            let package = match (kind.as_str(), pins.as_str()) {
                ("SG", "32") => "qn32".into(),
                ("SWG", "16") => "swg16tr".into(),
                _ => format!("{}{pins}", kind.to_lowercase()),
            };
            return Some(Chip { options: vec![format!("--{size}"), "--package".into(), package], kind: kind_of });
        }
        let model = chip.strip_prefix("LFE5")?;
        let (size, rest) = rest.split_once("F-")?;
        let speed = digits(rest);
        let (kind, pins) = package(&rest[speed.len()..])?;
        let package = match kind.as_str() {
            "MG" => format!("CSFBGA{pins}"),
            "TG" => format!("TQFP{pins}"),
            _ => format!("CABGA{pins}"),
        };
        let model = match model {
            "UM5G" => "um5g-",
            "UM" => "um-",
            _ => "",
        };
        let options = ["--".to_string() + model + size + "k", "--package".into(), package, "--speed".into(), speed];
        Some(Chip { options: options.into(), kind: "" })
    })
}

/// Runs a step, and gives its errors if it fails.
fn step(command: &mut Command) -> Result<(), String> {
    let name = command.get_program().to_string_lossy().into_owned();
    let done = command.stdin(Stdio::null()).output().map_err(|error| format!("cannot run {name}: {error}"))?;
    if done.status.success() {
        return Ok(());
    }
    let text = [done.stderr, done.stdout].concat();
    let text = String::from_utf8_lossy(&text);
    let errors: Vec<&str> = text.lines().filter(|line| line.contains("ERROR")).take(3).collect();
    Err(if errors.is_empty() { format!("{name} failed") } else { errors.join("; ") })
}

fn needed(id: &str) -> Result<PathBuf, String> {
    let name = tools::tool(id).map_or(id, |tool| tool.name);
    tools::place(id).ok_or_else(|| format!("{name}, which the timing of an FPGA needs, is not found: see Settings, Tools"))
}

/// Finds the fastest clocks of a design. This takes some seconds, for a large
/// design minutes.
pub fn check(lowered: &Lowered, fpga: &Fpga) -> Result<Timing, String> {
    check_in(lowered, fpga, &crate::firmware::cache()?)
}

fn check_in(lowered: &Lowered, fpga: &Fpga, cache: &Path) -> Result<Timing, String> {
    let part = lowered.paths.get(&fpga.reference).unwrap_or(&fpga.reference).clone();
    let whose = maker(lowered, fpga);
    let Some((_, Some(format))) = whose else {
        let name = whose.map_or("one that is not known here".into(), |(family, _)| family.to_string());
        return Err(format!("no timing check for this FPGA: `{part}` is {name}, and only Lattice's iCE40 and ECP5 have one"));
    };
    let chip = chip(&names(lowered, fpga)).ok_or_else(|| {
        let such = if format == Format::Pcf { "ICE40UP5K-SG48" } else { "LFE5U-25F-6BG256C" };
        format!("the chip and the package of `{part}` are not known: give it the maker's whole name as its value, such as {such}")
    })?;
    let yosys = needed(tools::YOSYS)?;
    let nextpnr = needed(if format == Format::Pcf { tools::NEXTPNR_ICE40 } else { tools::NEXTPNR_ECP5 })?;
    let (_, pins) = constraints(lowered, fpga).ok_or("there is no file of the pins")?;

    let scratch = Scratch::new(cache)?;
    let sources: Vec<PathBuf> = fpga.sources.iter().map(|(file, _)| file.clone()).collect();
    let (text, top, folder) = read(&sources, fpga.top.as_deref(), true, &scratch.0)?;
    let write = |name: &str, text: &str| {
        let file = scratch.0.join(name);
        std::fs::write(&file, text).map_err(|error| format!("cannot write {}: {error}", file.display()))
    };
    write("design.sv", &text)?;
    write("pins", &pins)?;
    // The name goes into a script of Yosys.
    let plain = |name: &String| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    let top = match top {
        Some(top) if !plain(&top) => return Err(format!("`{top}` cannot be the top of a design here")),
        Some(top) => format!(" -top {top}"),
        None => String::new(),
    };
    let (design, cells) = (scratch.0.join("design.sv"), scratch.0.join("cells.json"));
    let synth = match (format, chip.kind) {
        (Format::Lpf, _) => "synth_ecp5".to_string(),
        // Without `-dsp`: nextpnr does not know how long a multiplier takes.
        (_, kind) => format!("synth_ice40 -device {kind}"),
    };
    let script = format!("read_verilog -sv \"{}\"; {synth}{top} -json \"{}\"", design.display(), cells.display());
    // Where the files that the design reads are.
    step(Command::new(yosys).current_dir(folder).args(["-q", "-p", &script]))?;
    let constrained = if format == Format::Pcf { "--pcf" } else { "--lpf" };
    step(Command::new(nextpnr).current_dir(&scratch.0).args(&chip.options).args([
        "--json", "cells.json", constrained, "pins", "--report", "report.json", "--timing-allow-fail", "--freq", ANY, "--quiet",
    ]))?;
    let report = std::fs::read_to_string(scratch.0.join("report.json")).map_err(|_| "nextpnr wrote no report".to_string())?;
    let report: Value = serde_json::from_str(&report).map_err(|error| format!("nextpnr's report: {error}"))?;
    Ok(Timing { part, ..from_report(&report) })
}

/// A clock by the name that the design has for it: `clk` of
/// `clk$SB_IO_IN_$glb_clk` and of `$glbnet$clk$TRELLIS_IO_IN`.
fn named(net: &str) -> &str {
    let name = net.strip_prefix("$glbnet$").unwrap_or(net);
    let end = ["$SB_IO_IN", "$TRELLIS_IO_IN", "$glb"].iter().filter_map(|mark| name.find(mark)).min();
    &name[..end.filter(|end| *end > 0).unwrap_or(name.len())]
}

fn from_report(report: &Value) -> Timing {
    // What is tied to ground, as the clock of a multiplier without one.
    let tied = |net: &str| net.starts_with("$PACKER");
    let all = || report["fmax"].as_object().into_iter().flatten();
    let partial = report["critical_paths"].as_array().into_iter().flatten().any(|path| {
        [&path["from"], &path["to"]].iter().any(|end| end.as_str().and_then(|end| end.split(' ').nth(1)).is_some_and(tied))
    });
    let clocks = all().filter(|(net, _)| !tied(net));
    let clocks = clocks.filter_map(|(net, found)| {
        let asked = found["constraint"].as_f64().filter(|mhz| *mhz > 0.01);
        Some(Clock { name: named(net).into(), reached: found["achieved"].as_f64()? * 1e6, asked: asked.map(|mhz| mhz * 1e6) })
    });
    let used = report["utilization"].as_object().into_iter().flatten();
    let used = used.filter_map(|(cell, found)| {
        Some(Used { cell: cell.clone(), used: found["used"].as_u64().filter(|used| *used > 0)?, of: found["available"].as_u64()? })
    });
    Timing { part: String::new(), clocks: clocks.collect(), used: used.collect(), partial }
}

fn mhz(hertz: f64) -> String {
    let mhz = hertz / 1e6;
    if mhz >= 10.0 { format!("{mhz:.0} MHz") } else { format!("{:.2} MHz", mhz) }
}

impl Timing {
    /// In a few words.
    pub fn told(&self) -> String {
        let clocks = self.clocks.iter().map(|clock| match clock.asked {
            Some(asked) => format!("{} runs at up to {}, {} asked for", clock.name, mhz(clock.reached), mhz(asked)),
            None => format!("{} runs at up to {}", clock.name, mhz(clock.reached)),
        });
        let clocks: Vec<String> = clocks.collect();
        let clocks = if clocks.is_empty() { "it has no clock".into() } else { clocks.join("; ") };
        // The one that is nearest to its end.
        let fullest = self.used.iter().filter(|used| used.of > 0).max_by(|a, b| {
            (a.used as f64 / a.of as f64).total_cmp(&(b.used as f64 / b.of as f64))
        });
        let full = fullest.map_or(String::new(), |used| format!(" ({} of {} {})", used.used, used.of, used.cell));
        let less = if self.partial { ". Ways through multipliers without a clock are not counted, so it is slower than that" } else { "" };
        format!("{}: {clocks}{full}{less}", self.part)
    }

    /// The clocks that are asked for more than the design reaches.
    pub fn problems(&self, fpga: &Fpga) -> Vec<Diagnostic> {
        let rule = |span, message| Diagnostic { rule: Some(RULE.into()), ..Diagnostic::warning(span, message) };
        let partial = self.partial.then(|| {
            rule(fpga.span, format!("the timing of `{}` is not known: nextpnr does not count ways through multipliers without a clock", self.part))
        });
        let slow = self.clocks.iter().filter(|clock| !clock.is_met());
        slow.map(|clock| {
            let port = fpga.ports.iter().find(|port| port.name == clock.name);
            let asked = clock.asked.unwrap_or_default();
            let message = format!(
                "`{}` is too slow: its clock `{}` runs at up to {}, and {} are asked for",
                self.part, clock.name, mhz(clock.reached), mhz(asked)
            );
            rule(port.map_or(fpga.span, |port| port.span), message)
        }).chain(partial).collect()
    }
}

/// The timing of every FPGA with a design, and what is wrong with it that the
/// code, whose files are `texts`, does not allow.
pub fn all(lowered: &Lowered, texts: &[&str]) -> Result<(Vec<Timing>, Vec<Diagnostic>), String> {
    let (mut timings, mut problems) = (Vec::new(), Vec::new());
    for fpga in crate::firmware::designs(lowered) {
        let timing = check(lowered, fpga)?;
        problems.extend(timing.problems(fpga));
        timings.push(timing);
    }
    if timings.is_empty() {
        return Err("no FPGA in the code has a design: write an fpga block with its `source`".into());
    }
    problems.retain(|problem| !cw_doc::silenced(texts, problem.span, RULE));
    Ok((timings, problems))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chip_is_found_by_its_name() {
        let of = |name: &str| chip(&["FPGA".into(), name.into()]).map(|chip| chip.options.join(" "));
        assert_eq!(of("ICE40UP5K-SG48ITR").as_deref(), Some("--up5k --package sg48"));
        assert_eq!(of("ICE40HX1K-TQ144").as_deref(), Some("--hx1k --package tq144"));
        assert_eq!(of("ICE40LP384-SG32").as_deref(), Some("--lp384 --package qn32"));
        assert_eq!(of("ICE5LP4K-SG48").as_deref(), Some("--u4k --package sg48"));
        assert_eq!(of("LFE5U-85F-6BG381X").as_deref(), Some("--85k --package CABGA381 --speed 6"));
        assert_eq!(of("LFE5UM5G-45F-8BG381C").as_deref(), Some("--um5g-45k --package CABGA381 --speed 8"));
        assert_eq!(of("LFE5U-25F-6MG285C").as_deref(), Some("--25k --package CSFBGA285 --speed 6"));
        assert_eq!(of("ICE40UP5K"), None);
    }

    #[test]
    fn the_report_is_read() {
        let report = serde_json::json!({
            "fmax": { "clk$SB_IO_IN_$glb_clk": { "achieved": 63.24, "constraint": 12.0 }, "beat": { "achieved": 200.0, "constraint": 0.001 } },
            "critical_paths": [{ "from": "posedge clk$SB_IO_IN_$glb_clk", "to": "<async>", "path": [] }],
            "utilization": { "ICESTORM_LC": { "available": 5280, "used": 264 }, "ICESTORM_DSP": { "available": 8, "used": 0 } }
        });
        let timing = Timing { part: "U5".into(), ..from_report(&report) };
        assert_eq!(timing.told(), "U5: beat runs at up to 200 MHz; clk runs at up to 63 MHz, 12 MHz asked for (264 of 5280 ICESTORM_LC)");
        assert!(timing.clocks.iter().all(Clock::is_met) && !timing.partial);
        assert_eq!(named("$glbnet$clk$TRELLIS_IO_IN"), "clk");
        assert_eq!(named("$abc$12"), "$abc$12");
    }
}
