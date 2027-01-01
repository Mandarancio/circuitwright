//! A real trial of the other programs, for each of the guides: something
//! small of our own is built and run, in a folder that goes away after.

use std::path::Path;
use std::time::{Duration, Instant};

use cw_core::tools;
use cw_cosim::design::Scratch;

use crate::live::Live;
use crate::program::Kind;
use crate::sim::{analyses_of, run_all};
use crate::{Design, Settings, find, timing, toolchain};

/// A light that an FPGA blinks. The numbers of the pins are those of the
/// package SG48.
const BOARD: &str = "part ice40up5k {
    left 35 CLK, 28 LED
    right 33 VCCIO_0
    bottom 49 GND
}
V3 = 3.3V
U1 = ice40up5k \"ICE40UP5K-SG48\"
V3 -- U1.VCCIO_0
U1.GND -- GND
CK -- U1.CLK
LAMP -- U1.LED
fpga U1 {
    source \"blink.EXT\"
    top blink
    clock clk = CK 1kHz
    port led = LAMP
}
";
const VERILOG: &str = "module blink(input wire clk, output reg led);
    initial led = 0;
    always @(posedge clk) begin
        led <= !led;
        $display(\"it blinks\");
    end
endmodule
";
const VHDL: &str = "library ieee;
use ieee.std_logic_1164.all;
entity blink is
  port (clk : in std_logic; led : out std_logic);
end;
architecture a of blink is
  signal on_now : std_logic := '0';
begin
  process (clk) begin
    if rising_edge(clk) then on_now <= not on_now; end if;
  end process;
  led <= on_now;
end;
";

/// The circuit of an AVR, without KiCad's libraries.
const AVR: &str = "part atmega328p {
    left   1 RESET, 2 PD0, 3 PD1, 19 PB5, 28 PC5
    right  7 VCC, 8 GND, 9 XTAL1, 20 AVCC
}
V5 = 5V
U1 = atmega328p
V5 -- U1.VCC
V5 -- U1.AVCC
U1.GND -- GND
R1 = 1k
D1 = led
U1.PB5 -- lamp -- R1 -- D1.A
D1.K -- GND
";

/// And that of an STM32.
const STM32: &str = "part stm32f103c8 {
    left   2 PC13, 10 PA0, 18 PB0, 30 PA9, 31 PA10
    right  24 VDD, 9 VDDA, 23 VSS, 8 VSSA, 7 NRST
}
V3 = 3.3V
U1 = stm32f103c8
V3 -- U1.VDD
V3 -- U1.VDDA
U1.VSS -- GND
U1.VSSA -- GND
R1 = 1k
D1 = led
U1.PB0 -- lamp -- R1 -- D1.A
D1.K -- GND
";

/// And that of an ESP32.
const ESP32: &str = "part esp32c3 {
    left   2 EN, 8 GPIO2, 12 GPIO8, 15 GPIO9
    right  1 VDD, 33 GND, 27 U0RXD, 28 U0TXD
}
V3 = 3.3V
U1 = esp32c3
V3 -- U1.VDD
V3 -- U1.EN
U1.GND -- GND
R1 = 1k
D1 = led
U1.GPIO2 -- lamp -- R1 -- D1.A
D1.K -- GND
";

/// How long the slowest of them may take, with what is compiled first.
const PATIENCE: Duration = Duration::from_secs(300);

/// Whether there is a trial for a guide.
pub fn has(goal: &str) -> bool {
    ["simulation", "firmware", "avr", "stm32", "esp32", "fpga", "vhdl", "timing", "kicad"].contains(&goal)
}

