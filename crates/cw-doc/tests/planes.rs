//! `layers`, `plane`, `pair` and `match`: more than tracks from pad to pad.

use cw_doc::{Lowered, lower};
use cw_pcb::Layer;

fn lowered(board: &str) -> Lowered {
    with_r6_at(33.0, board)
}

fn with_r6_at(x: f64, board: &str) -> Lowered {
    // Two columns of three parts, with a, b and c from one to the other.
    let code = format!(
        "VCC = 5V\nR1, R2, R3, R4, R5, R6 = 1k\n\
         VCC -- R1 -- a -- R4 -- GND\nVCC -- R2 -- b -- R5 -- GND\nVCC -- R3 -- c -- R6 -- GND\n\
         board {{\nplace R1 at 10, 10 rotated 270\nplace R2 at 10, 13 rotated 270\n\
         place R3 at 10, 25 rotated 270\nplace R4 at 45, 10 rotated 270\n\
         place R5 at 45, 13 rotated 270\nplace R6 at {x}, 25 rotated 270\n{board}\n}}\n"
    );
    let (document, problems, _) = cw_lang::parse(&code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    lower(&document).unwrap()
}

fn length(lowered: &Lowered, net: &str) -> f64 {
    let board = lowered.board.as_ref().unwrap();
    let own = board.segments.iter().filter(|track| board.net_name(track.net) == net);
    own.map(|t| (t.start[0] - t.end[0]).hypot(t.start[1] - t.end[1])).sum()
}

fn told(lowered: &Lowered, what: &str) -> bool {
    lowered.warnings.iter().any(|warning| warning.message.contains(what))
}

#[test]
fn a_board_has_two_layers_unless_the_code_says_more() {
    assert_eq!(lowered("").board.unwrap().copper(), Layer::stack(2));
    assert_eq!(lowered("layers 4").board.unwrap().copper(), Layer::stack(4));
    assert_eq!(lowered("stackup 6 { }").board.unwrap().copper(), Layer::stack(6));
    let odd = lowered("layers 3");
    assert!(told(&odd, "even"), "{:?}", odd.warnings);
    assert_eq!(odd.board.unwrap().copper(), Layer::stack(4));
    assert!(told(&lowered("layers 40"), "32"));
}

#[test]
fn a_plane_is_inside_where_there_is_an_inside() {
    let plane = |board: &str| {
        let lowered = lowered(board);
        // On the top it leaves the inner layers empty, which is told.
        let others = lowered.warnings.iter().filter(|w| !w.message.contains("is enough"));
        assert_eq!(others.count(), 0, "{:?}", lowered.warnings);
        let board = lowered.board.unwrap();
        assert!(!board.zones[0].fill.is_empty());
        let gnd = board.zones[0].net;
        assert_eq!(board.net_name(gnd), "GND");
        let rats = cw_pcb::ratsnest(&board);
        assert!(rats.iter().all(|rat| rat.net != gnd), "without a `route` too");
        board.zones[0].layer
    };
    assert_eq!(plane("plane GND"), Layer::Bcu);
    assert_eq!(plane("layers 4\nplane GND"), Layer::Inner(1));
    assert_eq!(plane("plane GND on inner2\nlayers 4"), Layer::Inner(2));
    assert_eq!(plane("layers 4\nplane GND on In2.Cu"), Layer::Inner(2));
    assert_eq!(plane("layers 4\nplane GND on top"), Layer::Fcu);
}

#[test]
fn planes_that_cannot_be_are_told() {
    let two = lowered("plane GND on bottom\nplane VCC on bottom");
    assert!(told(&two, "`GND`"), "{:?}", two.warnings);
    assert_eq!(two.board.unwrap().zones.len(), 1);
    assert!(told(&lowered("plane GND on inner1"), "`layers 4`"));
    assert!(told(&lowered("plane GDN"), "GDN"));
    // Each on one of its own when nothing is said.
    let each = lowered("layers 4\nplane GND, VCC");
    assert!(each.warnings.is_empty(), "{:?}", each.warnings);
    let layers: Vec<Layer> = each.board.unwrap().zones.iter().map(|zone| zone.layer).collect();
    assert_eq!(layers, [Layer::Inner(1), Layer::Inner(2)]);
}

#[test]
fn a_pair_is_routed_as_one_and_evened_out() {
    let l = lowered("pair a, b 0.3mm gap 0.25mm\nroute all 0.2mm");
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let pair = &l.routing.plan.pairs[0];
    assert_eq!((pair.width, pair.gap), (0.3, 0.25));
    assert!((length(&l, "a") - length(&l, "b")).abs() < 0.15);
    assert!(cw_pcb::ratsnest(l.board.as_ref().unwrap()).is_empty());
    let plain = lowered("pair a, b");
    let pair = &plain.routing.plan.pairs[0];
    assert_eq!((pair.width, pair.gap), (0.2, 0.2), "from the rules");
}

#[test]
fn a_pair_that_does_not_stay_together_is_told() {
    let l = lowered("pair a, c 0.2mm");
    assert!(told(&l, "side by side"), "{:?}", l.warnings);
    assert!(told(&lowered("pair a, x"), "`x`"));
    assert!(told(&lowered("pair a, a"), "two"));
}

#[test]
fn matched_nets_get_equally_long() {
    let l = lowered("route all\nmatch b, c within 0.2mm");
    assert!(l.warnings.is_empty(), "{:?}", l.warnings);
    let (b, c) = (length(&l, "b"), length(&l, "c"));
    assert!((b - c).abs() <= 0.2 && b > 20.0, "{b} {c}");
    assert_eq!(lowered("match b, c").routing.plan.matches[0].within, 0.5);
    // They are routed without being told so again.
    assert!(length(&lowered("match b, c"), "c") > 0.0);
}

#[test]
fn a_length_there_is_no_room_for_is_told() {
    // The parts of c are side by side.
    let l = with_r6_at(12.2, "route all\nmatch b, c within 0.1mm");
    let short = l.warnings.iter().find(|w| w.message.contains("shorter"));
    assert!(short.is_some_and(|w| w.message.contains("`c`")), "{:?}", l.warnings);
}

#[test]
fn layers_that_nothing_is_on_are_told() {
    let all = "route all 0.25mm";
    assert!(told(&lowered(&format!("layers 4\n{all}")), "`layers 2` is enough"));
    assert!(told(&lowered(&format!("layers 6\nplane GND\n{all}")), "`inner3` and `inner4`"));
    assert!(!told(&lowered(&format!("layers 4\nplane GND\n{all}")), "enough"));
    assert!(!told(&lowered(&format!("layers 2\n{all}")), "enough"));
}

#[test]
fn a_board_can_have_as_many_layers_as_it_needs() {
    let layers = |board: &str| {
        let lowered = lowered(&format!("layers auto\n{board}"));
        assert!(lowered.warnings.is_empty(), "{:?}", lowered.warnings);
        let zones = lowered.routing.plan.wider.as_ref().map(|wider| wider.zones.clone());
        (lowered.board.unwrap().copper().len(), zones.map(|zones| zones.iter().map(|z| z.layer).collect::<Vec<_>>()))
    };
    // With more, the plane would be inside.
    assert_eq!(layers("plane GND\nroute all 0.25mm"), (2, Some(vec![Layer::Inner(1)])));
    assert_eq!(layers("plane GND on inner1\nroute all 0.25mm"), (4, None));
}
