//! How fast designs are, by Yosys and nextpnr. Without these, Verilator and
//! KiCad's symbols the tests return early.

use std::path::PathBuf;

use cw_build::{Design, timing};
use cw_core::tools;

const ICE: &str = "FPGA_Lattice:ICE40UP5K-SG48ITR";
const ECP: &str = "FPGA_Lattice:LFE5U-85F-6BG381x";

/// Counts, and multiplies within one clock, which takes long.
const TOP: &str = "module top(input wire clk, input wire key, output reg led);
    reg [31:0] n = 1;
`ifdef VERILATOR
    not a word of this;
`endif
    always @(posedge clk) begin
        n <= n * n + {31'b0, key};
        led <= n[31];
    end
endmodule
";

/// A design on `part` whose clock is on `pin`, asked for `hertz`.
fn project(part: &str, [clock, key, led]: [&str; 3], hertz: &str, more: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("cw-timing-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&folder).unwrap();
    let code = format!(
        "U5 = \"{part}\"\nJ1 = connector 3\nCLK -- J1.1 -- U5.{clock}\nKEY -- J1.2 -- U5.{key}\nLED -- J1.3 -- U5.{led}\n\
         fpga U5 {{\n    source \"top.v\"\n    clock clk = CLK {hertz}{more}\n    port key = KEY\n    port led = LED\n}}\n"
    );
    std::fs::write(folder.join("main.ecl"), code).unwrap();
    std::fs::write(folder.join("top.v"), TOP).unwrap();
    folder
}

fn has(programs: &[&str], symbol: &str) -> bool {
    programs.iter().chain([&tools::VERILATOR, &tools::YOSYS]).all(|id| tools::place(id).is_some())
        && cw_kicad::installed::symbol(symbol).is_ok()
}

type Found = Result<(Vec<timing::Timing>, Vec<cw_lang::Diagnostic>), String>;

fn check(folder: &std::path::Path) -> Found {
    let design = Design::open_unrouted(&folder.join("main.ecl"));
    let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
    let found = timing::all(design.lowered.as_ref().unwrap_or_else(|| panic!("{:?}", design.problems)), &texts);
    std::fs::remove_dir_all(folder).unwrap();
    found
}

#[test]
fn a_clock_is_compared_with_what_is_asked() {
    if !has(&[tools::NEXTPNR_ICE40], ICE) {
        return;
    }
    let pins = ["IOT_46b_G0", "IOB_6a", "IOT_37a"];
    let (timings, problems) = check(&project(ICE, pins, "1MHz", "")).unwrap();
    let clock = &timings[0].clocks[0];
    assert_eq!((clock.name.as_str(), clock.asked), ("clk", Some(1e6)), "{timings:?}");
    assert!((5e6..60e6).contains(&clock.reached) && problems.is_empty(), "{timings:?} {problems:?}");
    assert!(timings[0].used.iter().any(|used| used.cell == "ICESTORM_LC" && used.of == 5280), "{timings:?}");

    let (_, problems) = check(&project(ICE, pins, "200MHz", "")).unwrap();
    assert!(problems.len() == 1 && problems[0].rule.as_deref() == Some(timing::RULE), "{problems:?}");
    assert!(problems[0].message.contains("`clk` runs at up to") && problems[0].message.contains("200 MHz"), "{problems:?}");
    // A multiplier of the chip's own, whose time nextpnr does not count.
    let folder = project(ICE, pins, "1MHz", "");
    let made = "module top(input wire clk, input wire key, output reg led);
        wire [31:0] p; reg [15:0] n = 1;
        SB_MAC16 m(.A(n), .B(n), .O(p), .CLK(1'b0), .CE(1'b0));
        always @(posedge clk) begin n <= p[20:5] + {15'b0, key}; led <= n[9]; end
    endmodule\n";
    std::fs::write(folder.join("top.v"), made).unwrap();
    let (timings, problems) = check(&folder).unwrap();
    assert!(timings[0].partial && timings[0].clocks.len() == 1 && problems.len() == 1, "{timings:?} {problems:?}");

    let (timings, problems) = check(&project(ICE, pins, "200MHz", "   # allow: fpga-timing")).unwrap();
    assert!(!timings[0].clocks[0].is_met() && problems.is_empty(), "{problems:?}");
}

#[test]
fn an_ecp5_has_its_timing_too() {
    if !has(&[tools::NEXTPNR_ECP5], ECP) {
        return;
    }
    let (timings, problems) = check(&project(ECP, ["PL44A", "PL44B", "PL44C"], "200MHz", "")).unwrap();
    assert_eq!(timings[0].clocks[0].name, "clk", "{timings:?}");
    assert!((1e7..150e6).contains(&timings[0].clocks[0].reached) && problems.len() == 1, "{timings:?} {problems:?}");
}

/// The same design on a part of one's own, whose pins are `all` and whose
/// value is `name`.
fn on_part(name: &str, all: &str, pins: [&str; 3], hertz: &str) -> PathBuf {
    let folder = project(name, pins, hertz, " pull up");
    let code = std::fs::read_to_string(folder.join("main.ecl")).unwrap();
    let code = code.replace(&format!("U5 = \"{name}\""), &format!("part chip {{\n    left {all}\n}}\nU5 = chip \"{name}\"\nV3 = 3.3V"));
    std::fs::write(folder.join("main.ecl"), code).unwrap();
    folder
}

/// Whether there is a nextpnr that knows the FPGAs of a maker.
fn knows(id: &str, maker: &str) -> bool {
    [tools::VERILATOR, tools::YOSYS].iter().all(|id| tools::place(id).is_some()) && tools::himbaechel(id, maker).is_ok()
}

fn has_one_clock(found: Found, slowest: f64, fastest: f64) {
    let (timings, problems) = found.unwrap();
    let [clock] = &timings[0].clocks[..] else { panic!("{timings:?}") };
    assert_eq!(clock.name, "clk", "{timings:?}");
    assert!(clock.asked.is_some_and(|asked| (asked / 200e6 - 1.0).abs() < 1e-3), "{timings:?}");
    assert!((slowest..fastest).contains(&clock.reached), "{timings:?}");
    assert!(problems.len() == 1 && problems[0].message.contains("too slow: its clock `clk`"), "{problems:?}");
    assert!(!timings[0].partial && timings[0].used.iter().all(|used| used.of > 0) && !timings[0].used.is_empty(), "{timings:?}");
}

#[test]
fn a_gatemate_has_its_timing() {
    if knows(tools::NEXTPNR_HIMBAECHEL, "gatemate") {
        let all = "N14 IO_SB_A8, U13 IO_SB_B5, A10 IO_EB_B1, N11 VDD_SB";
        has_one_clock(check(&on_part("CCGM1A1", all, ["IO_SB_A8", "IO_SB_B5", "IO_EB_B1"], "200MHz")), 1e7, 1e8);
    }
}

#[test]
fn a_gowin_has_its_timing() {
    if knows(tools::NEXTPNR_HIMBAECHEL, "gowin") {
        // The names of both are also those of an earlier revision.
        let all = "52 IOR17A, 3 IOT2A, 10 IOL15A, 1 VCCIO1";
        has_one_clock(check(&on_part("GW1NR-LV9QN88PC6/I5", all, ["IOR17A", "IOT2A", "IOL15A"], "200MHz")), 1e7, 1e8);
        let all = "H11 IOT27A, T10 IOB45A, C13 IOT40A, 1 VCCIO1";
        has_one_clock(check(&on_part("GW2A-LV18PG256C8/I7", all, ["IOT27A", "IOB45A", "IOT40A"], "200MHz")), 2e7, 1.9e8);
    }
}

/// By openXC7, when that has the data of a Zynq 7020.
#[test]
fn an_amd_has_its_timing() {
    if knows(tools::OPENXC7, "xilinx") {
        let all = "M19 IO_L12P_T1_MRCC_34, K20 IO_L2P_T0_35, L19 IO_L12P_T1_MRCC_35, N18 VCCO_34";
        let found = check(&on_part("XC7Z020-1CLG484C", all, ["IO_L12P_T1_MRCC_34", "IO_L2P_T0_35", "IO_L12P_T1_MRCC_35"], "200MHz"));
        if !found.as_ref().is_err_and(|why| why.contains("chipdb")) {
            has_one_clock(found, 3e7, 1.95e8);
        }
    }
}

/// What nothing is known of, and what is not to run here.
#[test]
fn others_are_refused() {
    let none = project("FPGA_Xilinx_Artix7:XC7A15T-CPG236", ["A", "B", "C"], "1MHz", "");
    std::fs::write(none.join("main.ecl"), "part gate {\n    left 1 CLK, 2 KEY, 3 LED\n}\nU5 = gate\nCLK -- U5.CLK\nfpga U5 {\n    source \"top.v\"\n    clock clk = CLK 1MHz\n}\n").unwrap();
    let why = check(&none).unwrap_err();
    assert!(why.starts_with("no timing check for this FPGA"), "{why}");

    if !has(&[tools::NEXTPNR_ICE40], ICE) {
        return;
    }
    let folder = project(ICE, ["IOT_46b_G0", "IOB_6a", "IOT_37a"], "1MHz", "");
    std::fs::write(folder.join("top.v"), TOP.replace("reg [31:0] n = 1;", "reg [31:0] n = 1; initial $system(\"true\");")).unwrap();
    let why = check(&folder).unwrap_err();
    assert!(why.contains("$system"), "{why}");
}
