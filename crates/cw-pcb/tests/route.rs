//! The autorouter: what it joins, and that its copper keeps the rules. The
//! gaps are measured on the finished board, not taken from the router.

use std::sync::atomic::AtomicBool;

use cw_pcb::{Keepout, 
    Board, Footprint, Layer, Match, Net, Order, Pad, PadShape, Pair, Plan, Routed, Rules, Segment,
    Zone, autoroute, ratsnest,
};

fn pad(number: usize, at: [f64; 2], size: [f64; 2], net: usize, drill: Option<f64>) -> Pad {
    let layers = if drill.is_some() { vec![Layer::Fcu, Layer::Bcu] } else { vec![Layer::Fcu] };
    Pad {
        slot: None,
        round: None,
        own: Vec::new(),
        finish: None,
        number: number.to_string(),
        smd: drill.is_none(),
        shape: if drill.is_some() { PadShape::Round } else { PadShape::Rect },
        at,
        rotation: 0.0,
        size,
        layers,
        drill,
        net,
        footprint: String::new(),
    }
}

fn part(name: &str, at: [f64; 2], pads: Vec<Pad>) -> Footprint {
    Footprint {
        windows: Vec::new(),
        library_id: String::new(),
        reference: name.into(),
        uuid: name.into(),
        at,
        rotation: 0.0,
        layer: Layer::Fcu,
        pads,
        models: Vec::new(),
        keepouts: Vec::new(),
    }
}

fn board(footprints: Vec<Footprint>) -> Board {
    let last = footprints.iter().flat_map(|f| &f.pads).map(|pad| pad.net).max().unwrap_or(0);
    let nets = (0..=last).map(|index| Net { index, name: format!("n{index}") }).collect();
    Board { nets, footprints, thickness: 1.6, ..Board::default() }
}

fn all(board: &Board, width: f64) -> Vec<Order> {
    (1..board.nets.len()).map(|net| Order::new(net, width)).collect()
}

/// Routes everything and checks what holds for every result.
fn routed(board: Board, orders: &[Order], rules: &Rules) -> Board {
    planned(board, &Plan { orders: orders.to_vec(), rules: rules.clone(), ..Plan::default() }).0
}

fn planned(mut board: Board, plan: &Plan) -> (Board, Routed) {
    let route = || cw_pcb::route(&board, plan, &AtomicBool::new(false)).unwrap();
    let done = route();
    assert_eq!(done, route(), "the same again");
    done.apply(&mut board);
    let least = plan.pairs.iter().map(|pair| pair.gap).fold(plan.rules.clearance, f64::min);
    let gap = cw_pcb::drc::least_gap(&board).unwrap_or(f64::INFINITY);
    assert!(gap >= least - 1e-4, "a gap of {gap}");
    // Only the two of a pair may be nearer than the clearance.
    for pair in &plan.pairs {
        let mut one = board.clone();
        one.segments.retain(|track| track.net != pair.nets[1]);
        one.vias.retain(|via| via.net != pair.nets[1]);
        let gap = cw_pcb::drc::least_gap(&one).unwrap_or(f64::INFINITY);
        assert!(plan.pairs.len() > 1 || gap >= plan.rules.clearance - 1e-4, "{gap} to others");
    }
    for check in cw_pcb::run_drc(&board, 0.1, 0.1) {
        assert!(check.clean(), "{:?}", check.violations);
    }
    for (i, a) in board.vias.iter().enumerate() {
        for b in &board.vias[i + 1..] {
            let apart = (a.at[0] - b.at[0]).hypot(a.at[1] - b.at[1]);
            assert!(apart - (a.drill + b.drill) / 2.0 >= 0.25 - 1e-4, "holes {apart} apart");
        }
    }
    let missing: usize = done.unrouted.iter().map(|(_, count)| count).sum();
    assert_eq!(missing, ratsnest(&board).len(), "it says what is missing");
    (board, done)
}

/// Nets from a column on the left to one on the right, there in `order`.
fn columns(order: &[usize]) -> Board {
    let column = |name: &str, x: f64, nets: Vec<usize>| {
        let place = |(i, net)| pad(i, [0.0, i as f64 * 1.27], [1.5, 0.6], net, None);
        part(name, [x, 0.0], nets.into_iter().enumerate().map(place).collect())
    };
    board(vec![column("J1", 0.0, (1..=order.len()).collect()), column("J2", 20.0, order.to_vec())])
}

fn length(board: &Board, which: impl Fn(&cw_pcb::Segment) -> bool) -> f64 {
    let tracks = board.segments.iter().filter(|track| which(track));
    tracks.map(|s| (s.start[0] - s.end[0]).hypot(s.start[1] - s.end[1])).sum()
}

