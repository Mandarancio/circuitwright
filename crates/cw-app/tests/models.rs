//! Parts with SPICE models, from code to ngspice and back.

use std::path::Path;

use cw_app::sim;
use cw_doc::Lowered;

fn exe() -> String {
    std::env::var("CIRCUITWRIGHT_NGSPICE").unwrap_or_else(|_| "ngspice".into())
}

fn project(files: &[(&str, &str)]) -> (Lowered, Vec<cw_lang::ast::Analysis>) {
    let root = Path::new("/project");
    let find = |path: &Path| {
        let found = files.iter().find(|(name, _)| root.join(name) == path);
        found.map(|(_, text)| text.to_string())
    };
    let project = cw_lang::project::resolve_with(&root.join(files[0].0), root, &find);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
    let lowered = cw_doc::lower(&project.document).unwrap();
    assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
    (lowered, sim::analyses_of(&project.document))
}

/// As vendors write them for PSpice, which ngspice does not read by itself.
const AMP: &str = "\
.subckt amp inp inn vcc vee out PARAMS: gain=1e5
E1 mid 0 VALUE = { IF(gain*V(inp,inn) > V(vcc), V(vcc), IF(gain*V(inp,inn) < V(vee), V(vee), gain*V(inp,inn))) }
R1 mid out 10
Rin inp inn 1Meg
Rq vcc vee 10k
.ends
.model BC547 NPN(IS=1.8E-14 BF=400 VAF=80)
";

#[test]
fn an_amplifier_of_ones_own_amplifies() {
    let code = r#"
part opamp {
    left 3 "IN+", 2 "IN-"
    right 1 OUT
    top 8 VCC
    bottom 4 VEE
    model "amp.lib" amp (3, 2, 8, 4, 1)
}
VCC = 9V
U1 = opamp
VCC -- U1.VCC
GND -- U1.VEE
VCC -- R1 -- in -- R2 -- GND
in -- U1.3
out -- U1.OUT
out -- R3 -- U1.2 -- R4 -- GND
R1 = 80k
R2 = 10k
R3 = 20k
R4 = 10k
test "gain" { voltage out = 3V +- 1% }
"#;
    let (lowered, _) = project(&[("main.ecl", code), ("amp.lib", AMP)]);
    let (op, said) = sim::run_op(&lowered.schematic, &lowered.library, &lowered.models, &exe());
    let op = op.unwrap_or_else(|| panic!("{said:?}"));
    let outcomes = cw_doc::tests::run(&lowered, Some(&op));
    assert!(cw_doc::tests::all_passed(&outcomes), "{outcomes:?}");
    // 8.1 mW in the 10k of its own, less the 0.3 mW it gives to R3.
    let report = cw_thermal::report(&lowered.schematic, &lowered.library, &op, 25.0);
    let part = report.parts.iter().find(|part| part.reference == "U1").unwrap();
    assert!((part.power_w - 7.8e-3).abs() < 5e-5, "{part:?}");
}

#[test]
fn a_transistor_with_a_model_conducts() {
    let code = "import \"amp.lib\"\nVCC = 5V\nQ1 = npn BC547\nR1 = 1M\nR2 = 1k\n\
                VCC -- R1 -- Q1.B\nVCC -- R2 -- Q1.C\nQ1.E -- GND\n\
                test \"on\" { current Q1 = 1.8mA +- 10% }\n";
    let (lowered, _) = project(&[("main.ecl", code), ("amp.lib", AMP)]);
    let (op, said) = sim::run_op(&lowered.schematic, &lowered.library, &lowered.models, &exe());
    let outcomes = cw_doc::tests::run(&lowered, op.as_ref());
    assert!(cw_doc::tests::all_passed(&outcomes), "{outcomes:?} {said:?}");
}

#[test]
fn a_model_ngspice_refuses_is_told_with_its_reason() {
    let lib = ".subckt bad a b\nR1 a b {nothing}\n.ends\n";
    let code = "import \"bad.lib\"\nVCC = 5V\npart bad { pins 1 a, 2 b }\nU1 = bad\nVCC -- U1 -- GND\n";
    let (lowered, _) = project(&[("main.ecl", code), ("bad.lib", lib)]);
    let (op, said) = sim::run_op(&lowered.schematic, &lowered.library, &lowered.models, &exe());
    assert!(op.is_none());
    let error = said.error.expect("a reason");
    assert!(error.contains("nothing"), "{error}");
}

#[test]
fn the_blinker_blinks() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/blinker");
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    // The example's timer, with values of its own: those of the example are
    // there to be played with.
    let code = "import ne555 from \"chips.ecl\"\nimport \"models.lib\"\n\
        VCC = 5V\nU1 = ne555\nR1 = 10k\nR2 = 47k\nR3 = 470\nC1 = 10uF\nC2 = 10nF\nD1 = led red\n\
        VCC -- (U1.VCC, U1.RESET)\nVCC -- R1 -- U1.DISCH -- R2 -- timing -- C1 -- GND\n\
        timing -- (U1.TRIG, U1.THRES)\nU1.CONT -- C2 -- GND\n\
        U1.OUT -- light -- R3 -- D1 -- GND\nU1.GND -- GND\nsimulate {\n    tran 3s\n}\n";
    let (chips, models) = (read("chips.ecl"), read("models.lib"));
    let files = [("main.ecl", code), ("chips.ecl", &chips), ("models.lib", &models)];
    let (lowered, analyses) = project(&files);
    let netlist = cw_netlist::resolve(&lowered.schematic, &lowered.library);
    let left_out = cw_sim::spice::not_simulated_with(&netlist, &lowered.models);
    assert!(left_out.is_empty(), "{left_out:?}");
    let plot = sim::run(&lowered.schematic, &lowered.library, &lowered.models, &analyses, &exe());
    assert_eq!(plot.result.error, None);
    let curve = plot.series.iter().find(|series| series.name == "v(light)").expect("the output");
    let rises: Vec<f64> = (1..curve.len())
        .filter(|&i| curve.y[i - 1] < 2.0 && curve.y[i] >= 2.0)
        .map(|i| curve.x[i])
        .collect();
    assert!(rises.len() >= 3, "{rises:?}");
    // 0.693 (R1 + 2 R2) C1
    let period = rises[2] - rises[1];
    assert!((period - 0.72).abs() < 0.04, "{period}");
}
