//! What was routed before, to route only what has changed since.
//!
//! The copper of a net is remembered by its pads: where they are, and what
//! the plan asks of the net. A net that is the same on another board gets
//! its copper back, unless that is in the way of something there; only the
//! others are routed. The nets' names and numbers do not matter, for those
//! are made up anew each time the code is read.

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::AtomicBool;

use crate::board::{Board, Layer, Segment, Via, Zone};
use crate::drc::pad_on;
use crate::geometry::{between_lines, inside, line_to_pad, sides};
use crate::route::{EDGE, Plan, Routed, apart, route};

/// The copper of a board, by its nets.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Memory {
    /// All there was to route, as one number.
    pub board: String,
    /// The same for the rules only: with others no copper can stay.
    pub rules: String,
    /// Whether it took the layers of the plan's `wider`.
    pub wider: bool,
    pub nets: Vec<Kept>,
}

/// What was made of one net.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Kept {
    /// Its pads and what the plan asks of it, as one number.
    pub net: String,
    /// The connections that found no way.
    pub missing: usize,
    /// Whether it is one of a pair that is not side by side all the way.
    pub uncoupled: bool,
    /// How much too short it is for its group.
    pub short: Option<f64>,
    /// The nets in these mean nothing.
    pub segments: Vec<Segment>,
    pub vias: Vec<Via>,
}

impl Kept {
    /// Whether there is nothing to do better.
    fn is_sound(&self) -> bool {
        self.missing == 0 && !self.uncoupled && self.short.is_none()
    }
}

/// Changed when the router would make something else of the same board.
const VERSION: u32 = 4;