#[test]
fn a_straight_connection_is_one_straight_track() {
    let board = routed(columns(&[1]), &[Order::new(1, 0.25)], &Rules::default());
    assert!(ratsnest(&board).is_empty());
    let length = length(&board, |_| true);
    assert!((length - 20.0).abs() < 0.2, "{length}");
    assert!(board.segments.len() <= 3 && board.vias.is_empty(), "{:?}", board.segments);
}

#[test]
fn a_bus_that_turns_around_is_routed_over_both_sides() {
    let start = columns(&[8, 7, 6, 5, 4, 3, 2, 1]);
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
    assert!(!board.vias.is_empty());
}

#[test]
fn nets_share_a_narrow_gap() {
    // Three nets through a gap in a wall that has room for just these.
    let wall = |name: &str, y: f64| {
        let pads = (0..12).map(|i| pad(i, [0.0, i as f64], [1.8, 1.8], 0, Some(0.9)));
        part(name, [10.0, y], pads.collect())
    };
    let ends = |name: &str, x: f64| {
        let place = |(i, net)| pad(i, [0.0, i as f64 * 1.5], [1.0, 0.6], net, None);
        part(name, [x, 0.0], [3, 1, 2].into_iter().enumerate().map(place).collect())
    };
    let walls = [wall("W1", -11.9), wall("W2", 2.6)];
    let start = board(walls.into_iter().chain([ends("J1", 0.0), ends("J2", 20.0)]).collect());
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
}

#[test]
fn a_wide_track_narrows_to_enter_a_small_pad() {
    // A chip with pins 0.5 mm apart, and a supply of 1 mm.
    let pin = |i: usize| {
        let net = if i == 2 { 1 } else { i + 2 };
        pad(i, [i as f64 * 0.5, 0.0], [0.28, 1.2], net, None)
    };
    let start = board(vec![
        part("U1", [0.0, 0.0], (0..5).map(pin).collect()),
        part("J1", [1.0, -10.0], vec![pad(1, [0.0, 0.0], [2.0, 2.0], 1, Some(1.0))]),
    ]);
    let board = routed(start, &[Order::new(1, 1.0)], &Rules::default());
    assert!(ratsnest(&board).is_empty());
    let (wide, narrow) = (length(&board, |s| s.width > 0.99), length(&board, |s| s.width < 0.99));
    assert!(wide > 6.0 && narrow < 4.0, "{wide} {narrow}");
}

#[test]
fn parts_on_both_sides_are_joined_by_a_via() {
    let mut under = part("R2", [8.0, 0.0], vec![pad(1, [0.0, 0.0], [1.0, 1.0], 1, None)]);
    under.layer = Layer::Bcu;
    under.pads[0].layers = vec![Layer::Bcu];
    let over = part("R1", [0.0, 0.0], vec![pad(1, [0.0, 0.0], [1.0, 1.0], 1, None)]);
    let order = [Order::new(1, 0.25)];
    let board = routed(board(vec![over, under]), &order, &Rules::default());
    assert!(ratsnest(&board).is_empty());
    assert_eq!(board.vias.len(), 1);
}

#[test]
fn what_cannot_be_reached_is_told_and_the_rest_is_routed() {
    // A pad of net 1 is shut in by a ring of holes.
    let ring = (0..16).map(|i| {
        let angle = i as f64 * std::f64::consts::TAU / 16.0;
        pad(i, [3.0 * angle.cos(), 3.0 * angle.sin()], [1.1, 1.1], 0, Some(0.6))
    });
    let two = |net, x, y| part("P", [x, y], vec![pad(1, [0.0, 0.0], [1.0, 1.0], net, None)]);
    let start = board(vec![
        part("W", [0.0, 0.0], ring.collect()),
        two(1, 0.0, 0.0),
        two(1, 10.0, 0.0),
        two(1, 10.0, 5.0),
        two(2, 8.0, -5.0),
        two(2, 8.0, 5.0),
    ]);
    let done = autoroute(&start, &all(&start, 0.25), &Rules::default());
    assert_eq!(done.unrouted, [(1, 1)]);
    routed(start.clone(), &all(&start, 0.25), &Rules::default());
}

#[test]
fn copper_that_is_there_already_is_kept_clear_of_and_used() {
    let mut start = columns(&[1, 3, 2]);
    let (from, to) = ([0.0, 0.0], [20.0, 0.0]);
    let track = cw_pcb::Segment { start: from, end: to, width: 0.25, layer: Layer::Fcu, net: 1 };
    start.segments.push(track);
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty());
    assert!(board.segments[1..].iter().all(|segment| segment.net != 1));
}

