//! The linter: what it warns of, and what it lets be.

use cw_doc::Rules;
use cw_lang::Diagnostic;

/// A chip of our own, whose pins have only names to go by.
const CHIP: &str = "part chip { left 1 IN, 2 OUT\n top 8 VCC\n bottom 4 GND }\nVCC = 5V\n";

fn lint(code: &str) -> Vec<Diagnostic> {
    lint_by(code, Rules::built_in())
}

fn lint_by(code: &str, rules: &Rules) -> Vec<Diagnostic> {
    let code = format!("{CHIP}{code}");
    let (document, problems, _) = cw_lang::parse(&code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    let lowered = cw_doc::lower_unrouted(&document).unwrap_or_else(|error| panic!("{error}\n{code}"));
    cw_doc::lint(&lowered, &[&code], rules)
}

/// The rules broken, with what is said.
fn told(code: &str) -> Vec<(String, String)> {
    let found = lint(code).into_iter();
    found.map(|problem| (problem.rule.unwrap_or_default(), problem.message)).collect()
}

fn rules(code: &str) -> Vec<String> {
    told(code).into_iter().map(|told| told.0).collect()
}

fn has(symbol: &str) -> bool {
    cw_kicad::installed::symbol(symbol).is_ok()
}

const POWERED: &str = "VCC -- U1.VCC\nU1.GND -- GND\nU1.IN -- a -- U1.OUT\n";

#[test]
fn a_chip_needs_a_capacitor_at_its_supply() {
    let bare = format!("U1 = chip\n{POWERED}");
    let found = told(&bare);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].0 == "decoupling" && found[0].1.contains("`U1`") && found[0].1.contains("`VCC`"));
    assert_eq!(rules(&format!("{bare}C1 = 100nF\nVCC -- C1 -- GND\n")), [""; 0]);
    // One from elsewhere to ground, or to a signal, does not do.
    assert_eq!(rules(&format!("{bare}C1 = 100nF\nVCC -- C1 -- a\n")), ["decoupling"]);
    // Nor does a resistor.
    assert_eq!(rules(&format!("{bare}R1 = 1k\nVCC -- R1 -- GND\n")), ["decoupling"]);
}

#[test]
fn on_the_board_the_capacitor_is_to_be_near() {
    let at = |x: f64| {
        format!(
            "U1 = chip\nC1 = 100nF\n{POWERED}VCC -- C1 -- GND\n\
             board {{\nplace U1 at 10, 10\nplace C1 at {x}, 10\n}}\n"
        )
    };
    assert_eq!(rules(&at(14.0)), [""; 0]);
    let far = told(&at(60.0));
    assert!(far.len() == 1 && far[0].0 == "decoupling" && far[0].1.contains("mm away"), "{far:?}");
}

#[test]
fn without_a_board_every_chip_needs_its_own() {
    let two = "U1, U2 = chip\nVCC -- (U1.VCC, U2.VCC)\n(U1.GND, U2.GND) -- GND\n\
               U1.OUT -- U2.IN\nU2.OUT -- U1.IN\nC1, C2 = 100nF\nVCC -- C1 -- GND\n";
    let found = told(two);
    assert!(found.len() == 1 && found[0].1.contains("`U1` and `U2` share `C1`"), "{found:?}");
    assert_eq!(rules(&format!("{two}VCC -- C2 -- GND\n")), [""; 0]);
}

#[test]
fn a_supply_pin_on_nothing_is_told() {
    let found = told("U1 = chip\nU1.GND -- GND\nU1.IN -- U1.OUT\n");
    assert!(found.len() == 1 && found[0].0 == "unconnected" && found[0].1.contains("`VCC`"), "{found:?}");
}

#[test]
fn a_connector_only_passes_the_supply_on() {
    assert_eq!(rules("J1 = chip\nVCC -- J1.VCC\nJ1.GND -- GND\n"), [""; 0]);
}

