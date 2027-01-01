//! Projects of electronics only, and with programs, and how one becomes the
//! other.

use std::path::PathBuf;

use cw_build::edit::Editor;
use cw_build::export::{self, Extras};
use cw_build::program::{self, Kind};
use cw_build::{Design, find};

/// A chip of one's own, so that no library is needed.
const PICO: &str = r#"
part pico {
    left 1 GPIO0, 2 GPIO1, 3 GND, 19 GPIO14, 20 GPIO15
    right 36 "3V3", 31 "GPIO26/ADC0"
}
U1 = pico
R1 = 680
D1 = led
U1.GPIO15 -- lamp -- R1 -- D1.A
D1.K -- GND
SW1 = button
U1.GPIO14 -- KEY -- SW1 -- GND
"#;

const ICE: &str = r#"
part ice40up5k {
    left 39 RGB0, 35 IOT_46b_G0, 2 IOB_6a, 3 IOB_9b, 14 IOB_32a_SPI_SO
    right 5 VCC, 49 GND
}
U5 = ice40up5k
R1, R2, R3 = 1k
U5.IOT_46b_G0 -- CLK12 -- R1 -- GND
U5.IOB_6a -- LED1 -- R2 -- GND
U5.IOB_9b -- R3 -- GND
R4, R5 = 1k
U5.RGB0 -- LAMP -- R4 -- GND
U5.IOB_32a_SPI_SO -- FLASH -- R5 -- GND
"#;

struct Project(PathBuf);