#[test]
fn the_rules_are_followed() {
    let rules = Rules { clearance: 0.5, via_size: 1.2, via_drill: 0.6, ..Rules::default() };
    let start = columns(&[2, 1]);
    let board = routed(start.clone(), &all(&start, 0.3), &rules);
    assert!(ratsnest(&board).is_empty());
    assert!(board.vias.iter().all(|via| (via.size, via.drill) == (1.2, 0.6)));
}

/// Scattered parts of two to eight pads, some turned, on random nets.
fn scattered(seed: u64, parts: usize) -> Board {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    let across = (parts as f64).sqrt().ceil() as usize;
    let mut footprints = Vec::new();
    for i in 0..parts {
        let at = [(i % across) as f64 * 11.0, (i / across) as f64 * 9.0];
        let holes = random(3) == 0;
        let rows = [1, 1, 2, 4][random(4)];
        let turn = [0.0, 90.0, 180.0, 45.0][random(4)];
        let mut pads = Vec::new();
        for row in 0..rows {
            for side in 0..2 {
                let at = [side as f64 * 5.0 - 2.5, row as f64 * 1.27 - rows as f64 * 0.6];
                let size = if holes { [0.95, 0.95] } else { [1.4, 0.65] };
                let drill = holes.then_some(0.5);
                let mut pad = pad(pads.len() + 1, at, size, 1 + random(parts + 2), drill);
                pad.rotation = turn;
                pads.push(pad);
            }
        }
        let mut one = part(&format!("X{i}"), at, pads);
        one.rotation = turn;
        footprints.push(one);
    }
    board(footprints)
}

#[test]
fn scattered_parts_are_all_joined() {
    std::thread::scope(|scope| {
        for seed in 1..=8 {
            scope.spawn(move || {
                let start = scattered(seed, 16);
                let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
                assert!(ratsnest(&board).is_empty(), "seed {seed}: {:?}", ratsnest(&board));
            });
        }
    });
}

/// A plane over the whole board.
fn plane(board: &mut Board, net: usize, layer: Layer) {
    let [[left, top], [right, bottom]] = cw_pcb::extent(board).unwrap();
    board.zones.push(Zone {
        net,
        layer,
        polygon: vec![[left, top], [right, top], [right, bottom], [left, bottom]],
        min_thickness: 0.2,
        clearance: 0.2,
        priority: 0,
        fill: Vec::new(),
    });
}

#[test]
fn four_layers_join_what_two_cannot() {
    // At both ends of a wall of holes there is room for three tracks on
    // each layer: on two layers that is twelve, for sixteen nets.
    let holes = (0..16).map(|i| pad(i, [0.0, i as f64], [1.8, 1.8], 0, Some(0.9)));
    let wall = part("W1", [10.0, -7.5], holes.collect());
    let ends = |name: &str, x: f64| {
        let place = |i: usize| pad(i, [0.0, i as f64 - 7.5], [1.0, 0.5], i + 1, None);
        part(name, [x, 0.0], (0..16).map(place).collect())
    };
    let mut start = board(vec![wall, ends("J1", 0.0), ends("J2", 20.0)]);
    assert!(!autoroute(&start, &all(&start, 0.25), &Rules::default()).unrouted.is_empty());
    start.layers = Layer::stack(4);
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
    assert!(board.segments.iter().any(|track| matches!(track.layer, Layer::Inner(_))));
}

