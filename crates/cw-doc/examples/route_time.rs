//! How long the board of a project takes to route:
//! `cargo run --release -p cw-doc --example route_time -- examples/daq/main.ecl`

use std::path::Path;
use std::time::Instant;

fn main() {
    for entry in std::env::args().skip(1) {
        let entry = Path::new(&entry);
        let project = cw_lang::project::resolve(entry, entry.parent().unwrap_or(Path::new(".")));
        let start = Instant::now();
        let lowered = cw_doc::lower_unrouted(&project.document).unwrap_or_else(|e| panic!("{e}"));
        let drawn = start.elapsed();
        let Some(mut board) = lowered.board else { continue };
        let start = Instant::now();
        let never = std::sync::atomic::AtomicBool::new(false);
        let routed = cw_pcb::route(&board, &lowered.routing.plan, &never).expect("never stopped");
        let took = start.elapsed();
        routed.apply(&mut board);
        let length: f64 = board
            .segments
            .iter()
            .map(|s| (s.start[0] - s.end[0]).hypot(s.start[1] - s.end[1]))
            .sum();
        let missing: usize = routed.unrouted.iter().map(|net| net.1).sum();
        let mut digest = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&format!("{:?}{:?}", board.segments, board.vias), &mut digest);
        let digest = std::hash::Hasher::finish(&digest);
        println!(
            "{}: drawn in {drawn:.2?}, routed in {took:.2?}, {missing} missing, {length:.0} mm, {} vias, least gap {:?}, digest {digest:x}",
            entry.display(),
            board.vias.len(),
            cw_pcb::least_gap(&board),
        );
    }
}