#[test]
fn a_comment_allows_it() {
    let with = |line: &str| rules(&format!("{line}\n{POWERED}"));
    assert_eq!(with("U1 = chip   # allow: decoupling"), [""; 0]);
    assert_eq!(with("U1 = chip   // allow: outputs, decoupling  the module has one"), [""; 0]);
    assert_eq!(with("# allow: decoupling\nU1 = chip"), [""; 0]);
    // KiCad's own checks have names that the linter need not know.
    let kicads = lint(&format!("U1 = chip   # allow: decoupling, courtyards_overlap\n{POWERED}"));
    assert!(kicads.is_empty(), "{kicads:?}");
    // Another rule, another line.
    assert_eq!(with("U1 = chip   # allow: outputs"), ["decoupling"]);
    assert_eq!(with("# allow: decoupling\n\nU1 = chip"), ["decoupling"]);
    let wrong = lint(&format!("U1 = chip   # allow: decouplin\n{POWERED}"));
    let wrong: Vec<_> = wrong.iter().filter(|problem| problem.rule.is_none()).collect();
    assert!(wrong.len() == 1 && wrong[0].message.contains("no rule `decouplin`"), "{wrong:?}");
    let code = format!("{CHIP}U1 = chip   # allow: decouplin\n");
    assert_eq!(&code[wrong[0].span.start..wrong[0].span.end], "decouplin");
}

#[test]
fn a_circuit_used_twice_is_told_of_once() {
    let code = "circuit buffer {\ninput in, vcc\noutput out\nU1 = chip\nvcc -- U1.VCC\nU1.GND -- GND\n\
                in -- U1.IN\nU1.OUT -- out\n}\n\
                A = buffer { in = B.out, vcc = VCC }\nB = buffer { in = A.out, vcc = VCC }\n";
    assert_eq!(rules(code), ["decoupling"]);
}

#[test]
fn inputs_and_outputs_go_by_the_library() {
    if !has("Amplifier_Operational:TL071") || !has("Comparator:LM393") {
        return;
    }
    let amp = "VEE = -5V\nU1, U2 = \"Amplifier_Operational:TL071\"\nC1, C2, C3, C4 = 100nF\n\
               VCC -- (U1.7, U2.7)\nVEE -- (U1.4, U2.4)\nVCC -- (C1, C2) -- GND\nVEE -- (C3, C4) -- GND\n\
               U1.3 -- GND\nU2.3 -- GND\n";
    let found = told(&format!("{amp}U1.2 -- U1.6\nU2.6 -- R1.1\nR1 = 1k\nR1.2 -- GND\n"));
    assert!(found.len() == 1 && found[0].0 == "unconnected" && found[0].1.contains("`U2`"), "{found:?}");
    let found = told(&format!("{amp}(U1.2, U2.2) -- x -- (U1.6, U2.6)\n"));
    assert!(found.len() == 1 && found[0].0 == "outputs" && found[0].1.contains("`U1.6` and"), "{found:?}");
}

#[test]
fn both_supplies_of_an_amplifier_are_told() {
    if !has("Amplifier_Operational:TL071") {
        return;
    }
    let code = "VEE = -5V\nU1 = \"Amplifier_Operational:TL071\"\nVCC -- U1.7\nVEE -- U1.4\n\
                U1.3 -- GND\nU1.2 -- U1.6\n";
    let found = told(code);
    assert!(found.len() == 1 && found[0].1.contains("from `V-` and `V+`"), "{found:?}");
}

#[test]
fn an_open_collector_needs_a_pull_up() {
    if !has("Comparator:LM393") {
        return;
    }
    let code = "U1 = \"Comparator:LM393\"\nU2 = chip\nC1, C2 = 100nF\nVCC -- (C1, C2) -- GND\n\
                VCC -- (U1.8, U2.VCC)\n(U1.4, U2.GND) -- GND\n(U1.3, U1.5, U1.6) -- GND\n\
                U2.OUT -- U1.2\nU1.1 -- out -- U2.IN\n";
    assert_eq!(rules(code), ["pull-up"]);
    assert_eq!(rules(&format!("{code}R1 = 10k\nVCC -- R1 -- out\n")), [""; 0]);
}

/// A sensor and what it talks to, both with their capacitors.
const BUS: &str = "part sensor { left 1 SDA, 2 SCL\n top 8 VCC\n bottom 4 GND }\n\
    part mcu { left 1 A, 2 B\n top 8 VCC\n bottom 4 GND }\nU1 = sensor\nU2 = mcu\nC1, C2 = 100nF\n\
    VCC -- (U1.VCC, U2.VCC)\n(U1.GND, U2.GND) -- GND\nVCC -- (C1, C2) -- GND\n";

