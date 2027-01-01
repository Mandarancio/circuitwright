//! Tests over time of a board with an FPGA, alone and beside a
//! microcontroller. Without Verilator these return early.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cw_build::live::Live;
use cw_build::sim::run_all;
use cw_build::{Design, Settings};
use cw_doc::{Outcome, TestResult};

const BOARD: &str = "part mcu {
    left   1 GPIO0, 2 GPIO1, 3 GPIO14
    right  7 GPIO25, 10 RUN
    top    8 IOVDD
    bottom 9 GND
}
part ice40up5k {
    left 1 IOB_0a, 2 IOB_2a, 3 IOB_3b
    right 5 VCCIO_0
    bottom 6 GND
}
V3 = 3.3V
U1 = mcu
V3 -- U1.IOVDD
U1.GND -- GND
U5 = ice40up5k
V3 -- U5.VCCIO_0
U5.GND -- GND
R1 = 1k
D1 = led
U5.IOB_0a -- lamp -- R1 -- D1.A
D1.K -- GND
R2 = 10k
SW1 = button
V3 -- R2 -- key -- SW1 -- GND
key -- U5.IOB_2a
U1.GPIO25 -- beat -- U5.IOB_3b
fpga U5 {
    source \"top.v\"
    top top
    port lamp = lamp
    port key = key
    clock beat = beat 5Hz
}
";
/// Lit while the key is down, and dark from the third beat on.
const TOP: &str = "module top(input wire key, input wire beat, output wire lamp);
    reg [3:0] n = 0;
    always @(posedge beat) begin
        n <= n + 1;
        $display(\"beat %0d\", n);
    end
    assign lamp = !key && n < 3;
endmodule
";

struct Project(PathBuf);

impl Project {
    /// With firmware that beats, or without, which leaves that to the clock.
    fn new(firmware: bool, test: &str) -> Option<Project> {
        cw_core::tools::place(cw_core::tools::VERILATOR)?;
        let folder = std::env::temp_dir().join(format!("cw-gateware-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        let blink = format!("{}/../cw-cosim/tests/firmware/rp2350/blink.elf", env!("CARGO_MANIFEST_DIR"));
        std::fs::copy(blink, folder.join("app.elf")).unwrap();
        std::fs::write(folder.join("top.v"), TOP).unwrap();
        let line = if firmware { "firmware U1 \"app.elf\"\n" } else { "" };
        std::fs::write(folder.join("main.ecl"), format!("{BOARD}{line}test \"t\" {{\n{test}\n}}\n")).unwrap();
        Some(Project(folder))
    }

    fn lowered(&self) -> cw_doc::Lowered {
        let design = Design::open_unrouted(&self.0.join("main.ecl"));
        design.lowered.unwrap_or_else(|| panic!("{:?}", design.problems))
    }

    fn outcomes(&self) -> Vec<Outcome> {
        run_all(&self.lowered(), &[], &Settings::default()).outcomes
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_test_judges_the_design_of_an_fpga() {
    let steps = "run 10ms\nlevel lamp = low\npress SW1\nlevel lamp = high within 1ms\ncurrent D1 > 0.5mA\nrunning U5\n\
        run 700ms\nlevel lamp = low\nconsole U5 contains \"beat 2\"";
    for firmware in [false, true] {
        let Some(project) = Project::new(firmware, steps) else { return };
        let outcomes = project.outcomes();
        assert_eq!(outcomes.len(), 6);
        for outcome in outcomes {
            assert!(matches!(outcome.result, TestResult::Pass(_)), "firmware {firmware}: {outcome:?}");
        }
    }
}

#[test]
fn a_design_with_an_error_fails_its_tests() {
    let Some(project) = Project::new(false, "run 1ms\nlevel lamp = low") else { return };
    std::fs::write(project.0.join("top.v"), TOP.replace("n < 3", "m < 3")).unwrap();
    let outcomes = project.outcomes();
    let TestResult::Skipped(why) = &outcomes[0].result else { panic!("{outcomes:?}") };
    assert!(why.contains("the design of U5") && why.contains("top.v:7"), "{why}");
}

#[test]
fn a_design_runs_live_and_is_loaded_anew() {
    let Some(project) = Project::new(false, "run 1ms\nlevel lamp = low") else { return };
    let live = Live::start(project.lowered());
    let until = |what: &str, is_so: &dyn Fn(&cw_build::live::State) -> bool| {
        let end = Instant::now() + Duration::from_secs(40);
        while !is_so(&live.state()) {
            assert!(Instant::now() < end, "{what}: {:?}", live.state().error);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    assert_eq!(live.chips(), ["U5"]);
    until("it runs", &|state| state.time > 0.0);
    live.contact("SW1", true);
    until("the lamp is lit", &|state| state.volts.get("lamp").copied().flatten().is_some_and(|volts| volts > 3.0));
    until("it speaks", &|state| state.said.get("U5").is_some_and(|said| said.contains("beat 0")));
    // One that is wrong does not stop what runs.
    std::fs::write(project.0.join("top.v"), "module top(").unwrap();
    until("the error is told", &|state| state.error.as_ref().is_some_and(|error| error.contains("runs on")));
    std::fs::write(project.0.join("top.v"), TOP.replace("beat %0d", "new %0d")).unwrap();
    until("the new one speaks", &|state| state.loads == 1 && state.error.is_none() && state.said["U5"].contains("new 0"));
}

/// The tests of an example pass with its real design, all `count` checks.
fn example_passes(name: &str, count: usize) {
    let has_fpga = cw_kicad::installed::symbol("FPGA_Lattice:ICE40UP5K-SG48ITR").is_ok();
    if !has_fpga || cw_core::tools::place(cw_core::tools::VERILATOR).is_none() {
        return eprintln!("skipped: no KiCad or no Verilator");
    }
    let examples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let design = Design::open_unrouted(&examples.join(name).join("main.ecl"));
    assert!(design.problems.is_empty(), "{:?}", design.problems);
    let outcomes = run_all(design.lowered.as_ref().unwrap(), &[], &Settings::default()).outcomes;
    assert_eq!(outcomes.len(), count);
    for outcome in outcomes {
        assert!(matches!(outcome.result, TestResult::Pass(_)), "{outcome:?}");
    }
}

#[test]
fn the_dice_rolls_to_a_stop() {
    example_passes("dice", 9);
}

/// A microcontroller tells an FPGA what to do, and the circuit behind it makes
/// a voltage of it.
#[test]
fn a_command_becomes_a_wave() {
    example_passes("wave", 19);
}
