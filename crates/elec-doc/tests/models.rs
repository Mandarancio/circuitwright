//! SPICE models: which part gets which, and with what on which pin.

use std::path::{Path, PathBuf};

use elec_core::schematic::{Item, SymbolInstance};
use elec_doc::{Lowered, lower};

const LIBRARY: &str = "\
* A few models
.MODEL 1N4148 D (IS=4.35n N=1.906 RS=0.6458
+ BV=110 CJO=0.7p) ; a comment
.model 2N3904 NPN(IS=1E-14 BF=300 VAF=100)
.model FET NMOS (VTO=2 KP=1)
.model unused D (IS=1p)
.param gain=100k

.SUBCKT opamp in+ in- vcc vee out PARAMS: extra=1
E1 mid 0 in+ in- {gain}
R1 mid out 10
D1 out vcc clamp
D2 vee out clamp
.ENDS opamp

.model clamp D (IS=1e-12)

.subckt numbers 1 2 3
R1 1 2 1k
R2 2 3 1k
.ends
.subckt odd foo bar baz
R1 foo bar 1k
R2 bar baz 1k
.ends
.control
shell echo no
.endc
";

fn read(files: &[(&str, &str)]) -> (elec_lang::project::ProjectFiles, PathBuf) {
    let root = PathBuf::from("/project");
    let files: Vec<(PathBuf, String)> =
        files.iter().map(|(name, text)| (root.join(name), text.to_string())).collect();
    let find = |path: &Path| files.iter().find(|file| file.0 == path).map(|file| file.1.clone());
    (elec_lang::project::resolve_with(&files[0].0, &root, &find), root)
}

fn lowered(code: &str) -> Lowered {
    let (project, _) = read(&[("main.ecl", code), ("parts.lib", LIBRARY)]);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
    lower(&project.document).unwrap_or_else(|error| panic!("{error}\n{code}"))
}

/// A part's model: the device, its name, and the pins in the model's order.
fn model(lowered: &Lowered, reference: &str) -> Option<(String, String, String)> {
    let field = |symbol: &SymbolInstance, name: &str| {
        let property = symbol.properties.iter().find(|p| p.name == name)?;
        Some((property.value.clone(), property.hidden))
    };
    let symbol = lowered.schematic.items.iter().find_map(|item| match item {
        Item::Symbol(symbol) if field(symbol, "Reference")?.0 == reference => Some(symbol),
        _ => None,
    })?;
    let (device, hidden) = field(symbol, "Sim.Device")?;
    assert!(hidden, "not for the sheet");
    Some((device, field(symbol, "Sim.Name")?.0, field(symbol, "Sim.Pins")?.0))
}

fn is(device: &str, name: &str, pins: &str) -> Option<(String, String, String)> {
    Some((device.into(), name.into(), pins.into()))
}

const AMP: &str = "part amp { left 3 \"IN+\", 2 \"IN-\"\n right 1 OUT\n top 8 VCC\n bottom 4 VEE";

#[test]
fn a_part_gets_the_model_its_value_names() {
    let l = lowered("import \"parts.lib\"\nD1 = diode 1N4148\nQ1 = npn 2n3904\nD2 = led red\nR1 = 1k\n");
    assert_eq!(model(&l, "D1"), is("D", "1N4148", "2=A 1=K"));
    assert_eq!(model(&l, "Q1"), is("NPN", "2N3904", "1=C 2=B 3=E"));
    assert_eq!((model(&l, "D2"), model(&l, "R1")), (None, None));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
}

#[test]
fn only_what_is_used_goes_into_the_simulation() {
    let l = lowered("import \"parts.lib\"\nD1 = diode 1N4148\n");
    assert!(l.models.contains("1N4148") && l.models.contains("CJO=0.7p"), "{}", l.models);
    assert!(!l.models.contains("unused") && !l.models.contains("2N3904"), "{}", l.models);
    // What a model is made of comes along; commands never do.
    let l = lowered(&format!("import \"parts.lib\"\n{AMP}\n model opamp\n}}\nU1 = amp\n"));
    assert!(l.models.contains("clamp D") && l.models.contains("gain=100k"), "{}", l.models);
    assert!(!l.models.contains("shell"));
}

#[test]
fn a_part_names_its_model_and_pins_are_matched_by_name() {
    let own = is("SUBCKT", "opamp", "3=in+ 2=in- 8=vcc 4=vee 1=out");
    for told in ["model opamp", "model \"parts.lib\" opamp", "model \"parts.lib\" opamp (3, 2, 8, 4, 1)", "model \"parts.lib\" opamp (\"IN+\", 2, VCC, VEE, OUT)"] {
        let import = if told.contains(".lib") { "" } else { "import \"parts.lib\"\n" };
        let l = lowered(&format!("{import}{AMP}\n {told}\n}}\nU1 = amp\n"));
        assert_eq!(model(&l, "U1"), own, "{told}");
    }
}

#[test]
fn a_model_with_the_parts_name_or_value_is_used_untold() {
    let part = AMP.replace("part amp", "part opamp");
    let l = lowered(&format!("import \"parts.lib\"\n{part}\n}}\nU1 = opamp\nU2 = opamp LM1\n"));
    assert_eq!(model(&l, "U1").unwrap().1, "opamp");
    assert_eq!(model(&l, "U2").unwrap().1, "opamp");
    let l = lowered(&format!("import \"parts.lib\"\n{AMP}\n}}\nU1 = amp opamp\nU2 = amp model=opamp\nU3 = amp\n"));
    assert_eq!(model(&l, "U1").unwrap().1, "opamp");
    assert_eq!(model(&l, "U2").unwrap().1, "opamp");
    assert_eq!(model(&l, "U3"), None);
}