#[test]
fn an_i2c_line_needs_a_pull_up() {
    let bare = format!("{BUS}U1.SDA -- U2.A\nU1.SCL -- U2.B\n");
    let found = told(&bare);
    // Both lines at once.
    assert!(found.len() == 1 && found[0].0 == "i2c-pull-up", "{found:?}");
    assert!(found[0].1.contains("`SDA` and `SCL`"), "{found:?}");
    let up = "R1, R2 = 4k7\nVCC -- (R1.1, R2.1)\nR1.2 -- U1.SDA\nR2.2 -- U1.SCL\n";
    assert_eq!(rules(&format!("{bare}{up}")), [""; 0]);
    // To ground is not up, and through a resistor in the line is.
    let down = up.replace("VCC", "GND");
    assert_eq!(rules(&format!("{bare}{down}")), ["i2c-pull-up"]);
    let series = format!("{BUS}R3, R4 = 33\nU1.SDA -- R3 -- U2.A\nU1.SCL -- R4 -- U2.B\n");
    assert_eq!(rules(&series), ["i2c-pull-up"]);
    assert_eq!(rules(&format!("{series}{}", up.replace("U1.SDA", "U2.A").replace("U1.SCL", "U2.B"))), [""; 0]);
}

#[test]
fn the_code_can_say_what_a_net_is_for() {
    let code = BUS.replace("SDA", "D").replace("SCL", "C") + "U1.D -- one -- U2.A\nU1.C -- two -- U2.B\n";
    assert_eq!(rules(&code), [""; 0]);
    let found = told(&format!("{code}interface i2c one, two\n"));
    assert!(found.len() == 1 && found[0].1.contains("`D` and `C`"), "{found:?}");
    // SCLK is of another bus.
    assert_eq!(rules(&code.replace("two", "SCLK")), [""; 0]);
    let wrong = lint(&format!("{code}interface i3c one\ninterface i2c on\n"));
    let wrong: Vec<&str> = wrong.iter().map(|problem| problem.message.as_str()).collect();
    assert!(wrong.len() == 2 && wrong[0].contains("no interface `i3c`") && wrong[1].contains("to `on`"), "{wrong:?}");
}

#[test]
fn an_interface_can_be_said_within_a_circuit() {
    let code = "part two { left 1 A, 2 B\n top 8 VCC\n bottom 4 GND }\n\
        circuit pair {\ninput vcc\ninterface i2c line\nU1, U2 = two\nC1, C2 = 100nF\n\
        vcc -- (U1.VCC, U2.VCC, C1.1, C2.1)\n(U1.GND, U2.GND, C1.2, C2.2) -- GND\nU1.A -- line -- U2.A\n}\n\
        P = pair { vcc = VCC }\nQ = pair { vcc = VCC }\n";
    assert_eq!(rules(code), ["i2c-pull-up"]);
}

#[test]
fn usb_needs_protection_at_its_connector() {
    let usb = "part plug { left 1 VBUS, 2 D+, 3 D-, 4 GND }\npart esd { left 1 A, 2 B\n bottom 3 GND }\n\
        part phy { left 1 P, 2 M\n top 8 VCC\n bottom 4 GND }\n\
        J1 = plug\nU1 = phy\nC1 = 100nF\nJ1.GND -- GND\nU1.GND -- GND\nJ1.VBUS -- VCC\nVCC -- U1.VCC\nVCC -- C1 -- GND\n"
        .replace("D+", "\"D+\"").replace("D-,", "\"D-\",");
    let bare = format!("{usb}J1.2 -- U1.P\nJ1.3 -- U1.M\n");
    let found = told(&bare);
    assert!(found.len() == 1 && found[0].0 == "usb-esd" && found[0].1.contains("`D+` and `D-`"), "{found:?}");
    assert_eq!(rules(&format!("{bare}D1 = esd\nD1.A -- J1.2\nD1.B -- J1.3\nD1.GND -- GND\n")), [""; 0]);
    // Only one of the two lines.
    let found = told(&format!("{bare}D1 = esd\nD1.A -- J1.2\nD1.GND -- GND\n"));
    assert!(found.len() == 1 && !found[0].1.contains("D+") && found[0].1.contains("D-"), "{found:?}");
}