#[test]
fn six_layers_join_what_four_cannot() {
    // So wide that two tracks at most pass each end of the wall on a layer.
    let holes = (0..16).map(|i| pad(i, [0.0, i as f64], [1.8, 1.8], 0, Some(0.9)));
    let wall = part("W1", [10.0, -7.5], holes.collect());
    let ends = |name: &str, x: f64| {
        let place = |i: usize| pad(i, [0.0, i as f64 * 1.3 - 7.0], [1.0, 0.5], i + 1, None);
        part(name, [x, 0.0], (0..10).map(place).collect())
    };
    let mut start = board(vec![wall, ends("J1", 0.0), ends("J2", 20.0)]);
    start.layers = Layer::stack(4);
    assert!(!autoroute(&start, &all(&start, 0.9), &Rules::default()).unrouted.is_empty());
    start.layers = Layer::stack(6);
    let board = routed(start.clone(), &all(&start, 0.9), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
    assert!(board.segments.iter().any(|track| matches!(track.layer, Layer::Inner(3 | 4))));
}

#[test]
fn pads_go_down_to_an_inner_plane_that_nothing_cuts() {
    let mut start = scattered(3, 16);
    start.layers = Layer::stack(4);
    let pads = |net: usize| start.pads().filter(|(_, pad)| pad.net == net).count();
    let mut most: Vec<usize> = (1..start.nets.len()).collect();
    most.sort_by_key(|net| std::cmp::Reverse(pads(*net)));
    assert!(pads(most[1]) > 3);
    plane(&mut start, most[0], Layer::Inner(1));
    plane(&mut start, most[1], Layer::Inner(2));
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
    assert!(board.segments.iter().all(|track| !matches!(track.layer, Layer::Inner(_))));
    assert!(board.zones.iter().all(|zone| zone.fill.len() == 1));
    // Down right next to the pad.
    let size = |t: &Segment| (t.start[0] - t.end[0]).hypot(t.start[1] - t.end[1]);
    assert!(board.segments.iter().filter(|track| track.net == most[0]).all(|track| size(track) < 6.0));
}

#[test]
fn a_plane_on_a_board_of_two_layers_is_whole_around_the_tracks() {
    std::thread::scope(|scope| {
        for seed in 1..=6 {
            scope.spawn(move || {
                let mut start = scattered(seed, 16);
                plane(&mut start, 1, Layer::Bcu);
                let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
                assert!(ratsnest(&board).is_empty(), "seed {seed}: {:?}", ratsnest(&board));
            });
        }
    });
}

/// The run of [`planned`] checks that nothing is in the area.
#[test]
fn an_area_without_copper_stays_free_of_it() {
    std::thread::scope(|scope| {
        for seed in 1..=6 {
            scope.spawn(move || {
                let mut start = scattered(seed, 16);
                plane(&mut start, 1, Layer::Bcu);
                // Between the parts, where tracks would go otherwise.
                let polygon = vec![[14.6, 3.6], [18.4, 3.6], [18.4, 14.4], [14.6, 14.4]];
                let free = start.pads().all(|(part, pad)| {
                    let [x, y] = part.pad_centre(pad);
                    !(13.5..19.5).contains(&x) || !(2.6..15.4).contains(&y)
                });
                let area = Keepout { polygon, tracks: true, vias: true, planes: true, ..Keepout::default() };
                start.keepouts.push(area.clone());
                let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
                if free {
                    assert!(ratsnest(&board).is_empty(), "seed {seed}: {:?}", ratsnest(&board));
                }
                for corner in board.zones.iter().flat_map(|zone| zone.fill.iter().flatten()) {
                    // Its edge may be that of the area.
                    let within = (14.601..18.399).contains(&corner[0]) && (3.601..14.399).contains(&corner[1]);
                    assert!(!within, "seed {seed}: the plane at {corner:?}");
                }
            });
        }
    });
}

#[test]
fn a_track_goes_around_an_area_on_its_layers_only() {
    let ends = || vec![part("A", [0.0, 0.0], vec![pad(1, [0.0, 0.0], [1.0, 1.0], 1, None)]), part("B", [20.0, 0.0], vec![pad(1, [0.0, 0.0], [1.0, 1.0], 1, None)])];
    let with = |area: Keepout| {
        let mut start = board(ends());
        start.outline = vec![[-5.0, -8.0], [25.0, -8.0], [25.0, 8.0], [-5.0, 8.0]];
        start.keepouts.push(Keepout { polygon: vec![[8.0, -2.0], [12.0, -2.0], [12.0, 2.0], [8.0, 2.0]], ..area });
        let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
        assert!(ratsnest(&board).is_empty());
        length(&board, |_| true)
    };
    assert!(with(Keepout { tracks: true, ..Keepout::default() }) > 20.5);
    // One for planes alone, or on the other side, is in nobody's way.
    assert!((with(Keepout { planes: true, ..Keepout::default() }) - 20.0).abs() < 1e-6);
    assert!((with(Keepout { tracks: true, layers: vec![Layer::Bcu], ..Keepout::default() }) - 20.0).abs() < 1e-6);
}

/// The least distance between the copper of a net and that of all others.
fn gap_of(board: &Board, net: usize) -> f64 {
    let mut two = board.clone();
    two.segments.iter_mut().filter(|t| t.net != net).for_each(|t| t.net = 999);
    two.vias.iter_mut().filter(|v| v.net != net).for_each(|v| v.net = 999);
    two.zones.iter_mut().filter(|z| z.net != net).for_each(|z| z.net = 999);
    two.footprints.iter_mut().flat_map(|f| &mut f.pads).filter(|p| p.net != net).for_each(|p| p.net = 999);
    cw_pcb::drc::least_gap(&two).unwrap_or(f64::INFINITY)
}

/// A net that keeps more distance does so from tracks, vias, pads and
/// planes, and the others among themselves do not.
#[test]
fn a_net_keeps_a_distance_of_its_own() {
    std::thread::scope(|scope| {
        for seed in 1..=6 {
            scope.spawn(move || {
                let mut start = scattered(seed, 16);
                plane(&mut start, 1, Layer::Bcu);
                start.spacing.push((2, 0.45));
                let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
                let gap = gap_of(&board, 2);
                assert!(gap >= 0.45 - 1e-4, "seed {seed}: {gap}");
                assert!(cw_pcb::run_drc(&board, 0.1, 0.1).iter().all(|check| check.name != "Clearance" || check.clean()));
                assert!(ratsnest(&board).len() <= 2, "seed {seed}: {:?}", ratsnest(&board));
            });
        }
    });
}

/// In an area that allows less, tracks go where they could not otherwise.
#[test]
fn an_area_has_a_distance_of_its_own() {
    // A wall of pads with gaps of 0.5 mm, and a net on each side.
    let wall = part("W", [10.0, 0.0], (0..12).map(|i| pad(i, [0.0, i as f64 * 1.5 - 8.25], [1.0, 1.0], 0, Some(0.6))).collect());
    let one = |name: &str, x: f64| part(name, [x, 0.0], vec![pad(1, [0.0, 0.0], [1.0, 1.0], 1, None)]);
    let mut start = board(vec![wall, one("A", 0.0), one("B", 20.0)]);
    start.outline = vec![[-5.0, -9.0], [25.0, -9.0], [25.0, 9.0], [-5.0, 9.0]];
    let area = cw_pcb::Area { name: "wall".into(), polygon: vec![[8.0, -4.0], [12.0, -4.0], [12.0, 4.0], [8.0, 4.0]], clearance: Some(0.1), ..Default::default() };
    let orders = all(&start, 0.25);
    assert!(!autoroute(&start, &orders, &Rules::default()).unrouted.is_empty());
    start.areas.push(area.clone());
    let done = autoroute(&start, &orders, &Rules::default());
    assert!(done.unrouted.is_empty());
    let mut routed = start.clone();
    done.apply(&mut routed);
    assert!((0.1 - 1e-6..0.2).contains(&cw_pcb::drc::least_gap(&routed).unwrap()));
    assert!(cw_pcb::run_drc(&routed, 0.1, 0.1).iter().all(|check| check.name != "Clearance" || check.clean()));
    // One that asks for more is gone around.
    start.areas = vec![cw_pcb::Area { clearance: Some(3.0), polygon: vec![[2.0, -1.0], [4.0, -1.0], [4.0, 1.0], [2.0, 1.0]], ..area }];
    start.footprints.remove(0);
    let wide = autoroute(&start, &orders, &Rules::default());
    assert!(wide.unrouted.is_empty());
}

/// What has its pads where the plane is cut out is joined by tracks.
#[test]
fn a_plane_that_is_cut_out_joins_nothing_there() {
    let one = |number| pad(number, [0.0, 0.0], [1.0, 1.0], 1, None);
    let mut start = board(vec![part("A", [5.0, 5.0], vec![one(1)]), part("B", [9.0, 5.0], vec![one(1)]), part("C", [30.0, 5.0], vec![one(1)])]);
    start.layers = Layer::stack(4);
    start.outline = vec![[0.0, 0.0], [40.0, 0.0], [40.0, 10.0], [0.0, 10.0]];
    plane(&mut start, 1, Layer::Inner(1));
    let polygon = vec![[0.0, 0.0], [15.0, 0.0], [15.0, 10.0], [0.0, 10.0]];
    start.keepouts.push(Keepout { polygon, planes: true, ..Keepout::default() });
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
    assert!(board.vias.iter().all(|via| via.at[0] > 15.0), "{:?}", board.vias);
}

/// Two connectors with a pair on pins 2 and 3 of six, at the other end in
/// the order `there`.
fn pair_board(there: [usize; 2]) -> Board {
    let column = |name: &str, x: f64, y: f64, nets: [usize; 6]| {
        let place = |(i, net)| pad(i, [0.0, i as f64 * 0.65], [1.5, 0.35], net, None);
        part(name, [x, y], nets.into_iter().enumerate().map(place).collect())
    };
    board(vec![
        column("J1", 0.0, 0.0, [3, 1, 2, 4, 5, 6]),
        column("J2", 30.0, 9.0, [3, there[0], there[1], 4, 5, 6]),
    ])
}

fn usb() -> Pair {
    Pair { nets: [1, 2], width: 0.2, gap: 0.15, on: Vec::new() }
}

/// How much of net `a` has net `b` beside it at `gap`.
fn beside(board: &Board, a: usize, b: usize, gap: f64) -> f64 {
    let track = |net: usize| board.segments.iter().filter(move |track| track.net == net);
    let (mut near, mut all) = (0, 0);
    for one in track(a) {
        let steps = ((one.start[0] - one.end[0]).hypot(one.start[1] - one.end[1]) / 0.05) as usize;
        for i in 0..steps {
            let part = i as f64 / steps as f64;
            let at = [0, 1].map(|k| one.start[k] + (one.end[k] - one.start[k]) * part);
            let off = track(b).filter(|other| other.layer == one.layer).map(|other| {
                let run = [0, 1].map(|k| other.end[k] - other.start[k]);
                let along = [0, 1].map(|k| (at[k] - other.start[k]) * run[k]).iter().sum::<f64>();
                let part = (along / (run[0] * run[0] + run[1] * run[1])).clamp(0.0, 1.0);
                let to = [0, 1].map(|k| other.start[k] + run[k] * part);
                (at[0] - to[0]).hypot(at[1] - to[1]) - (one.width + other.width) / 2.0
            });
            near += usize::from((off.fold(f64::INFINITY, f64::min) - gap).abs() < 0.01);
            all += 1;
        }
    }
    near as f64 / all as f64
}

#[test]
fn a_pair_runs_side_by_side_and_is_equally_long() {
    // Also when the pins are the other way round at the other end.
    for there in [[1, 2], [2, 1]] {
        let start = pair_board(there);
        let orders = (3..=6).map(|net| Order::new(net, 0.2)).collect();
        let plan = Plan { orders, pairs: vec![usb()], ..Plan::default() };
        let (board, done) = planned(start, &plan);
        assert!(ratsnest(&board).is_empty(), "{:?}", ratsnest(&board));
        assert!(done.uncoupled.is_empty());
        let together = beside(&board, 1, 2, 0.15);
        assert!(together > 0.8, "{there:?}: {together}");
        let [a, b] = [1, 2].map(|net| length(&board, |track| track.net == net));
        assert!((a - b).abs() < 0.15, "{there:?}: {a} {b}");
    }
}

#[test]
fn a_pair_changes_sides_together() {
    // A long track is in the way on the top.
    let mut start = pair_board([1, 2]);
    start.footprints[1].at = [30.0, 0.0];
    let wall = |net| Segment {
        start: [15.0, -20.0],
        end: [15.0, 20.0],
        width: 0.3,
        layer: Layer::Fcu,
        net,
    };
    start.segments.push(wall(0));
    let orders = (3..=6).map(|net| Order::new(net, 0.2)).collect();
    let plan = Plan { orders, pairs: vec![usb()], ..Plan::default() };
    let done = cw_pcb::route(&start, &plan, &AtomicBool::new(false)).unwrap();
    assert!(done.unrouted.is_empty() && done.uncoupled.is_empty(), "{done:?}");
    let vias = |net: usize| done.vias.iter().filter(|via| via.net == net).count();
    assert_eq!((vias(1), vias(2)), (2, 2));
    planned(start, &plan);
}

/// A USB-C connector has both lines twice, in turns, and a chip for
/// protection has them on both of its sides.
#[test]
fn a_pair_on_two_pads_of_a_part_is_whole() {
    let row = |name: &str, y: f64, pitch: f64, rows: &[(f64, &[usize])]| {
        let pads = rows.iter().flat_map(|(down, nets)| {
            let middle = (nets.len() - 1) as f64 / 2.0;
            let at = move |i: usize| [(i as f64 - middle) * pitch, *down];
            nets.iter().enumerate().map(move |(i, net)| (at(i), *net))
        });
        let size = [pitch * 0.6, 1.0];
        let pads = pads.enumerate().map(|(i, (at, net))| pad(i, at, size, net, None)).collect();
        part(name, [0.0, y], pads)
    };
    let start = board(vec![
        row("J1", 0.0, 0.5, &[(0.0, &[1, 2, 1, 2])]),
        row("U1", 7.0, 0.95, &[(0.0, &[1, 3, 2]), (2.3, &[1, 4, 2])]),
        row("R1", 13.0, 1.2, &[(0.0, &[1, 2])]),
    ]);
    let (board, done) = planned(start, &Plan { pairs: vec![usb()], ..Plan::default() });
    assert!(ratsnest(&board).is_empty());
    assert!(done.uncoupled.is_empty());
    // It does not go around the chip.
    assert!(board.segments.iter().all(|track| track.start[0].abs() < 2.0), "{:?}", board.segments);
}

#[test]
fn a_pair_that_cannot_stay_together_is_joined_and_told() {
    // Pins of one net are far from those of the other.
    let two = |net, x, y| part("P", [x, y], vec![pad(1, [0.0, 0.0], [1.0, 1.0], net, None)]);
    let start = board(vec![
        two(1, 0.0, 0.0),
        two(2, 0.0, 12.0),
        two(1, 20.0, 0.0),
        two(2, 20.0, 12.0),
        two(1, 10.0, -5.0),
    ]);
    let plan = Plan { pairs: vec![usb()], ..Plan::default() };
    let (board, done) = planned(start, &plan);
    assert!(ratsnest(&board).is_empty());
    assert_eq!(done.uncoupled, [0]);
}

/// Three nets, of about 20, 25 and 30 millimetres.
fn uneven() -> Board {
    let two = |net, x, y| part("P", [x, y], vec![pad(1, [0.0, 0.0], [1.0, 1.0], net, None)]);
    let ends = (1..=3).flat_map(|net| {
        let y = net as f64 * 8.0;
        [two(net, 0.0, y), two(net, 15.0 + net as f64 * 5.0, y)]
    });
    board(ends.collect())
}

#[test]
fn matched_nets_are_equally_long() {
    let start = uneven();
    let matches = vec![Match { nets: vec![1, 2, 3], within: 0.2 }];
    let plan = Plan { orders: all(&start, 0.2), matches, ..Plan::default() };
    let (board, done) = planned(start, &plan);
    assert!(ratsnest(&board).is_empty());
    assert_eq!(done.unmatched, []);
    let lengths = [1, 2, 3].map(|net| length(&board, |track| track.net == net));
    let most = lengths.iter().copied().fold(0.0, f64::max);
    assert!(lengths.iter().all(|length| most - length <= 0.2), "{lengths:?}");
    assert!((29.0..31.0).contains(&most), "the longest stays: {most}");
}

#[test]
fn lengths_that_do_not_fit_are_told() {
    // Shut in between two rows of pads there is no room for meanders.
    let mut start = uneven();
    let row = |name: &str, y: f64| {
        let pads = (0..22).map(|i| pad(i, [i as f64, 0.0], [0.9, 0.9], 0, Some(0.5)));
        part(name, [-0.5, y], pads.collect())
    };
    start.footprints.extend([row("W1", 7.0), row("W2", 9.0)]);
    let matches = vec![Match { nets: vec![1, 3], within: 0.2 }];
    let plan = Plan { orders: all(&start, 0.2), matches, ..Plan::default() };
    let (board, done) = planned(start, &plan);
    assert!(ratsnest(&board).is_empty());
    let lengths = [1, 3].map(|net| length(&board, |track| track.net == net));
    assert_eq!(done.unmatched.len(), 1);
    let (net, short) = done.unmatched[0];
    assert_eq!(net, 1);
    assert!((short - (lengths[1] - lengths[0])).abs() < 1e-6 && short > 0.2, "{short}");
}

#[test]
fn pairs_are_matched_as_pairs() {
    let column = |name: &str, x: f64, y: f64, nets: [usize; 2]| {
        let place = |(i, net)| pad(i, [0.0, i as f64 * 0.65], [1.5, 0.35], net, None);
        part(name, [x, y], nets.into_iter().enumerate().map(place).collect())
    };
    let start = board(vec![
        column("J1", 0.0, 0.0, [1, 2]),
        column("J2", 25.0, 0.0, [1, 2]),
        column("J3", 0.0, 12.0, [3, 4]),
        column("J4", 34.0, 12.0, [3, 4]),
    ]);
    let pairs = vec![usb(), Pair { nets: [3, 4], ..usb() }];
    let matches = vec![Match { nets: vec![1, 2, 3, 4], within: 0.3 }];
    let (board, done) = planned(start, &Plan { pairs, matches, ..Plan::default() });
    assert!(ratsnest(&board).is_empty());
    assert_eq!((done.uncoupled, done.unmatched), (vec![], vec![]));
    let lengths = [1, 2, 3, 4].map(|net| length(&board, |track| track.net == net));
    let most = lengths.iter().copied().fold(0.0, f64::max);
    assert!(lengths.iter().all(|length| most - length <= 0.3), "{lengths:?}");
    assert!(beside(&board, 1, 2, 0.15) > 0.75, "{}", beside(&board, 1, 2, 0.15));
}

#[test]
fn pairs_of_any_width_and_gap_stay_together() {
    std::thread::scope(|scope| {
        for (width, gap) in [(0.15, 0.15), (0.13, 0.17), (0.2, 0.2), (0.3, 0.127), (0.1, 0.1)] {
            scope.spawn(move || {
                let pair = Pair { nets: [1, 2], width, gap, on: Vec::new() };
                let start = pair_board([1, 2]);
                let (board, done) = planned(start, &Plan { pairs: vec![pair], ..routes_3_to_6() });
                assert!(done.uncoupled.is_empty(), "{width} {gap}");
                let together = beside(&board, 1, 2, gap);
                assert!(together > 0.8, "{width} {gap}: {together}");
            });
        }
    });
}

fn routes_3_to_6() -> Plan {
    let orders = (3..=6).map(|net| Order::new(net, 0.2)).collect();
    Plan { orders, ..Plan::default() }
}

#[test]
fn inner_layers_are_left_empty_when_the_outer_ones_do() {
    let mut start = scattered(2, 16);
    start.layers = Layer::stack(4);
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty());
    assert!(board.segments.iter().all(|track| !matches!(track.layer, Layer::Inner(_))));
}