#[test]
fn numbered_connections_and_transistors_find_their_pins() {
    let l = lowered("import \"parts.lib\"\npart numbers { pins 3 X, 2 Y, 1 Z }\nU1 = numbers\n\
                     part fet { pins 1 G, 2 D, 3 Source }\nM1 = fet FET\n");
    assert_eq!(model(&l, "U1"), is("SUBCKT", "numbers", "1=1 2=2 3=3"));
    assert_eq!(model(&l, "M1"), is("NMOS", "FET", "2=D 1=G 3=S"));
}

#[test]
fn what_does_not_fit_is_told_and_does_not_stop_the_views() {
    let warning = |code: &str, about: &[&str]| {
        let l = lowered(code);
        let found = l.warnings.iter().filter(|w| about.iter().all(|part| w.message.contains(part)));
        assert_eq!(found.count(), 1, "{about:?} in {:?}", l.warnings);
        assert_eq!(model(&l, "U1"), None);
    };
    warning("import \"parts.lib\"\npart odd { pins 1 A, 2 B, 3 C }\nU1 = odd\nU2 = odd\n", &["foo, bar, baz", "model odd ("]);
    warning("part x { pins 1 A, 2 B, 3 C\n model \"parts.lib\" odd (1, 2) }\nU1 = x\n", &["3 connections"]);
    warning("part x { pins 1 A, 2 B, 3 C\n model \"parts.lib\" odd (1, 2, 7) }\nU1 = x\n", &["no pin `7`"]);
    warning("part x { pins 1 A, 2 B, 3 C\n model \"parts.lib\" odt }\nU1 = x\n", &["no model `odt`", "`odd`"]);
    warning("part x { pins 1 A, 2 B, 3 C\n model \"parts.lib\" }\nU1 = x\n", &["say which", "opamp"]);
}

#[test]
fn a_file_without_models_or_that_is_missing_is_told() {
    let (project, _) = read(&[("main.ecl", "import \"a.lib\"\nR1 = 1k\n"), ("a.lib", "EESchema-LIBRARY\n")]);
    let l = lower(&project.document).unwrap();
    assert!(l.warnings.iter().any(|w| w.message.contains("no SPICE model")), "{:?}", l.warnings);
    let code = "part x { pins 1, 2\n model \"nope.lib\" }\n";
    let (project, root) = read(&[("main.ecl", code)]);
    let [problem] = project.diagnostics.as_slice() else { panic!("{:?}", project.diagnostics) };
    assert!(problem.message.contains("nope.lib"));
    assert_eq!(&code[problem.span.start..problem.span.end], "\"nope.lib\"");
    assert!(project.files.contains(&root.join("nope.lib")), "it is watched");
}

#[test]
fn a_file_that_needs_another_says_so() {
    let (project, _) = read(&[
        ("main.ecl", "import \"a.lib\"\nR1 = 1k\n"),
        ("a.lib", ".include \"base.lib\"\n.model D1 D(IS=1p)\n"),
    ]);
    let l = lower(&project.document).unwrap();
    assert!(l.warnings.iter().any(|w| w.message.contains("base.lib")), "{:?}", l.warnings);
}

#[test]
fn a_model_survives_being_written_as_code() {
    let l = lowered("import \"parts.lib\"\nD1 = diode X model=1N4148\nVCC -- D1 -- GND\n");
    let code = format!("import \"parts.lib\"\n{}", elec_doc::serialize(&l.schematic, &l.library));
    assert!(!code.contains("Sim."), "{code}");
    assert_eq!(model(&lowered(&code), "D1"), model(&l, "D1"), "{code}");
}

#[test]
fn a_module_brings_the_models_of_its_parts() {
    let chips = format!("import \"parts.lib\"\n{AMP}\n model opamp\n}}\ncircuit c {{\n input a\n D1 = diode 1N4148\n a -- D1 -- GND\n}}\n");
    let main = "import \"chips.ecl\" as chips\nU1 = chips.amp\nVCC = 5V\nX = chips.c { a = VCC }\nD1 = diode 1N4148\n";
    let (project, _) = read(&[("main.ecl", main), ("chips.ecl", &chips), ("parts.lib", LIBRARY)]);
    assert!(project.diagnostics.is_empty(), "{:?}", project.diagnostics);
    let l = lower(&project.document).unwrap();
    assert!(model(&l, "U1").is_some() && model(&l, "X_D1").is_some());
    assert_eq!(model(&l, "D1"), None, "the module's models are its own");
}

#[test]
fn a_circuit_of_a_module_can_use_the_sheets_models() {
    let chips = "circuit c {\n input a\n D1 = diode 1N4148\n a -- D1 -- GND\n}\n";
    let main = "import \"parts.lib\"\nimport \"chips.ecl\" as chips\nVCC = 5V\nX = chips.c { a = VCC }\n";
    let (project, _) = read(&[("main.ecl", main), ("chips.ecl", chips), ("parts.lib", LIBRARY)]);
    assert!(model(&lower(&project.document).unwrap(), "X_D1").is_some());
}