#[test]
fn a_crystal_needs_its_load() {
    if !has("Device:Crystal_GND24") {
        return;
    }
    let code = format!("{BUS}R1, R2 = 4k7\nVCC -- R1 -- U1.SDA\nVCC -- R2 -- U1.SCL\n\
        Y1 = \"Device:Crystal_GND24\" 12MHz\nU2.A -- Y1.1\nU2.B -- Y1.3\n(Y1.2, Y1.4) -- GND\nC3, C4 = 15pF\n");
    let found = told(&code);
    assert!(found.len() == 1 && found[0].0 == "crystal-load" && found[0].1.contains(" and "), "{found:?}");
    assert_eq!(rules(&format!("{code}Y1.1 -- C3 -- GND\n")), ["crystal-load"]);
    assert_eq!(rules(&format!("{code}Y1.1 -- C3 -- GND\nY1.3 -- C4 -- GND\n")), [""; 0]);
}

/// A folder of a project with these files in `rules`.
fn with_rules(files: &[(&str, &str)]) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("cw-rules-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(folder.join("rules")).unwrap();
    for (name, text) in files {
        std::fs::write(folder.join("rules").join(name), text).unwrap();
    }
    folder
}

#[test]
fn a_project_has_rules_of_its_own() {
    let folder = with_rules(&[
        ("names.toml", "[interface.cc]\npin = [\"CC1\", \"CC2\"]\n"),
        (
            "usb-cc.toml",
            "about = \"a\"\nmessage = \"no 5.1k at {pins}\"\n[[pin]]\ninterface = \"cc\"\n\
             [needs]\npart = \"resistor\"\nto = \"ground\"\nvalue = [\"4.9k\", \"5.3k\"]\n",
        ),
        ("decoupling.toml", "about = \"the supply is measured by itself\"\noff = true\n"),
        ("broken.toml", "about = \"a\"\nneeds = 3\n"),
        ("notes.txt", "not a rule"),
    ]);
    let rules = Rules::of(&folder);
    let code = |value: &str| {
        format!("J1 = connector 3\npart c {{ left 1 CC1, 2 VBUS, 3 GND }}\nJ2 = c\nR1 = {value}\n\
                 J2.CC1 -- R1 -- GND\nJ2.GND -- GND\nU1 = chip   # allow: broken\n{POWERED}")
    };
    let found = lint_by(&code("5k1"), &rules);
    assert!(found.len() == 1 && found[0].message.contains("rules/broken.toml, line 2"), "{found:?}");
    let found = lint_by(&code("10k"), &rules);
    assert_eq!(found[0].rule.as_deref(), Some("usb-cc"), "{found:?}");
    std::fs::remove_dir_all(&folder).unwrap();
}

/// An FPGA by its pins alone, its bank 2 at 1.8 V and bank 0 at 3.3 V.
const FPGA: &str = "part ice40up5k { left 1 IOB_0a, 2 IOB_2a, 3 IOT_37a\n right 5 VCCIO_0, 7 VCCIO_2\n bottom 6 GND }
V3 = 3.3V\nV1 = 1.8V\nU5 = ice40up5k\nC1, C2, C3 = 100nF\nV3 -- U5.VCCIO_0\nV1 -- U5.VCCIO_2\nU5.GND -- GND
V3 -- C1 -- GND\nV1 -- C2 -- GND\nVCC -- C3 -- GND\n";

fn banks(code: &str) -> Vec<String> {
    let found = told(&format!("{FPGA}{code}")).into_iter();
    found.filter(|told| told.0 == "fpga-bank").map(|told| told.1).collect()
}