/// Tries what a guide sets up. Tells what has worked, or what has not.
pub fn run(goal: &str, settings: &Settings) -> Result<String, String> {
    let scratch = Scratch::new(&crate::firmware::cache()?)?;
    let folder = scratch.0.join("trial");
    match goal {
        "simulation" => {
            let design = Design::open_unrouted(&find::create(&folder, Kind::Electronics)?);
            let lowered = sound(&design)?;
            let run = run_all(lowered, &analyses_of(&design.files.document), settings);
            if let Some(error) = run.error {
                return Err(error);
            }
            match run.outcomes.iter().all(|outcome| matches!(outcome.result, cw_doc::TestResult::Pass(_))) && !run.outcomes.is_empty() {
                true => Ok("Simulated a voltage divider, and its test passed".into()),
                false => Err("the simulation ran, but its result is not right".into()),
            }
        }
        "firmware" => {
            let entry = find::create(&folder, Kind::Mixed)?;
            let program = folder.join("firmware/lamp.elf");
            // The one that comes along would do for the run.
            std::fs::remove_file(&program).map_err(|error| format!("{}: {error}", program.display()))?;
            let recipe = toolchain::recipe(&program).ok_or("there is nothing to build")?;
            toolchain::build(&recipe).told?;
            says(&entry, "U1", "ready")?;
            Ok("Built the firmware of a lamp, and it ran on its circuit".into())
        }
        "avr" | "stm32" | "esp32" => {
            let (board, name, program) = match goal {
                "avr" => (AVR, "an ATmega328P", "app.elf"),
                "stm32" => (STM32, "an STM32F103", "app.elf"),
                _ => (ESP32, "an ESP32-C3", "firmware.ino.merged.bin"),
            };
            let entry = folder.join("main.ecl");
            let failed = |error: std::io::Error| format!("cannot write in {}: {error}", folder.display());
            std::fs::create_dir_all(&folder).map_err(failed)?;
            std::fs::write(&entry, board).map_err(failed)?;
            let design = Design::open_unrouted(&entry);
            let lowered = sound(&design)?;
            let chips = crate::program::chips(lowered);
            let chip = chips.first().ok_or("the circuit of the trial has no chip")?;
            let added = crate::program::add(lowered, chip, &folder, None)?;
            crate::program::write(&folder, &added.files)?;
            std::fs::write(&entry, format!("{board}{}\n", added.code)).map_err(failed)?;
            let recipe = toolchain::recipe(&folder.join("firmware/build").join(program)).ok_or("there is nothing to build")?;
            toolchain::build(&recipe).told?;
            says(&entry, "U1", "ready")?;
            Ok(format!("Built a small program for {name}, and it ran on its circuit"))
        }
        "fpga" | "vhdl" => {
            let entry = design(&folder, goal == "vhdl")?;
            blinks(&entry)?;
            Ok(format!("Built a small design in {}, and it ran on its circuit", if goal == "vhdl" { "VHDL" } else { "Verilog" }))
        }
        "timing" => {
            let design = Design::open_unrouted(&design(&folder, false)?);
            let lowered = sound(&design)?;
            // One of the nextpnr does for the user's chip.
            let others = [tools::NEXTPNR_ECP5, tools::NEXTPNR_HIMBAECHEL, tools::OPENXC7];
            if tools::place(tools::NEXTPNR_ICE40).is_none() && others.iter().any(|id| tools::place(id).is_some()) {
                return Err("only the iCE40 has a trial, and its nextpnr is not there. For another FPGA check the timing of your own design".into());
            }
            Ok(timing::check(lowered, &lowered.fpgas[0])?.told())
        }
        "kicad" => {
            let design = Design::open(&find::create(&folder, Kind::Electronics)?);
            let lowered = sound(&design)?;
            let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
            crate::checks::run(lowered, &texts, "trial", &Default::default())?;
            Ok("KiCad read a small board of ours and checked it".into())
        }
        _ => Err(format!("there is no trial for `{goal}`")),
    }
}

fn sound(design: &Design) -> Result<&cw_doc::Lowered, String> {
    let why = || design.problems.first().map_or(String::new(), |problem| format!(": {}", problem.message));
    design.lowered.as_ref().ok_or_else(|| format!("the circuit of the trial is not sound{}", why()))
}

/// Writes the FPGA's project. Returns its first file.
fn design(folder: &Path, vhdl: bool) -> Result<std::path::PathBuf, String> {
    let (ending, text) = if vhdl { ("vhd", VHDL) } else { ("v", VERILOG) };
    let failed = |error: std::io::Error| format!("cannot write in {}: {error}", folder.display());
    std::fs::create_dir_all(folder).map_err(failed)?;
    std::fs::write(folder.join(format!("blink.{ending}")), text).map_err(failed)?;
    std::fs::write(folder.join("main.ecl"), BOARD.replace("EXT", ending)).map_err(failed)?;
    Ok(folder.join("main.ecl"))
}

/// Runs a project until `is` finds in its state what it is to do.
fn until(entry: &Path, watched: &str, is: impl Fn(&crate::live::State) -> bool) -> Result<(), String> {
    let design = Design::open_unrouted(entry);
    let live = Live::start(sound(&design)?.clone());
    live.speed(None);
    live.watch(vec![watched.into()]);
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        {
            let state = live.state();
            if let Some(error) = &state.error {
                return Err(error.clone());
            }
            if is(&state) {
                return Ok(());
            }
            // By then it would have.
            if state.time > 2.0 {
                return Err("it was built and runs, but does not do what it is to do".into());
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Err("it took too long".into())
}

fn says(entry: &Path, chip: &str, word: &str) -> Result<(), String> {
    until(entry, "lamp", |state| state.said.get(chip).is_some_and(|said| said.contains(word)))
}

fn blinks(entry: &Path) -> Result<(), String> {
    until(entry, "LAMP", |state| state.time > 0.01 && state.traces.get("LAMP").is_some_and(|trace| trace.len() > 4))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each that has its tools here.
    #[test]
    fn what_is_set_up_passes_its_trial() {
        // KiCad's and that of the Pico SDK take long: their own tests have
        // the checks, and the build of firmware is not for every run.
        for goal in ["simulation", "avr", "stm32", "esp32", "fpga", "vhdl", "timing"] {
            let set = tools::GOALS.iter().find(|known| known.id == goal).unwrap();
            if set.tools.iter().filter(|id| !set.either.contains(id) || **id == tools::NEXTPNR_ICE40).any(|id| tools::place(id).is_none()) {
                continue;
            }
            assert!(has(goal));
            let told = run(goal, &Settings::default());
            assert!(told.is_ok(), "{goal}: {told:?}");
        }
        assert!(run("none", &Settings::default()).is_err());
    }
}