#[test]
fn a_board_gets_more_layers_only_when_it_needs_them() {
    let holes = (0..16).map(|i| pad(i, [0.0, i as f64], [1.8, 1.8], 0, Some(0.9)));
    let wall = part("W1", [10.0, -7.5], holes.collect());
    let ends = |name: &str, x: f64, count: usize| {
        let place = |i: usize| pad(i, [0.0, i as f64 - 7.5], [1.0, 0.5], i + 1, None);
        part(name, [x, 0.0], (0..count).map(place).collect())
    };
    let of = |count: usize| {
        let start = board(vec![wall.clone(), ends("J1", 0.0, count), ends("J2", 20.0, count)]);
        let wider = Some(cw_pcb::Wider { layers: Layer::stack(4), zones: Vec::new() });
        let plan = Plan { orders: all(&start, 0.25), wider, ..Plan::default() };
        let (board, _) = planned(start, &plan);
        assert!(ratsnest(&board).is_empty());
        board.copper().len()
    };
    assert_eq!((of(4), of(16)), (2, 4));
}

#[test]
fn the_rest_of_a_net_goes_on_from_the_end_of_a_track() {
    // From the first pad most of the way, but far to the side.
    let mut start = columns(&[1, 2]);
    let track = |from, to| Segment { start: from, end: to, width: 0.25, layer: Layer::Fcu, net: 1 };
    start.segments = vec![track([0.0, 0.0], [0.0, -8.0]), track([0.0, -8.0], [16.0, -8.0])];
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty());
    let new = &board.segments[2..];
    let own = |t: &Segment| new.contains(t) && t.net == 1;
    assert!(length(&board, own) < 10.0, "it goes on from where the track ends");
    // One that no pad is on yet is used as well.
    start.segments.remove(0);
    let board = routed(start.clone(), &all(&start, 0.25), &Rules::default());
    assert!(ratsnest(&board).is_empty());
    let ends: Vec<_> = board.segments[1..].iter().filter(|t| t.net == 1).flat_map(|t| [t.start, t.end]).collect();
    assert!(ends.iter().filter(|at| (at[1] + 8.0).abs() < 1e-6).count() >= 2, "{ends:?}");
}

#[test]
fn a_width_can_be_for_the_surroundings_of_a_part() {
    let start = columns(&[1, 2]);
    let near = vec![cw_pcb::Near { net: 1, polygon: vec![[-3.0, -3.0], [3.0, -3.0], [3.0, 5.0], [-3.0, 5.0]], layers: Vec::new(), reach: 0.0, width: 0.6 }];
    let plan = Plan { orders: all(&start, 0.25), near, ..Plan::default() };
    let (board, _) = planned(start, &plan);
    assert!(ratsnest(&board).is_empty());
    for track in &board.segments {
        let middle = (track.start[0] + track.end[0]) / 2.0;
        // On the pad and just at the border it may be as either.
        if track.net == 2 || middle > 3.5 {
            assert_eq!(track.width, 0.25, "{track:?}");
        }
    }
    let wide = length(&board, |track| track.net == 1 && track.width == 0.6);
    assert!((1.5..=4.0).contains(&wide), "{wide}");
}