#[test]
fn a_bank_has_the_voltage_of_its_nets() {
    // By a pull-up.
    let pulled = |pin: &str, rail: &str| banks(&format!("R1 = 10k\n{rail} -- R1 -- key -- U5.{pin}\n"));
    assert_eq!(pulled("IOT_37a", "V3"), [""; 0]);
    assert_eq!(pulled("IOB_0a", "V1"), [""; 0]);
    let wrong = pulled("IOB_0a", "V3");
    assert_eq!(wrong.len(), 1, "{wrong:?}");
    for word in ["`U5`", "`IOB_0a`", "1.8 V by `VCCIO_2`", "`R1` pulls the net to 3.3 V"] {
        assert!(wrong[0].contains(word), "{word}: {wrong:?}");
    }
    // A divider is meant to change it.
    assert_eq!(banks("R1, R2 = 10k\nV3 -- R1 -- key -- R2 -- GND\nkey -- U5.IOB_0a\n"), [""; 0]);
    // By another chip, here at 5 V, and by what is tied to a supply.
    let chip = |pin: &str| banks(&format!("U1 = chip\nVCC -- U1.VCC\nU1.GND -- GND\nU1.OUT -- a -- U5.{pin}\n"));
    assert!(chip("IOT_37a")[0].contains("`U1` on the net runs at 5 V"));
    assert!(banks("U5.IOB_2a -- V3\n")[0].contains("`V3` is 3.3 V"));
    assert_eq!(banks("U5.IOB_2a -- GND\n"), [""; 0]);
    // It is silenced as the others are.
    let silent = format!("{FPGA}R1 = 10k\nV3 -- R1 -- key -- U5.IOB_0a\n").replace("U5 = ice40up5k", "U5 = ice40up5k  # allow: fpga-bank");
    assert!(!rules(&silent).contains(&"fpga-bank".to_string()));
}

/// The units of KiCad's symbols are the banks.
#[test]
fn the_banks_of_kicads_symbols() {
    if !has("FPGA_Lattice:ICE40UP5K-SG48ITR") {
        return;
    }
    let bank = |symbol: &str, pin: &str, feeds: &[&str]| {
        let mut code = format!("V3 = 3.3V\nV1 = 1.8V\nU5 = \"{symbol}\"\nR1 = 10k\nV3 -- R1 -- key -- U5.{pin}\n");
        feeds.iter().for_each(|feed| code += &format!("V1 -- U5.{feed}\n"));
        told(&code).into_iter().filter(|told| told.0 == "fpga-bank").map(|told| told.1).collect::<Vec<_>>()
    };
    for (symbol, pin, feed) in [
        ("FPGA_Lattice:ICE40UP5K-SG48ITR", "IOB_9b", "VCCIO_2"),
        ("FPGA_Lattice:ICE40UP5K-SG48ITR", "IOB_13b", "SPI_VCCIO1"),
        ("FPGA_Lattice:ICE40UP5K-SG48ITR", "IOT_37a", "VCCIO_0"),
        ("FPGA_Lattice:ICE40HX1K-TQ144", "IOL_1A", "VCCIO_3"),
        ("FPGA_Lattice:LFE5U-85F-8BG381x", "PL35A", "VCCIO7"),
        ("FPGA_Xilinx_Artix7:XC7A35T-CPG236", "IO_L6P_T0_16", "VCCO_16"),
    ] {
        let found = bank(symbol, pin, &[feed]);
        assert!(found.len() == 1 && found[0].contains(feed), "{symbol} {pin}: {found:?}");
    }
    assert_eq!(bank("FPGA_Lattice:ICE40UP5K-SG48ITR", "IOB_9b", &["VCCIO_0", "SPI_VCCIO1"]), [""; 0]);
}

/// A clock is to come in where the chip has a line for it.
#[test]
fn a_clock_comes_in_on_a_pin_for_clocks() {
    let found = |clock: &str, pins: &str| {
        let part = format!("part ice40up5k {{ left 1 IOB_0a, 2 {pins}, 3 IOT_37a\n right 5 VCCIO_0\n bottom 6 GND }}");
        let code = format!(
            "{part}\nV3 = 3.3V\nU5 = ice40up5k\nV3 -- U5.VCCIO_0\nU5.GND -- GND\nJ1 = connector 2\nJ1.1 -- CLK -- U5.{clock}\n\
             J1.2 -- led -- U5.IOT_37a\nfpga U5 {{\n    clock clk = CLK 12MHz\n    port led = led\n}}\n"
        );
        told(&code).into_iter().filter(|told| told.0 == "fpga-clock").map(|told| told.1).collect::<Vec<_>>()
    };
    let wrong = found("IOB_0a", "IOT_46b_G0");
    assert!(wrong.len() == 1 && wrong[0].contains("`clk`") && wrong[0].contains("`IOT_46b_G0` are"), "{wrong:?}");
    assert_eq!(found("IOT_46b_G0", "IOT_46b_G0"), [""; 0]);
    // Nothing tells which are.
    assert_eq!(found("IOB_0a", "IOT_46b"), [""; 0]);
}
