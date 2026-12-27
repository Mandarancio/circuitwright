//! `route` and `rules`: what the code says about the board's copper.

use elec_doc::{Lowered, lower, lower_unrouted};

fn code(board: &str) -> elec_lang::Document {
    let code = format!(
        "VCC = 5V\nR1, R2, R3 = 1k\nVCC -- R1 -- a -- R2 -- b -- R3 -- GND\nboard {{\n{board}\n}}\n"
    );
    let (document, problems, _) = elec_lang::parse(&code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    document
}

fn lowered(board: &str) -> Lowered {
    lower(&code(board)).unwrap()
}

const PLACES: &str = "place R1 at 10, 10\nplace R2 at 20, 10\nplace R3 at 30, 10\n";

#[test]
fn rules_are_what_the_router_keeps_to() {
    let l = lowered(&format!(
        "rules {{\n clearance 0.4mm\n track_width 0.35mm\n via 1mm 0.5mm\n}}\n{PLACES}route all\n"
    ));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let rules = &l.routing.plan.rules;
    assert_eq!((rules.clearance, rules.via_size, rules.via_drill), (0.4, 1.0, 0.5));
    let board = l.board.unwrap();
    assert!(!board.segments.is_empty() && board.segments.iter().all(|s| s.width == 0.35));
    assert!(elec_pcb::ratsnest(&board).is_empty());
}

#[test]
fn the_older_form_of_rules_counts_too() {
    let l = lowered(&format!(
        "rules {{\n trace_width min = 150um default = 250um\n clearance min = 150um\n}}\n{PLACES}"
    ));
    assert!((l.routing.plan.rules.clearance - 0.15).abs() < 1e-9);
    assert!((l.routing.plan.rules.least_width - 0.15).abs() < 1e-9);
}

#[test]
fn a_rule_there_is_not_or_that_makes_no_sense_is_told() {
    let told = |rule: &str| lowered(&format!("rules {{ {rule} }}\n{PLACES}")).warnings;
    assert!(told("clearence 0.2mm")[0].message.contains("clearance"));
    assert!(told("clearance 0mm")[0].message.contains("clearance"));
    assert!(told("via 0.3mm 0.6mm")[0].message.contains("drill"));
}

#[test]
fn routes_are_of_the_whole_board_wherever_they_stand() {
    // The first width a net is given holds, and a part placed later counts.
    let l = lowered("route a 0.5mm\nroute all 0.25mm\nplace R1 at 10, 10\nplace R2 at 20, 10\n");
    let board = l.board.unwrap();
    let net = board.nets.iter().find(|net| net.name == "a").unwrap().index;
    assert!(board.segments.iter().any(|s| s.net == net && s.width == 0.5));
    assert!(elec_pcb::ratsnest(&board).is_empty());
}

#[test]
fn a_connection_without_a_way_is_a_warning() {
    // R2 lies on R1: no copper can be clear of the other nets.
    let l = lowered("place R1 at 10, 10\nplace R2 at 10, 10\nplace R3 at 30, 10\nroute all 0.25mm\n");
    let warning = l.warnings.iter().find(|w| w.message.contains("no way")).expect("told");
    assert!(warning.message.contains("connection"), "{warning:?}");
}

#[test]
fn routing_can_be_left_for_later() {
    let document = code(&format!("{PLACES}route all 0.25mm\n"));
    let now = lower(&document).unwrap();
    let mut later = lower_unrouted(&document).unwrap();
    assert!(later.board.as_ref().unwrap().segments.is_empty());
    later.route();
    let tracks = |l: &Lowered| l.board.as_ref().unwrap().segments.clone();
    assert_eq!(tracks(&later), tracks(&now));
}
