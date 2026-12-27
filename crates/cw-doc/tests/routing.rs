//! `route` and `rules`: what the code says about the board's copper.

use cw_doc::{Lowered, lower, lower_unrouted};

fn code(board: &str) -> cw_lang::Document {
    let code = format!(
        "VCC = 5V\nR1, R2, R3 = 1k\nVCC -- R1 -- a -- R2 -- b -- R3 -- GND\nboard {{\n{board}\n}}\n"
    );
    let (document, problems, _) = cw_lang::parse(&code);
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
    assert!(cw_pcb::ratsnest(&board).is_empty());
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
    assert!(cw_pcb::ratsnest(&board).is_empty());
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

fn net(board: &cw_pcb::Board, name: &str) -> usize {
    board.nets.iter().find(|net| net.name == name).unwrap().index
}

/// The tracks of a net, as widths.
fn widths(l: &Lowered, name: &str) -> Vec<f64> {
    let board = l.board.as_ref().unwrap();
    let own = board.segments.iter().filter(|track| track.net == net(board, name));
    own.map(|track| track.width).collect()
}

fn told(l: &Lowered) -> Vec<&str> {
    l.warnings.iter().map(|warning| warning.message.as_str()).collect()
}

#[test]
fn a_track_goes_where_the_code_says() {
    let l = lowered(&format!(
        "{PLACES}track R1.2 to 14, 4 on bottom to 16, 4 on top to R2.1 width 0.4mm\nroute all 0.25mm\n"
    ));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let board = l.board.as_ref().unwrap();
    let a = net(board, "a");
    let pin = |part: &str, number: &str| {
        let part = board.footprint_by_reference(part).unwrap();
        part.pad_centre(part.pads.iter().find(|pad| pad.number == number).unwrap())
    };
    let tracks: Vec<_> = board.segments.iter().filter(|track| track.net == a).collect();
    // The router has nothing to add to it.
    assert_eq!(tracks.len(), 3, "{tracks:?}");
    assert!(tracks.iter().all(|track| track.width == 0.4));
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]) < 1e-5;
    assert!(near(tracks[0].start, pin("R1", "2")) && near(tracks[2].end, pin("R2", "1")));
    assert_eq!((tracks[1].start, tracks[1].end), ([14.0, 4.0], [16.0, 4.0]));
    assert_eq!(tracks[1].layer, cw_pcb::Layer::Bcu);
    let vias: Vec<_> = board.vias.iter().filter(|via| via.net == a).map(|via| via.at).collect();
    assert_eq!(vias, [[14.0, 4.0], [16.0, 4.0]]);
    assert!(cw_pcb::ratsnest(board).is_empty());
}

#[test]
fn a_track_is_as_wide_as_the_route_of_its_net() {
    let l = lowered(&format!("{PLACES}track a R1.2 to 14, 6\nroute a 0.5mm\ntrack R2.2 to 24, 6\n"));
    assert!(widths(&l, "a").contains(&0.5));
    assert_eq!(widths(&l, "b"), [0.2]);
    // The other part of `a` is found from there; `b` has no route.
    let board = l.board.as_ref().unwrap();
    let rats = cw_pcb::ratsnest(board);
    assert!(rats.iter().all(|rat| rat.net != net(board, "a")));
    assert!(rats.iter().any(|rat| rat.net == net(board, "b")));
}

#[test]
fn a_via_can_be_laid_alone() {
    let l = lowered(&format!("{PLACES}plane GND\nvia GND at 15, 5\n"));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let board = l.board.as_ref().unwrap();
    assert!(board.vias.iter().any(|via| via.at == [15.0, 5.0] && via.net == net(board, "GND")));
}

#[test]
fn what_is_wrong_with_a_track_is_told() {
    let of = |track: &str| lowered(&format!("{PLACES}{track}\n"));
    let says = |track: &str, what: &str| {
        let l = of(track);
        assert!(told(&l).iter().any(|told| told.contains(what)), "{track}: {:?}", told(&l));
        l.board.unwrap().segments.len()
    };
    // Left out, for it would be a short or is nowhere.
    assert_eq!(says("track R1.2 to R2.2", "not on `a`"), 0);
    assert_eq!(says("track a R1.2 to 12, 5 on inner1", "no layer `inner1`"), 0);
    assert_eq!(says("track R1.9 to 12, 5", "`R1.9` is no pin"), 0);
    assert_eq!(says("track a 12, 5 to b", "`b` is no pin"), 0);
    assert_eq!(says("track nothing 12, 5 to 14, 5", "nothing"), 0);
    // There, for the code says so.
    assert_eq!(says("track a 12, 5 to R3.1", "not on `a`"), 0);
    assert_eq!(says("track a 5, 10 to 35, 10", "this copper is on"), 1);
    assert_eq!(says("track a 12, 5 to 14, 5\ntrack b 12, 5.3 to 14, 5.3", "0.10 mm from the copper of"), 2);
    assert_eq!(says("size 40, 20\ntrack a 1, 0.2 to 14, 0.2", "the edge of the board"), 1);
    assert_eq!(says("track a 12, 5 on bottom to R1.2", "add `on top`"), 1);
    let (_, problems, _) = cw_lang::parse("board {\n track 1, 2 to 3, 4\n}\n");
    assert!(problems[0].message.contains("which net"), "{problems:?}");
}

#[test]
fn widths_are_by_part_by_pin_and_by_task() {
    let of = |routes: &str| {
        let l = lowered(&format!("{PLACES}{routes}\nroute all 0.25mm\n"));
        assert!(l.warnings.is_empty(), "{:?}", l.warnings);
        let orders = &l.routing.plan.orders;
        let board = l.board.as_ref().unwrap();
        ["VCC", "a", "b", "GND"].map(|name| {
            orders.iter().find(|order| order.net == net(board, name)).unwrap().width
        })
    };
    assert_eq!(of("route R1 0.5mm"), [0.5, 0.5, 0.25, 0.25]);
    assert_eq!(of("route R2.2 0.5mm"), [0.25, 0.25, 0.5, 0.25]);
    assert_eq!(of("route power 0.5mm"), [0.5, 0.25, 0.25, 0.5]);
}

#[test]
fn a_width_at_a_part_is_for_its_surroundings() {
    let l = lowered(&format!("{PLACES}route all 0.5mm at R2\nroute all 0.25mm\n"));
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    // Both nets of R2 have both widths, the others only the usual.
    for name in ["a", "b"] {
        let widths = widths(&l, name);
        assert!(widths.contains(&0.5) && widths.contains(&0.25), "{name}: {widths:?}");
    }
    assert_eq!(l.routing.plan.near.len(), 2);
    // They are routed without another `route` too, and a part has to be one.
    let l = lowered(&format!("{PLACES}route a 0.5mm at R2\n"));
    let a = net(l.board.as_ref().unwrap(), "a");
    assert!(l.routing.plan.orders.iter().any(|order| order.net == a && order.width == 0.2));
    assert!(told(&lowered(&format!("{PLACES}route a 0.5mm at R9\n")))[0].contains("R9"));
}
