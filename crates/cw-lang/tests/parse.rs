//! Integration tests: parse the full §3.1 sketch and verify the AST shape.

use cw_lang::ast::*;
use cw_lang::parse;

/// The full DSL sketch from tasks/rebuild-plan.md §3.1, adapted to the
/// grammar the parser implements. Exercises every top-level construct.
const FULL: &str = r#"
# divider.ecl — component instantiation + connections

project "divider" {
    simulate {
        analysis dc
        analysis tran { t0 = 0  t1 = 2m  steps = 1000 }
        analysis ac { dec 10 1 10meg }
    }
}

# power rails are first-class
VCC = rail("VCC", 5V)
GND = gnd()

R1  = res  "10k"  ref=R1  pkg=R_0402
R2  = res  "20k"  ref=R2  pkg=R_0402
D1  = led  "LED-0805"  ref=D1  vf=2.0V  if=10mA

# connections: chain notation, nets inferred
VCC -- R1.pin1
R1.pin2 -- R2.pin1 -- N1
R2.pin2 -- GND

# or explicit net declaration
net N1 { R1.pin2  R2.pin1 }

# sub-circuits
circuit divider_stage {
    input  in
    output out
    R1 = res "10k"
    R2 = res "20k"
    in  -- R1.pin1
    R1.pin2 -- R2.pin1 -- out
    R2.pin2 -- gnd()
}

U1 = divider_stage { in = VCC }

board "divider" {
    stackup 2 {
        layer F.Cu    { thickness = 35um  dielectric = prepreg }
        layer In1.Cu  { thickness = 18um }
        layer B.Cu    { thickness = 35um }
    }
    rules {
        trace_width  min = 150um  default = 250um
        clearance    min = 150um
    }
    place R1 at (10, 10) on F.Cu rot=0
}
"#;

