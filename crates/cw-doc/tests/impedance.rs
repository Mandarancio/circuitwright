//! Tracks with an impedance: their widths follow from what the board is made
//! of and from the planes next to them.

use cw_doc::{Lowered, lower, lower_unrouted};
use cw_pcb::Layer;

const PARTS: &str = "J1, J2 = connector 4\nU1 = connector 2\nJ1.1 -- P -- J2.1\nJ1.2 -- N -- J2.2\nJ1.3 -- RF -- J2.3\nJ1.4 -- GND -- J2.4\n";

fn read(code: &str) -> cw_lang::ast::Document {
    let (document, problems, _) = cw_lang::parse(code);
    assert!(problems.is_empty(), "{problems:?}\n{code}");
    document
}

fn code(board: &str) -> String {
    format!("{PARTS}board {{\n    size 60, 40\n    place J1 at 10, 20\n    place J2 at 45, 20 rotated 180\n{board}\n}}\n")
}

fn unrouted(board: &str) -> Lowered {
    lower_unrouted(&read(&code(board))).unwrap_or_else(|error| panic!("{error}"))
}

fn messages(lowered: &Lowered) -> Vec<&str> {
    lowered.warnings.iter().map(|warning| warning.message.as_str()).collect()
}

#[test]
fn the_router_lays_the_widths_that_an_impedance_needs() {
    let lowered = lower(&read(&code(
        "    stackup JLC04161H-7628\n    plane GND on inner1\n    plane GND on inner2\n    pair P, N 90ohm gap 0.2mm\n    route RF 50ohm\n",
    )))
    .unwrap();
    assert_eq!(messages(&lowered), Vec::<&str>::new());
    let board = lowered.board.as_ref().unwrap();
    assert_eq!(board.copper(), Layer::stack(4));
    assert!((board.thickness - 1.6).abs() < 0.03);
    let [pair, single] = &lowered.routing.impedances[..] else { panic!("{:?}", lowered.routing.impedances) };
    assert_eq!((&pair.nets[..], &single.nets[..]), (&["P".to_string(), "N".into()][..], &["RF".to_string()][..]));
    assert!((pair.on[0].3 - 90.0).abs() < 0.3 && (single.on[0].3 - 50.0).abs() < 0.3);
    // A track on the outside is alike on both sides.
    let on: Vec<Layer> = single.on.iter().map(|on| on.0).collect();
    assert!(on.contains(&Layer::Fcu) && on.contains(&Layer::Bcu));

    let net = |name: &str| board.nets.iter().find(|net| net.name == name).unwrap().index;
    for (name, width) in [("P", pair.on[0].1), ("N", pair.on[0].1), ("RF", single.on[0].1)] {
        let tracks: Vec<_> = board.segments.iter().filter(|track| track.net == net(name)).collect();
        let long = |track: &&&cw_pcb::Segment| (track.start[0] - track.end[0]).hypot(track.start[1] - track.end[1]) > 3.0;
        assert!(tracks.iter().any(|track| long(&track)), "{name}");
        assert!(tracks.iter().filter(long).all(|track| (track.width - width).abs() < 1e-9), "{name}: {tracks:?}");
        assert!(tracks.iter().all(|track| matches!(track.layer, Layer::Fcu | Layer::Bcu)));
    }
}

#[test]
fn a_stackup_can_be_written_down() {
    let own = "stackup {
        copper 35um
        prepreg 0.0994mm 4.1
        copper 15.2um
        core 1.265mm 4.6
        copper 15.2um
        prepreg 0.0994mm 4.1
        copper 35um
    }";
    let width = |stackup: &str| {
        let lowered = unrouted(&format!("    {stackup}\n    plane GND\n    route RF 50ohm\n"));
        assert_eq!(messages(&lowered), Vec::<&str>::new());
        lowered.routing.impedances[0].on[0].1
    };
    // But for the lean of its sides it is the maker's.
    let (own, theirs) = (width(own), width("stackup \"JLC04161H-3313\""));
    assert!((own / theirs - 1.0).abs() < 0.08, "{own} {theirs}");
    // Further from the plane it has to be wider.
    assert!(width("stackup jlc04161h_7628") > 1.8 * theirs);
}

#[test]
fn the_width_or_the_gap_of_a_pair_can_be_given() {
    let pair = |more: &str| {
        let lowered = unrouted(&format!("    stackup oshpark_4\n    plane GND\n    pair P, N 90ohm {more}\n"));
        let pair = lowered.routing.plan.pairs[0].clone();
        (pair, messages(&lowered).join(" "))
    };
    let (usual, _) = pair("");
    assert_eq!(usual.gap, 0.2);
    let (wide, said) = pair("0.25mm");
    assert_eq!((wide.width, said.as_str()), (0.25, ""));
    assert!(wide.gap < usual.gap);
    let (both, said) = pair("0.1mm gap 0.3mm");
    assert_eq!((both.width, both.gap), (0.1, 0.3));
    assert!(said.contains(" ohm, not 90"), "{said}");
}

#[test]
fn what_an_impedance_lacks_is_told() {
    let said = |board: &str| messages(&unrouted(board)).join("; ");
    let none = said("    stackup jlc04161h_7628\n    route RF 50ohm\n");
    assert!(none.contains("no plane is next to all of `RF`") && none.contains("plane GND on inner1"), "{none}");
    let part = said("    stackup jlc04161h_7628\n    plane GND on inner1 within 0, 0 to 20, 40\n    route RF 50ohm\n");
    assert!(part.contains("no plane is next to all of `RF`"), "{part}");
    let unnamed = said("    layers 4\n    plane GND\n    route RF 50ohm\n");
    assert!(unnamed.contains("worked out for `stackup jlc04161h_7628`"), "{unnamed}");
    let odd = said("    stackup jlc04161h_9999\n    route RF 1mm\n");
    assert!(odd.contains("there is no stackup `jlc04161h_9999`"), "{odd}");
    let layers = said("    layers 2\n    stackup jlc04161h_7628\n    route RF 1mm\n");
    assert!(layers.contains("the `stackup` has 4 layers"), "{layers}");
    let fine = said("    stackup jlc04161h_1080\n    plane GND\n    route RF 75ohm\n");
    assert!(fine.contains("finer than most makers do"), "{fine}");
    let bad = said("    stackup { copper 35um copper 35um }\n    route RF 1mm\n");
    assert!(bad.contains("begins and ends with `copper`"), "{bad}");
    let by_hand = said(
        "    stackup jlc04161h_7628\n    plane GND\n    route RF 50ohm\n    track J1.3 to J2.3 width 1mm\n",
    );
    assert!(by_hand.contains("for its impedance this has to be 0.3"), "{by_hand}");
}

/// Two layers with a plane below: only the top has an impedance.
#[test]
fn a_net_stays_where_it_has_its_impedance() {
    let lowered = unrouted("    stackup fr4_2\n    plane GND on bottom\n    route RF 50ohm\n");
    let order = &lowered.routing.plan.orders[0];
    assert_eq!(order.on.iter().map(|on| on.0).collect::<Vec<_>>(), [Layer::Fcu]);
    assert!((2.5..3.2).contains(&order.width), "{}", order.width);
}
