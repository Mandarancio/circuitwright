//! Routing only what has changed.

use std::sync::atomic::AtomicBool;

use cw_pcb::{
    Board, Footprint, Layer, Memory, Net, Order, Pad, PadShape, Plan, Routed, Zone, least_gap,
    ratsnest, reroute, route,
};

const NETS: usize = 8;

/// Two rows of parts with a net from each of the one to one of the other.
fn board() -> Board {
    let part = |name: String, at: [f64; 2], net: usize| Footprint {
        reference: name,
        at,
        pads: vec![Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
            number: "1".into(),
            smd: true,
            shape: PadShape::Rect,
            at: [0.0; 2],
            rotation: 0.0,
            size: [1.0, 0.8],
            layers: vec![Layer::Fcu],
            drill: None,
            net,
            footprint: String::new(),
        }],
        ..Footprint::default()
    };
    let row = |x: f64, letter: char| {
        (1..=NETS).map(move |net| part(format!("{letter}{net}"), [x, net as f64 * 2.0], net))
    };
    Board {
        nets: (0..=NETS).map(|index| Net { index, name: format!("n{index}") }).collect(),
        footprints: row(0.0, 'A').chain(row(20.0, 'B')).collect(),
        thickness: 1.6,
        ..Board::default()
    }
}

fn plan() -> Plan {
    Plan { orders: (1..=NETS).map(|net| Order::new(net, 0.25)).collect(), ..Plan::default() }
}

fn never() -> AtomicBool {
    AtomicBool::new(false)
}

fn sound(board: &Board, routed: &Routed) {
    let mut done = board.clone();
    routed.apply(&mut done);
    assert!(routed.unrouted.is_empty(), "{:?}", routed.unrouted);
    assert!(ratsnest(&done).is_empty());
    assert!(least_gap(&done).unwrap() >= 0.2 - 1e-6);
}

fn tracks(routed: &Routed, net: usize) -> Vec<([f64; 2], [f64; 2])> {
    routed.segments.iter().filter(|t| t.net == net).map(|t| (t.start, t.end)).collect()
}

#[test]
fn the_same_board_gets_the_same_copper_whatever_its_nets_are_called() {
    let (board, plan) = (board(), plan());
    let first = route(&board, &plan, &never()).unwrap();
    let memory = Memory::of(&board, &plan, &first);
    // Numbered the other way around.
    let other = |net: usize| if net == 0 { 0 } else { NETS + 1 - net };
    let mut again = board.clone();
    again.nets.iter_mut().for_each(|net| net.name = format!("x{}", net.index));
    again.footprints.iter_mut().flat_map(|part| &mut part.pads).for_each(|pad| pad.net = other(pad.net));
    // It does not even look at the stop: nothing is searched.
    let second = reroute(&again, &plan, &memory, &AtomicBool::new(true)).unwrap();
    sound(&again, &second);
    for net in 1..=NETS {
        assert_eq!(tracks(&second, other(net)), tracks(&first, net));
    }
}

#[test]
fn only_a_net_whose_part_moved_is_routed_again() {
    let (mut board, plan) = (board(), plan());
    let first = route(&board, &plan, &never()).unwrap();
    let memory = Memory::of(&board, &plan, &first);
    board.footprints[NETS - 1].at = [0.0, 20.0];
    let second = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &second);
    (1..NETS).for_each(|net| assert_eq!(tracks(&second, net), tracks(&first, net)));
    assert_ne!(tracks(&second, NETS), tracks(&first, NETS));
}

#[test]
fn what_is_in_the_way_of_a_part_makes_room() {
    let (mut board, plan) = (board(), plan());
    let first = route(&board, &plan, &never()).unwrap();
    let memory = Memory::of(&board, &plan, &first);
    // A hole on the track of the third net.
    board.footprints.push(cw_pcb::format::hole("H1", "h", [10.0, 6.0], 1.0));
    let second = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &second);
    assert_ne!(tracks(&second, 3), tracks(&first, 3));
    assert_eq!(tracks(&second, 1), tracks(&first, 1));
}

#[test]
fn other_rules_and_widths_are_followed() {
    let (board, mut plan) = (board(), plan());
    let first = route(&board, &plan, &never()).unwrap();
    let memory = Memory::of(&board, &plan, &first);
    plan.orders[4].width = 0.5;
    let wide = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &wide);
    assert!(wide.segments.iter().any(|track| track.net == 5 && track.width == 0.5));
    plan.rules.clearance = 0.4;
    let apart = reroute(&board, &plan, &memory, &never()).unwrap();
    let mut done = board.clone();
    apart.apply(&mut done);
    assert!(least_gap(&done).unwrap() >= 0.4 - 1e-6);
}

#[test]
fn the_vias_to_a_plane_are_kept_and_no_others_are_made() {
    let (mut board, plan) = (board(), plan());
    board.layers = Layer::stack(4);
    // One net on eight pads, down to a plane inside.
    let own = |board: &mut Board, net: usize| {
        board.footprints.iter_mut().flat_map(|part| &mut part.pads).filter(|p| p.net > 4).for_each(|p| p.net = net);
    };
    own(&mut board, 5);
    board.zones.push(Zone {
        net: 5,
        layer: Layer::Inner(1),
        polygon: vec![[-3.0, -3.0], [23.0, -3.0], [23.0, 25.0], [-3.0, 25.0]],
        min_thickness: 0.2,
        clearance: 0.2,
        ..Zone::default()
    });
    let first = route(&board, &plan, &never()).unwrap();
    sound(&board, &first);
    let vias = |routed: &Routed| routed.vias.iter().filter(|via| via.net == 5).count();
    assert!(vias(&first) > 0);
    let memory = Memory::of(&board, &plan, &first);
    let again = reroute(&board, &plan, &memory, &never()).unwrap();
    assert_eq!(again.fills, first.fills);
    board.footprints[0].at[1] -= 1.0;
    let second = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &second);
    assert_eq!(vias(&second), vias(&first));
}

#[test]
fn a_track_laid_by_hand_is_routed_around_again() {
    let (mut board, plan) = (board(), plan());
    let first = route(&board, &plan, &never()).unwrap();
    let memory = Memory::of(&board, &plan, &first);
    // The first net's track is in the way of the third and the fourth.
    let track = |from, to| cw_pcb::Segment { start: from, end: to, width: 0.25, layer: Layer::Fcu, net: 1 };
    board.segments = vec![track([0.0, 2.0], [8.0, 2.0]), track([8.0, 2.0], [8.0, 9.0])];
    let second = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &second);
    assert_ne!(tracks(&second, 3), tracks(&first, 3));
    assert_eq!(tracks(&second, 7), tracks(&first, 7));
    // Without it all is as it was.
    let memory = Memory::of(&board, &plan, &second);
    board.segments.clear();
    let third = reroute(&board, &plan, &memory, &never()).unwrap();
    sound(&board, &third);
}

#[test]
fn a_board_that_took_more_layers_has_them_again() {
    let (mut board, mut plan) = (board(), plan());
    plan.wider = Some(cw_pcb::Wider { layers: Layer::stack(4), zones: Vec::new() });
    // Made up: that it took them.
    let mut first = route(&board, &plan, &never()).unwrap();
    assert!(first.wider.is_none());
    first.wider = plan.wider.clone();
    let memory = Memory::of(&board, &plan, &first);
    let again = reroute(&board, &plan, &memory, &AtomicBool::new(true)).unwrap();
    assert_eq!(again, first);
    // Once something changes, two may do.
    board.footprints[0].at = [0.0, 0.0];
    assert!(reroute(&board, &plan, &memory, &never()).unwrap().wider.is_none());
}