impl Project {
    fn new(code: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("cw-program-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("main.ecl"), code).unwrap();
        Project(folder)
    }

    fn design(&self) -> Design {
        let design = Design::open_unrouted(&self.0.join("main.ecl"));
        assert!(design.lowered.is_some(), "{:?}", design.problems);
        design
    }

    /// Changes the code, by the design as it is.
    fn edit(&self, change: impl FnOnce(&mut Editor, &Design)) {
        let design = self.design();
        let texts: Vec<&str> = design.files.texts.iter().map(String::as_str).collect();
        let mut editor = Editor::new(&design.files.document, &texts);
        change(&mut editor, &design);
        for (file, text) in editor.finish() {
            std::fs::write(&design.files.files[file], text).unwrap();
        }
    }

    fn convert(&self) -> program::Added {
        let design = self.design();
        let lowered = design.lowered.as_ref().unwrap();
        let added = program::add(lowered, &program::chips(lowered)[0], &self.0, None).unwrap();
        self.edit(|editor, _| editor.append(added.code.clone()));
        program::write(&self.0, &added.files).unwrap();
        added
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
    }

    fn problems(&self) -> Vec<String> {
        self.design().problems.into_iter().map(|problem| problem.message).collect()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_project_gets_firmware_and_loses_it_again() {
    let project = Project::new(PICO);
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    assert_eq!(program::kind(lowered), Kind::Electronics);
    let chips = program::chips(lowered);
    assert_eq!(chips.len(), 1);
    assert_eq!((chips[0].name.as_str(), chips[0].family(), chips[0].programmed), ("U1", "RP2040", false));

    project.convert();
    assert!(project.read("main.ecl").ends_with("\n\nfirmware U1 \"firmware/build/app.elf\"\n"));
    let pins = project.read("firmware/pins.h");
    assert!(pins.contains("#define PIN_KEY 14  // KEY\n#define PIN_LAMP 15  // lamp\n"), "{pins}");
    assert!(project.read("firmware/CMakeLists.txt").contains("set(PICO_BOARD pico "));
    assert!(project.problems().iter().any(|problem| problem.contains("app.elf is not there")));
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    assert_eq!(program::kind(lowered), Kind::Mixed);
    let chip = &program::chips(lowered)[0];
    assert!(chip.programmed);
    assert!(program::add(lowered, chip, &project.0, None).is_err(), "it has one");

    // And back. What was written stays.
    let mut tests = 9;
    project.edit(|editor, design| tests = program::remove(editor, &design.files.document, chip));
    assert_eq!(tests, 0);
    assert_eq!(program::kind(project.design().lowered.as_ref().unwrap()), Kind::Electronics);
    assert_eq!(project.read("main.ecl").trim(), PICO.trim());

    // Once more: the user's files are not written over.
    std::fs::write(project.0.join("firmware/main.c"), "mine").unwrap();
    assert!(project.convert().files.is_empty());
    assert_eq!(project.read("firmware/main.c"), "mine");
}

#[test]
fn a_program_that_is_there_has_to_be_for_the_chip() {
    let project = Project::new(PICO);
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    let chip = &program::chips(lowered)[0];
    let built = |chip: &str| format!("{}/../cw-cosim/tests/firmware/{chip}/blink.elf", env!("CARGO_MANIFEST_DIR"));
    let error = program::add(lowered, chip, &project.0, Some(built("rp2350").as_ref())).unwrap_err();
    assert!(error.contains("is for an RP2350, and `U1` is an RP2040"), "{error}");
    std::fs::copy(built("rp2040"), project.0.join("blink.elf")).unwrap();
    let added = program::add(lowered, chip, &project.0, Some(&project.0.join("blink.elf"))).unwrap();
    assert_eq!(added.code, "firmware U1 \"blink.elf\"");
    assert!(added.files.is_empty());
}

#[test]
fn tests_that_need_a_program_are_counted() {
    let tests = "firmware U1 \"a.elf\"\ntest \"a\" { console U1 contains \"x\" within 1s }\n\
                 test \"b\" {\n    when console U1 contains \"x\" { press SW1 }\n    run 1ms\n}\ntest \"c\" { value R1 = 680 }\n";
    let project = Project::new(&format!("{PICO}{tests}"));
    let chip = program::chips(project.design().lowered.as_ref().unwrap())[0].clone();
    let mut count = 0;
    project.edit(|editor, design| count = program::remove(editor, &design.files.document, &chip));
    assert_eq!(count, 2);
}

#[test]
fn an_fpga_gets_its_ports_and_the_file_of_its_pins() {
    let project = Project::new(ICE);
    let added = project.convert();
    assert!(added.told.contains("1 of its nets have no name"), "{}", added.told);
    let code = project.read("main.ecl");
    assert!(code.contains("fpga U5 {\n    source \"gateware/top.v\"\n    top top\n    port clk12 = CLK12\n    port lamp = LAMP\n    port led1 = LED1\n}\n"), "{code}");
    let top = project.read("gateware/top.v");
    assert!(top.contains("    input wire clk12,  // CLK12\n    input wire lamp,  // LAMP\n    input wire led1  // LED1\n);"), "{top}");
    // The net without a name is told by its pin.
    let problems = project.problems();
    assert!(problems.contains(&"`U5` has no port for pin 3".to_string()), "{problems:?}");
    assert_eq!(program::kind(project.design().lowered.as_ref().unwrap()), Kind::Mixed);

    let design = project.design();
    let files = export::build(design.lowered.as_ref().unwrap(), &project.0.join("build"), "main", Extras::default()).unwrap();
    assert!(files.iter().any(|file| file.ends_with("U5.pcf")));
    let pins = project.read("build/U5.pcf");
    assert!(pins.ends_with("\nset_io clk12 35\nset_io lamp 39\nset_io led1 2\n"), "{pins}");
}

#[test]
fn a_pin_file_says_what_its_format_can() {
    let ports = "fpga U5 {\n    source \"no.v\"\n    clock clk = CLK12 12MHz\n    port \"d[0]\" = LED1 pull up drive 8mA\n    port x = GND\n    port n = U5.IOB_9b\n}\n";
    let project = Project::new(&format!("{ICE}{ports}"));
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    let text = cw_doc::fpga::constraints(lowered, &lowered.fpgas[0]).unwrap().1;
    let lines: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(lines, ["set_io clk 35", "set_frequency clk 12", "set_io -pullup yes d[0] 2", "set_io n 3"]);
    let problems = project.problems();
    for wanted in ["no word for `drive`", "`x` has no pin", "no.v is not there"] {
        assert!(problems.iter().any(|problem| problem.contains(wanted)), "{wanted}: {problems:?}");
    }

    // The same on an ECP5.
    let project = Project::new(&format!("{ICE}{ports}").replace("ice40up5k", "lfe5u"));
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    let (format, text) = cw_doc::fpga::constraints(lowered, &lowered.fpgas[0]).unwrap();
    assert_eq!(format.extension(), "lpf");
    assert!(text.contains("LOCATE COMP \"d[0]\" SITE \"2\";\nIOBUF PORT \"d[0]\" PULLMODE=UP DRIVE=8;\n"), "{text}");
    assert!(text.contains("FREQUENCY PORT \"clk\" 12 MHZ;"), "{text}");
    assert!(!project.problems().iter().any(|problem| problem.contains("no word")));
}

/// The files of AMD's, Cologne Chip's and Gowin's FPGAs, with the levels by the
/// voltage of each bank.
#[test]
fn each_maker_has_its_file_of_pins() {
    let build = |value: &str, pins: &str, feeds: &str, [clock, key]: [&str; 2]| {
        let code = format!(
            "part chip {{\n    left {pins}\n}}\nU5 = chip \"{value}\"\nV1 = 1.8V\nV3 = 3.3V\n{feeds}J1 = connector 2\nCLK -- J1.1 -- U5.{clock}\nKEY -- J1.2 -- U5.{key}\n\
             fpga U5 {{\n    source \"top.v\"\n    clock clk = CLK 25MHz\n    port \"d[0]\" = KEY pull up drive 5mA\n}}\n"
        );
        let project = Project::new(&code);
        std::fs::write(project.0.join("top.v"), "module top; endmodule\n").unwrap();
        let design = project.design();
        let files = export::build(design.lowered.as_ref().unwrap(), &project.0.join("build"), "main", Extras::default()).unwrap();
        let read = |kind: &str| files.iter().find(|file| file.ends_with(format!("U5.{kind}"))).map(|file| std::fs::read_to_string(file).unwrap());
        let text = |kind: &str| read(kind).map(|text| text.lines().skip(1).map(|line| format!("{line}\n")).collect::<String>());
        (text("xdc").or(text("ccf")).or(text("cst")).unwrap(), read("sdc"), project.problems())
    };
    let sdc = Some("create_clock -name {clk} -period 40.000 [get_ports {clk}]\n".to_string());

    let (pins, clocks, problems) = build(
        "XC7A35T-1CSG324C",
        "E3 IO_L12P_T1_MRCC_35, D9 IO_L6N_T0_16, H1 VCCO_35, H2 VCCO_16",
        "V3 -- U5.VCCO_35\nV1 -- U5.VCCO_16\n",
        ["IO_L12P_T1_MRCC_35", "IO_L6N_T0_16"],
    );
    assert_eq!(
        pins,
        "set_property PACKAGE_PIN E3 [get_ports {clk}]\nset_property IOSTANDARD LVCMOS33 [get_ports {clk}]\ncreate_clock -period 40.000 [get_ports {clk}]\n\
         set_property PACKAGE_PIN D9 [get_ports {d[0]}]\nset_property IOSTANDARD LVCMOS18 [get_ports {d[0]}]\n\
         set_property PULLTYPE PULLUP [get_ports {d[0]}]\nset_property DRIVE 8 [get_ports {d[0]}]\n"
    );
    assert_eq!(clocks, None);
    assert!(problems.iter().any(|problem| problem.contains("drives 4, 8, 12, 16 mA, not 5: 8 mA is taken")), "{problems:?}");
    assert!(!problems.iter().any(|problem| problem.contains("LVCMOS33") || problem.contains("not supported")), "{problems:?}");

    let (pins, _, problems) = build("XC7A35T-1CSG324C", "E3 IO_L12P_T1_MRCC_35, D9 IO_L6N_T0_16", "", ["IO_L12P_T1_MRCC_35", "IO_L6N_T0_16"]);
    assert!(pins.matches("LVCMOS33").count() == 2, "{pins}");
    assert!(problems.iter().any(|problem| problem.contains("the levels of `clk` and one other on `U5` are taken as LVCMOS33")), "{problems:?}");

    let (pins, clocks, _) = build("CCGM1A1", "N14 IO_SB_A8, U13 IO_SB_B5, N11 VDD_SB", "V1 -- U5.VDD_SB\n", ["IO_SB_A8", "IO_SB_B5"]);
    assert_eq!(pins, "Net \"clk\" Loc = \"IO_SB_A8\";\nNet \"d[0]\" Loc = \"IO_SB_B5\" | PULLUP=true | DRIVE=6;\n");
    assert_eq!(clocks, sdc);

    let (pins, clocks, _) = build("GW1NR-LV9QN88PC6/I5", "52 IOR17A, 3 IOT2A, 1 VCCIO1", "V3 -- U5.VCCIO1\n", ["IOR17A", "IOT2A"]);
    assert_eq!(
        pins,
        "IO_LOC \"clk\" 52;\nIO_PORT \"clk\" IO_TYPE=LVCMOS33;\nIO_LOC \"d[0]\" 3;\nIO_PORT \"d[0]\" IO_TYPE=LVCMOS33 PULL_MODE=UP DRIVE=8;\n"
    );
    assert_eq!(clocks, sdc);
}

/// As KiCad draws them: the pins for clocks, the banks and those that load the
/// design.
#[test]
fn the_symbols_of_kicad_are_understood() {
    for (symbol, clock, other, feed) in [
        ("FPGA_Xilinx_Artix7:XC7A35T-CPG236", "A16", "A14", "VCCO_16"),
        ("FPGA_CologneChip_GateMate:CCGM1A1", "N14", "P11", "VDD_SB"),
    ] {
        if cw_kicad::installed::symbol(symbol).is_err() {
            return;
        }
        let code = |pin: &str| {
            format!(
                "U5 = \"{symbol}\"\nV1 = 1.8V\nV3 = 3.3V\nV1 -- U5.{feed}\nJ1 = connector 1\nR1 = 10k\nV3 -- R1 -- CLK -- J1.1 -- U5.{pin}\n\
                 fpga U5 {{\n    source \"top.v\"\n    clock clk = CLK 25MHz\n}}\n"
            )
        };
        let good = Project::new(&code(clock)).problems();
        assert!(!good.iter().any(|problem| problem.contains("the clock `clk` comes in there")), "{good:?}");
        assert!(good.iter().any(|problem| problem.contains("its bank has 1.8 V") && problem.contains(feed)), "{good:?}");
        let bad = Project::new(&code(other)).problems();
        assert!(bad.iter().any(|problem| problem.contains("the clock `clk` comes in there")), "{bad:?}");
    }
}

#[test]
fn a_new_project_of_either_kind_is_sound() {
    for kind in [Kind::Electronics, Kind::Mixed] {
        let folder = std::env::temp_dir().join(format!("cw-new-{}", uuid::Uuid::new_v4()));
        let entry = find::create(&folder, kind).unwrap();
        let design = Design::open_unrouted(&entry);
        assert_eq!(program::kind(design.lowered.as_ref().unwrap()), kind);
        assert!(!design.problems.iter().any(|problem| problem.message.contains("not there")), "{:?}", design.problems);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

/// nextpnr takes the file: a design with a clock, a pull-up and a bus. It and
/// yosys are only for this test, which returns early without them.
/// `CW_NEXTPNR` names another program than `nextpnr-ice40`.
#[test]
fn nextpnr_takes_the_file_of_pins() {
    let nextpnr = std::env::var("CW_NEXTPNR").unwrap_or("nextpnr-ice40".into());
    let is_there = |program: &str| std::process::Command::new(program).arg("--version").output().is_ok();
    let symbol = "FPGA_Lattice:ICE40UP5K-SG48ITR";
    if !is_there(&nextpnr) || !is_there("yosys") || cw_kicad::installed::symbol(symbol).is_err() {
        return;
    }
    let project = Project::new(&format!(
        "V3 = 3.3V\nU5 = \"{symbol}\"\nV3 -- (U5.VCCIO_0, U5.VCCIO_2)\nJ1 = connector 5\nCLK12 -- J1.1 -- U5.IOT_46b_G0\n\
         KEY -- J1.2 -- U5.IOB_6a\nLED -- J1.3 -- U5.IOT_37a\nD0 -- J1.4 -- U5.IOT_38b\nD1 -- J1.5 -- U5.IOT_39a\n\
         fpga U5 {{\n    source \"top.v\"\n    top top\n    clock clk = CLK12 12MHz\n    port key = KEY pull up\n    port led = LED\n\
             port \"d[0]\" = D0\n    port \"d[1]\" = D1\n}}\n"
    ));
    let folder = &project.0;
    let design = project.design();
    let lowered = design.lowered.as_ref().unwrap();
    std::fs::write(folder.join("U5.pcf"), cw_doc::fpga::constraints(lowered, &lowered.fpgas[0]).unwrap().1).unwrap();
    let verilog = "module top(input clk, input key, output led, output [1:0] d);\n\
        reg [7:0] n = 0;\n always @(posedge clk) n <= n + 1;\n assign led = n[7] & key;\n assign d = n[1:0];\nendmodule\n";
    std::fs::write(folder.join("top.v"), verilog).unwrap();
    let run = |program: &str, arguments: &[&str]| {
        let output = std::process::Command::new(program).args(arguments).current_dir(folder).output().unwrap();
        let text = String::from_utf8_lossy(&output.stderr).into_owned();
        assert!(output.status.success(), "{program}: {text}");
        text
    };
    run("yosys", &["-q", "-p", "read_verilog top.v; synth_ice40 -top top -json top.json"]);
    let told = run(&nextpnr, &["--up5k", "--package", "sg48", "--json", "top.json", "--pcf", "U5.pcf", "--asc", "top.asc"]);
    for port in ["clk", "key", "led", "d[0]", "d[1]"] {
        assert!(told.contains(&format!("constrained '{port}' to bel")), "{port}: {told}");
    }
    assert!(!told.contains("unmatched constraint"), "{told}");
}