/// A number for a text, the same in every run of the program.
fn digest(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

/// The pads of each net, as text.
fn pads(board: &Board) -> BTreeMap<usize, String> {
    let mut nets: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (part, pad) in board.pads() {
        let at = part.pad_centre(pad);
        nets.entry(pad.net).or_default().push(format!(
            "{} {} {:.4} {:.4} {:.4} {:.4} {:.2} {:?} {:?} {:?}\n",
            part.reference,
            pad.number,
            at[0],
            at[1],
            pad.size[0],
            pad.size[1],
            pad.rotation,
            pad.shape,
            pad.drill,
            pad.layers,
        ));
        if let (false, Some(pads)) = (pad.own.is_empty(), nets.get_mut(&pad.net).and_then(|pads| pads.last_mut())) {
            *pads += &format!("{:.4?}\n", pad.own);
        }
    }
    let text = |(net, mut pads): (usize, Vec<String>)| {
        pads.sort();
        (net, pads.concat())
    };
    nets.into_iter().map(text).collect()
}

/// The number of each net that has pads, by its own.
fn nets(board: &Board, plan: &Plan) -> BTreeMap<usize, String> {
    let mut pads = pads(board);
    // What is laid by hand.
    for Segment { start, end, width, layer, net } in &board.segments {
        *pads.entry(*net).or_default() += &format!("track {start:.4?} {end:.4?} {width:.4} {layer:?}\n");
    }
    for via in &board.vias {
        *pads.entry(via.net).or_default() += &format!("via {:.4?} {:.4} {:.4}\n", via.at, via.size, via.drill);
    }
    let of = |net: usize| pads.get(&net).map_or("", String::as_str);
    let one = |net: usize| {
        let mut text = of(net).to_string();
        if let Some(order) = plan.orders.iter().find(|order| order.net == net) {
            text += &format!("width {:.4}\n", order.width);
            for (layer, width) in &order.on {
                text += &format!("on {layer:?} {width:.4}\n");
            }
        }
        if let Some((_, space)) = board.spacing.iter().find(|own| own.0 == net) {
            text += &format!("space {space:.4}\n");
        }
        for near in plan.near.iter().filter(|near| near.net == net) {
            text += &format!("near {:.4?} {:?} {} {:.4}\n", near.polygon, near.layers, near.reach, near.width);
        }
        for pair in plan.pairs.iter().filter(|pair| pair.nets.contains(&net)) {
            let other = pair.nets[usize::from(pair.nets[0] == net)];
            text += &format!("pair {:.4} {:.4}\n{}", pair.width, pair.gap, of(other));
            if !pair.on.is_empty() {
                text += &format!("on {:?}\n", pair.on);
            }
        }
        for group in plan.matches.iter().filter(|group| group.nets.contains(&net)) {
            let mut members: Vec<&str> = group.nets.iter().map(|net| of(*net)).collect();
            members.sort_unstable();
            text += &format!("match {:.4}\n{}", group.within, members.concat());
        }
        digest(&text)
    };
    pads.keys().filter(|net| **net != 0).map(|net| (*net, one(*net))).collect()
}

fn rules(board: &Board, plan: &Plan) -> String {
    let wider = plan.wider.as_ref().map(|wider| &wider.layers);
    let mut text = format!("{VERSION} {:?} {:?} {wider:?}", plan.rules, board.copper());
    let areas: Vec<_> = board.areas.iter().filter(|area| area.clearance.is_some()).collect();
    if !areas.is_empty() {
        text += &format!(" {areas:.4?}");
    }
    digest(&text)
}

/// The number of the whole board.
fn whole(board: &Board, plan: &Plan, nets: &BTreeMap<usize, String>) -> String {
    let mut all: Vec<&str> = nets.values().map(String::as_str).collect();
    all.sort_unstable();
    let zones: Vec<String> = board
        .zones
        .iter()
        .map(|zone| {
            let net = nets.get(&zone.net).map_or("", String::as_str);
            let Zone { layer, polygon, clearance, min_thickness, priority, .. } = zone;
            format!("{net} {layer:?} {polygon:.4?} {clearance} {min_thickness} {priority}")
        })
        .collect();
    let loose = pads(board).remove(&0).unwrap_or_default();
    let mut text = format!("{} {all:?} {loose} {zones:?} {:.4?}", rules(board, plan), board.outline);
    let bare: Vec<_> = board.bare_areas().collect();
    if !bare.is_empty() {
        text += &format!(" {bare:.4?}");
    }
    digest(&text)
}

impl Memory {
    /// What was `routed` on `board`, whose own tracks are laid by hand.
    pub fn of(board: &Board, plan: &Plan, routed: &Routed) -> Self {
        let nets = nets(board, plan);
        let kept = |(net, name): (&usize, &String)| Kept {
            net: name.clone(),
            missing: routed.unrouted.iter().filter(|other| other.0 == *net).map(|n| n.1).sum(),
            uncoupled: routed.uncoupled.iter().any(|pair| plan.pairs[*pair].nets.contains(net)),
            short: routed.unmatched.iter().find(|other| other.0 == *net).map(|other| other.1),
            segments: routed.segments.iter().filter(|track| track.net == *net).cloned().collect(),
            vias: routed.vias.iter().filter(|via| via.net == *net).cloned().collect(),
        };
        Self {
            board: whole(board, plan, &nets),
            rules: rules(board, plan),
            wider: routed.wider.is_some(),
            nets: nets.iter().map(kept).collect(),
        }
    }

    fn missing(&self) -> usize {
        self.nets.iter().map(|net| net.missing).sum()
    }

    /// All of it again, if this is the board it was found for.
    fn again(&self, board: &Board, plan: &Plan, nets: &BTreeMap<usize, String>) -> Option<Routed> {
        if self.board != whole(board, plan, nets) {
            return None;
        }
        let mut routed = Routed::default();
        if self.wider {
            routed.wider = Some(plan.wider.clone()?);
        }
        let mut uncoupled = HashSet::new();
        for (net, name) in nets {
            let kept = self.nets.iter().find(|kept| kept.net == *name)?;
            kept.lay(*net, &mut routed);
            if kept.missing > 0 {
                routed.unrouted.push((*net, kept.missing));
            }
            routed.unmatched.extend(kept.short.map(|short| (*net, short)));
            if kept.uncoupled {
                uncoupled.insert(*net);
            }
        }
        let apart = |pair: &usize| plan.pairs[*pair].nets.iter().any(|net| uncoupled.contains(net));
        routed.uncoupled = (0..plan.pairs.len()).filter(apart).collect();
        let mut work = board.clone();
        routed.apply(&mut work);
        crate::plane::pour_all(&mut work);
        routed.fills = work.zones.into_iter().map(|zone| zone.fill).collect();
        Some(routed)
    }
}

impl Kept {
    fn lay(&self, net: usize, routed: &mut Routed) {
        routed.segments.extend(self.segments.iter().map(|track| Segment { net, ..track.clone() }));
        routed.vias.extend(self.vias.iter().map(|via| Via { net, ..via.clone() }));
    }

    /// Whether its copper can be on `board` as the net `net`: clear of the
    /// pads, the edge and the planes of others.
    fn fits(&self, board: &Board, net: usize, clearance: f64) -> bool {
        let layers = board.copper();
        // Nothing for two that are on no layer together.
        let least = |other: usize, line: ([f64; 2], [f64; 2]), on: &dyn Fn(Layer) -> bool| {
            let on = layers.iter().filter(|layer| on(**layer));
            on.map(|layer| board.clearance([net, other], line, *layer, clearance)).fold(f64::NEG_INFINITY, f64::max)
        };
        let clear = |from: [f64; 2], to: [f64; 2], width: f64, on: &dyn Fn(Layer) -> bool| {
            board.pads().all(|(part, pad)| {
                pad.net == net
                    || line_to_pad(from, to, pad, part.pad_centre(pad)) - width / 2.0
                        >= least(pad.net, (from, to), &|layer| on(layer) && pad_on(pad, layer)) - 1e-6
            })
        };
        // Clear of what is laid by hand.
        let clear = |from: [f64; 2], to: [f64; 2], width: f64, on: &dyn Fn(Layer) -> bool| {
            let far = |line: ([f64; 2], [f64; 2]), other: f64, net: usize| {
                between_lines((from, to), line) - (width + other) / 2.0 >= least(net, (from, to), on) - 1e-6
            };
            clear(from, to, width, on)
                && board.segments.iter().all(|track| {
                    track.net == net || !on(track.layer) || far((track.start, track.end), track.width, track.net)
                })
                && board.vias.iter().all(|via| via.net == net || far((via.at, via.at), via.size, via.net))
        };
        // On its own pads it may be as near to the edge as they are.
        let at_home = |at: [f64; 2]| {
            let own = board.pads().filter(|(_, pad)| pad.net == net);
            own.into_iter().any(|(part, pad)| line_to_pad(at, at, pad, part.pad_centre(pad)) <= 0.0)
        };
        let within = |from: [f64; 2], to: [f64; 2], width: f64| {
            board.outline.len() < 3
                || inside(from, &board.outline)
                    && inside(to, &board.outline)
                    && (sides(&board.outline).all(|side| {
                        between_lines((from, to), side) - width / 2.0 >= EDGE - 1e-6
                    }) || at_home(from)
                        || at_home(to))
        };
        let covered = |at: [f64; 2], layer: Layer| {
            matches!(layer, Layer::Inner(_)) && board.plane_at(layer, at).is_some_and(|z| z.net != net)
        };
        let barred = |track: &Segment| {
            board.bare_areas().any(|area| area.bars_track((track.start, track.end), track.width, track.layer))
        };
        let sunk = |via: &Via| board.bare_areas().any(|area| area.bars_via(via.at, via.size));
        !self.segments.iter().any(barred) && !self.vias.iter().any(sunk) && self.segments.iter().all(|track| {
            clear(track.start, track.end, track.width, &|layer| layer == track.layer)
                && within(track.start, track.end, track.width)
                && !covered(track.start, track.layer)
                && !covered(track.end, track.layer)
        }) && self.vias.iter().all(|via| {
            clear(via.at, via.at, via.size, &|layer| via.on(layer)) && within(via.at, via.at, via.size)
        })
    }
}

/// Like [`route`], but nets that are as they were in `before` keep their
/// copper. All is routed anew when much has changed, and when what has does
/// not find a way between the rest.
pub fn reroute(board: &Board, plan: &Plan, before: &Memory, stop: &AtomicBool) -> Option<Routed> {
    let nets = nets(board, plan);
    if let Some(routed) = before.again(board, plan, &nets) {
        return Some(routed);
    }
    // With fewer layers there may be a way now.
    if before.wider || before.rules != rules(board, plan) {
        return route(board, plan, stop);
    }
    let mut keep: BTreeMap<usize, &Kept> = BTreeMap::new();
    for (net, name) in &nets {
        let kept = before.nets.iter().find(|kept| kept.net == *name && kept.is_sound());
        if let Some(kept) = kept.filter(|kept| kept.fits(board, *net, plan.rules.clearance)) {
            keep.insert(*net, kept);
        }
    }
    // Those that belong together stay together.
    loop {
        let count = keep.len();
        for group in plan.pairs.iter().map(|p| &p.nets[..]).chain(plan.matches.iter().map(|m| &m.nets[..])) {
            if group.iter().any(|net| !keep.contains_key(net)) {
                group.iter().for_each(|net| _ = keep.remove(net));
            }
        }
        if keep.len() == count {
            break;
        }
    }
    let to_join = |net: &usize| apart(board, *net) > 0;
    let (all, kept) = (nets.keys().filter(|n| to_join(n)).count(), keep.keys().filter(|n| to_join(n)).count());
    if kept * 2 < all {
        return route(board, plan, stop);
    }

    let mut there = Routed::default();
    keep.iter().for_each(|(net, kept)| kept.lay(*net, &mut there));
    let mut base = board.clone();
    there.apply(&mut base);
    let open: Vec<usize> =
        (0..plan.pairs.len()).filter(|pair| !keep.contains_key(&plan.pairs[*pair].nets[0])).collect();
    let mut rest = plan.clone();
    rest.wider = None;
    rest.pairs = open.iter().map(|pair| plan.pairs[*pair].clone()).collect();
    rest.matches.retain(|group| group.nets.iter().any(|net| !keep.contains_key(net)));
    let mut routed = route(&base, &rest, stop)?;
    routed.uncoupled.iter_mut().for_each(|pair| *pair = open[*pair]);
    there.segments.append(&mut routed.segments);
    there.vias.append(&mut routed.vias);
    let routed = Routed { segments: there.segments, vias: there.vias, ..routed };
    if routed.missing() > 0 && plan.wider.is_some() {
        return route(board, plan, stop);
    }
    if routed.missing() > before.missing() {
        let anew = route(board, plan, stop)?;
        if anew.missing() < routed.missing() {
            return Some(anew);
        }
    }
    Some(routed)
}