#[test]
fn parse_full_sketch() {
    let (doc, diags, _lm) = parse(FULL);
    assert!(diags.is_empty(), "unexpected diagnostics: {diags:#?}");

    // Top-level items, in order.
    let items = &doc.items;
    assert!(matches!(&items[0], Item::Project(_)), "items[0] = Project");
    assert!(matches!(&items[1], Item::Assign(_)), "items[1] = Assign (VCC)");
    assert!(matches!(&items[2], Item::Assign(_)), "items[2] = Assign (GND)");
    assert!(matches!(&items[3], Item::Assign(_)), "items[3] = Assign (R1)");
    assert!(matches!(&items[4], Item::Assign(_)), "items[4] = Assign (R2)");
    assert!(matches!(&items[5], Item::Assign(_)), "items[5] = Assign (D1)");
    assert!(matches!(&items[6], Item::Connect(_)), "items[6] = Connect");
    assert!(matches!(&items[7], Item::Connect(_)), "items[7] = Connect");
    assert!(matches!(&items[8], Item::Connect(_)), "items[8] = Connect");
    assert!(matches!(&items[9], Item::NetDecl(_)), "items[9] = NetDecl");
    assert!(matches!(&items[10], Item::Circuit(_)), "items[10] = Circuit");
    assert!(matches!(&items[11], Item::Assign(_)), "items[11] = Assign (U1)");
    assert!(matches!(&items[12], Item::Board(_)), "items[12] = Board");

    // Project block: 3 analyses.
    if let Item::Project(p) = &items[0] {
        assert_eq!(p.name, "divider");
        let ProjectItem::Sim(sim) = &p.body[0];
        assert_eq!(sim.analyses.len(), 3);
        assert_eq!(sim.analyses[0].kind.name, "dc");
        assert_eq!(sim.analyses[1].kind.name, "tran");
        assert_eq!(sim.analyses[2].kind.name, "ac");
    } else {
        panic!("expected project");
    }

    // VCC = rail("VCC", 5V) → Call with 2 args.
    if let Item::Assign(a) = &items[1] {
        assert_eq!(a.name.name, "VCC");
        match &a.value {
            ValueExpr::Call { name, args, .. } => {
                assert_eq!(name.name, "rail");
                assert_eq!(args.len(), 2);
            }
            _ => panic!("expected Call for VCC"),
        }
    } else {
        panic!("expected assign");
    }

    // R1 = res "10k" ref=R1 pkg=R_0402 → Part with 2 props.
    if let Item::Assign(a) = &items[3] {
        assert_eq!(a.name.name, "R1");
        match &a.value {
            ValueExpr::Part { kind, value, props, .. } => {
                assert_eq!(kind.name, "res");
                assert_eq!(value.as_ref().unwrap().text, "10k");
                assert_eq!(props.len(), 2);
                assert_eq!(props[0].name.name, "ref");
                assert_eq!(props[1].name.name, "pkg");
            }
            _ => panic!("expected Part for R1"),
        }
    } else {
        panic!("expected assign");
    }

    // VCC -- R1.pin1 → 2-term chain.
    if let Item::Connect(c) = &items[6] {
        assert_eq!(c.chain.len(), 2);
        assert!(matches!(&c.chain[0], Term::Net(n) if n.name == "VCC"));
        assert!(matches!(&c.chain[1], Term::Pin { owner, pin, .. }
            if owner.name == "R1" && pin.name == "pin1"));
    } else {
        panic!("expected connect");
    }

    // R1.pin2 -- R2.pin1 -- N1 → 3-term chain.
    if let Item::Connect(c) = &items[7] {
        assert_eq!(c.chain.len(), 3);
    } else {
        panic!("expected connect");
    }

    // net N1 { R1.pin2 R2.pin1 } → 2 terms.
    if let Item::NetDecl(n) = &items[9] {
        assert_eq!(n.name.name, "N1");
        assert_eq!(n.terms.len(), 2);
    } else {
        panic!("expected net decl");
    }

    // circuit divider_stage { input in; output out; ... }
    if let Item::Circuit(c) = &items[10] {
        assert_eq!(c.name.name, "divider_stage");
        assert_eq!(c.pins.len(), 2);
        assert!(matches!(&c.pins[0].direction, PinDirection::Input));
        assert!(matches!(&c.pins[1].direction, PinDirection::Output));
        // body: R1 = res, R2 = res, in -- R1.pin1, R1.pin2 -- R2.pin1 -- out, R2.pin2 -- gnd()
        assert_eq!(c.body.len(), 5, "circuit body: {:?}", c.body);
    } else {
        panic!("expected circuit");
    }

    // U1 = divider_stage { in = VCC } → Instance.
    if let Item::Assign(a) = &items[11] {
        assert_eq!(a.name.name, "U1");
        match &a.value {
            ValueExpr::Instance { circuit, args, .. } => {
                assert_eq!(circuit.name, "divider_stage");
                assert_eq!(args.len(), 1);
            }
            _ => panic!("expected Instance for U1"),
        }
    } else {
        panic!("expected assign");
    }

    // board "divider" { stackup 2 {...} rules {...} place ... }
    if let Item::Board(b) = &items[12] {
        assert_eq!(b.name, "divider");
        // stackup with 3 layers
        let BoardItem::Stackup(st) = &b.items[0] else {
            panic!("expected stackup as first board item");
        };
        assert_eq!(st.layers.len(), 3);
        assert_eq!(st.layers[0].name, "F.Cu");
    } else {
        panic!("expected board");
    }
}

#[test]
fn parse_error_span_points_at_offending_token() {
    // `R2 = ` with no value → error mentioning "expected".
    let (_doc, diags, lm) = parse("R1 = res \"10k\"\nR2 = \n");
    assert!(!diags.is_empty(), "expected at least one diagnostic");
    let has_expected = diags.iter().any(|d| d.message.contains("expected"));
    assert!(has_expected, "diagnostics: {diags:#?}");
    // Every diagnostic span must be locatable.
    for d in &diags {
        let (line, col) = lm.line_col(d.span.start);
        assert!(line >= 1, "span {} not locatable", d.span.start);
        assert!(col >= 1);
    }
}

#[test]
fn parse_does_not_panic_on_garbage() {
    // Best-effort recovery: never panic, always return.
    let inputs = [
        "",
        "\n\n\n",
        "}",
        "board",
        "circuit {",
        "net {",
        "project",
        "R = ",
        "V -- ",
        "----",
        "res \"unterminated",
        "{}{}{}",
        "(((((",
    ];
    for src in inputs {
        let (doc, _diags, _lm) = parse(src);
        let _ = doc.items.len(); // must not panic
    }
}
/// Code that nobody writes, which must not end the program.
#[test]
fn a_hundred_thousand_brackets_are_told() {
    for open in ["(", "circuit a {\n", "A -- (", "R1 = ("] {
        let (_, problems, _) = cw_lang::parse(&open.repeat(100_000));
        assert!(problems.iter().any(|problem| problem.message.contains("too many brackets")), "{open}");
    }
}
