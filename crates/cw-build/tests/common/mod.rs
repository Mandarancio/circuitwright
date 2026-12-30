//! What the tests of the import and of the export share.
#![allow(dead_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use cw_pcb::{Board, Layer};

pub fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn kicad() -> bool {
    std::process::Command::new("kicad-cli").arg("version").output().is_ok()
}

/// How far the parts moved: by the first there is on both boards.
fn moved(a: &Board, b: &Board) -> [f64; 2] {
    let found = a.footprints.iter().find_map(|part| Some((part.at, b.footprint_by_reference(&part.reference)?.at)));
    let (from, to) = found.expect("they have a part in common");
    [to[0] - from[0], to[1] - from[1]]
}

/// What is different between a board and what was made of it.
pub fn differences(a: &Board, b: &Board) -> Vec<String> {
    let by = moved(a, b);
    let near = |p: [f64; 2], q: [f64; 2]| (p[0] + by[0] - q[0]).hypot(p[1] + by[1] - q[1]) < 0.03;
    let mut found = Vec::new();
    // The nets of the one by those of the other.
    let mut nets: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for part in &b.footprints {
        let Some(there) = a.footprint_by_reference(&part.reference) else { continue };
        if there.layer != part.layer || there.pads.len() != part.pads.len() {
            found.push(format!("{} is another", part.reference));
        }
        for pad in &part.pads {
            let at = part.pad_centre(pad);
            let other = there.pads.iter().find(|other| other.number == pad.number && near(there.pad_centre(other), at));
            match other {
                Some(other) => _ = nets.entry(other.net).or_default().insert(pad.net),
                None => found.push(format!("pad {} of {} is not where it was", pad.number, part.reference)),
            }
        }
    }
    let several = nets.iter().filter(|(net, others)| **net != 0 && others.len() > 1);
    found.extend(several.map(|(net, others)| format!("{} is {others:?}", a.net_name(*net))));
    let length = |board: &Board| {
        let mut all: BTreeMap<Layer, f64> = BTreeMap::new();
        for track in &board.segments {
            *all.entry(track.layer).or_default() += (track.end[0] - track.start[0]).hypot(track.end[1] - track.start[1]);
        }
        all
    };
    let (ours, theirs) = (length(b), length(a));
    if ours.len() != theirs.len() || ours.iter().zip(&theirs).any(|(a, b)| (a.1 - b.1).abs() > 0.01) {
        found.push(format!("tracks: {theirs:?} are {ours:?}"));
    }
    let lost = a.vias.iter().filter(|via| !b.vias.iter().any(|other| near(via.at, other.at) && [via.size, via.drill] == [other.size, other.drill])).count();
    if lost > 0 || a.vias.len() != b.vias.len() {
        found.push(format!("{} vias are {}, {lost} are lost", a.vias.len(), b.vias.len()));
    }
    let size = |board: &Board| cw_pcb::area(&board.outline).abs();
    if (size(a) - size(b)).abs() > size(a) * 0.001 {
        found.push(format!("the board of {} mm² has {}", size(a), size(b)));
    }
    found
}
