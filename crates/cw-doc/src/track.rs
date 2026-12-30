//! Copper laid by hand: the `track` and `via` lines of a board.

use std::collections::HashMap;

use cw_lang::ast::{self, Spot};
use cw_lang::units::Value;
use cw_lang::{Diagnostic, Span};
use cw_pcb::{Board, Layer, Obstacle, Plan, Segment, Via, nearest};

use crate::lower::{layer_name, side};

/// The pins that tracks go to, as the code calls them: the reference of the
/// part and the numbers of the pin's pads.
pub(crate) type Pins = HashMap<String, (String, Vec<String>)>;

/// Where in the code what is on a board by hand is said.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hand {
    /// Of the board's first segments and vias, which are those laid by hand.
    pub segments: Vec<Span>,
    pub vias: Vec<Span>,
    /// Of its zones, while it has the layers that the code says.
    pub zones: Vec<Span>,
    /// Of its areas without copper.
    pub keepouts: Vec<Span>,
    pub texts: Vec<Span>,
}

/// What a piece of copper is, to tell where it is too near to something.
struct Piece {
    net: usize,
    line: ([f64; 2], [f64; 2]),
    width: f64,
    layers: Vec<Layer>,
}

/// Puts the copper that `items` lay by hand on `board`, whose parts are
/// there already. A net's width is that of its route where a track has none,
/// and `usual` for a net without one.
pub(crate) fn lay(
    items: &[ast::BoardItem],
    pins: &Pins,
    plan: &Plan,
    usual: f64,
    board: &mut Board,
    warnings: &mut Vec<Diagnostic>,
) -> Hand {
    let mut hand = Hand::default();
    let mut laid: Vec<(Span, Vec<Piece>)> = Vec::new();
    // A line for a via may be about one that a track has where it changes
    // layers, and tells its size then.
    let sized = items.iter().filter_map(|item| match item {
        ast::BoardItem::Via(via) => Some((via.net.name.as_str(), point_of(&via.at), point_of(via.size.as_ref()?))),
        _ => None,
    });
    let sized: Vec<Sized<'_>> = sized.collect();
    for item in items {
        let before = [board.segments.len(), board.vias.len()];
        let done = match item {
            ast::BoardItem::Track(track) => {
                lay_track(track, pins, plan, usual, &sized, board, warnings).map(|pieces| (track.span, pieces))
            }
            ast::BoardItem::Via(via) => {
                let net = board.nets.iter().find(|net| net.name == via.net.name && net.index != 0);
                let at = point_of(&via.at);
                net.map(|net| net.index).map(|net| (via.span, vec![add_via(board, plan, &sized, at, net)]))
            }
            _ => continue,
        };
        if let Some((span, _)) = &done {
            hand.segments.extend(vec![*span; board.segments.len() - before[0]]);
            hand.vias.extend(vec![*span; board.vias.len() - before[1]]);
        }
        laid.extend(done);
    }
    // Only now all of it is there.
    for (span, pieces) in laid {
        let near = pieces.iter().filter_map(|piece| {
            let (what, gap) = nearest(board, piece.net, piece.line, piece.width, &piece.layers)?;
            let least = if what == Obstacle::Edge { cw_pcb::EDGE } else { plan.rules.clearance };
            // As much as KiCad overlooks, too.
            (gap < least - 1e-3).then_some((what, gap, least))
        });
        let Some((what, gap, least)) = near.min_by(|a, b| (a.1 - a.2).total_cmp(&(b.1 - b.2))) else {
            continue;
        };
        let what = match what {
            Obstacle::Pad { reference, number } if number.is_empty() => format!("`{reference}`"),
            Obstacle::Pad { reference, number } => format!("pad {number} of `{reference}`"),
            Obstacle::Net(net) => format!("the copper of `{}`", board.net_name(net)),
            Obstacle::Edge => "the edge of the board".to_string(),
        };
        let message = match gap <= 0.0 {
            true => format!("this copper is on {what}"),
            false => format!("this copper is {gap:.2} mm from {what}: it has to keep {least} mm"),
        };
        warnings.push(Diagnostic::warning(span, message));
    }
    hand
}

/// The net, the place, and the size and drill of a via.
type Sized<'a> = (&'a str, [f64; 2], [f64; 2]);

fn point_of(at: &[Value; 2]) -> [f64; 2] {
    at.each_ref().map(Value::length_mm)
}

fn add_via(board: &mut Board, plan: &Plan, sized: &[Sized<'_>], at: [f64; 2], net: usize) -> Piece {
    let here = |via: &&Sized<'_>| via.0 == board.net_name(net) && (via.1[0] - at[0]).hypot(via.1[1] - at[1]) < 1e-6;
    let [size, drill] =
        sized.iter().find(here).map_or([plan.rules.via_size, plan.rules.via_drill], |via| via.2);
    let layers = vec![Layer::Fcu, Layer::Bcu];
    // Two tracks may change sides at one place.
    if !board.vias.iter().any(|via| via.net == net && via.at == at) {
        board.vias.push(Via { at, size, drill, layers, net });
    }
    Piece { net, line: (at, at), width: size, layers: board.copper() }
}

/// A corner of a track on the board.
struct Place {
    at: [f64; 2],
    /// For a pin, its net and the one layer its pad is on, if not all.
    pad: Option<(usize, Option<Layer>)>,
}

/// Lays one track. `None` when it is left out, which a warning tells.
fn lay_track(
    track: &ast::Track,
    pins: &Pins,
    plan: &Plan,
    usual: f64,
    sized: &[Sized<'_>],
    board: &mut Board,
    warnings: &mut Vec<Diagnostic>,
) -> Option<Vec<Piece>> {
    let mut warn = |span: Span, message: String| warnings.push(Diagnostic::warning(span, message));
    let point = |corner: &ast::Corner| match &corner.at {
        Spot::Point(at) => Some(at.each_ref().map(|value| value.length_mm())),
        Spot::Pin(_) => None,
    };
    let mut places: Vec<Place> = Vec::new();
    for (index, corner) in track.corners.iter().enumerate() {
        let Spot::Pin(pin) = &corner.at else {
            places.push(Place { at: point(corner)?, pad: None });
            continue;
        };
        let (reference, numbers) = pins.get(&pin.name)?;
        let Some(part) = board.footprint_by_reference(reference) else {
            warn(pin.span, format!("`{reference}` is not placed: the track is left out"));
            return None;
        };
        // Of several pads of a pin the one next to where the track is.
        let beside = places.last().map(|place| place.at);
        let beside = beside.or_else(|| track.corners.get(index + 1).and_then(point));
        let far = |at: [f64; 2]| beside.map_or(0.0, |to| (at[0] - to[0]).hypot(at[1] - to[1]));
        let pads = part.pads.iter().filter(|pad| numbers.contains(&pad.number));
        let pads = pads.map(|pad| (part.pad_centre(pad), pad));
        let Some((at, pad)) = pads.min_by(|a, b| far(a.0).total_cmp(&far(b.0))) else {
            warn(pin.span, format!("`{}` has no pad: the track is left out", pin.name));
            return None;
        };
        // To the nanometre, as KiCad has it.
        let at = at.map(|value| (value * 1e6).round() / 1e6);
        let layer = pad.layers.first().copied().filter(|_| pad.drill.is_none());
        places.push(Place { at, pad: Some((pad.net, layer)) });
    }

    let named = track.net.as_ref();
    let net = match named {
        Some(name) => board.nets.iter().find(|net| net.name == name.name).map(|net| net.index),
        None => places.iter().find_map(|place| place.pad).map(|pad| pad.0),
    }?;
    for (corner, place) in track.corners.iter().zip(&places) {
        if let (Spot::Pin(pin), Some((other, _))) = (&corner.at, place.pad)
            && (other != net || net == 0)
        {
            let is = match other {
                0 => "is not connected".to_string(),
                other => format!("is on `{}`, not on `{}`", board.net_name(other), board.net_name(net)),
            };
            warn(pin.span, format!("`{}` {is}: the track is left out", pin.name));
            return None;
        }
    }

    // The layer from each corner on.
    let copper = board.copper();
    let mut layers: Vec<Layer> = Vec::new();
    for (corner, place) in track.corners.iter().zip(&places) {
        let stated = match &corner.layer {
            Some(name) => match side(&name.name).filter(|layer| copper.contains(layer)) {
                Some(layer) => Some(layer),
                None => {
                    let there: Vec<String> =
                        copper.iter().map(|layer| format!("`{}`", layer_name(*layer))).collect();
                    let there = there.join(", ");
                    warn(name.span, format!("there is no layer `{}`: this board has {there}", name.name));
                    return None;
                }
            },
            None => None,
        };
        let own = place.pad.and_then(|pad| pad.1);
        let before = layers.last().copied().or(own).unwrap_or(Layer::Fcu);
        layers.push(stated.unwrap_or(before));
    }

    let stated = track.width.as_ref().map(|width| width.length_mm()).filter(|width| *width > 0.0);
    let order = plan.orders.iter().find(|order| order.net == net);
    let pair = plan.pairs.iter().find(|pair| pair.nets.contains(&net)).map(|pair| pair.width);
    let usual = |layer: Layer| order.map(|order| order.width_on(layer)).or(pair).unwrap_or(usual);
    // An impedance is lost where the width or the plane is another.
    if let Some(order) = order.filter(|order| !order.on.is_empty()) {
        let used = &layers[..layers.len() - 1];
        if let Some(layer) = used.iter().find(|layer| order.on.iter().all(|on| on.0 != **layer)) {
            let layer = layer_name(*layer);
            warn(track.span, format!("no plane is next to this net on `{layer}`: it has not its impedance there"));
        } else if let Some((width, layer)) = stated.and_then(|width| {
            let off = |layer: &&Layer| (width / order.width_on(**layer) - 1.0).abs() > 0.1;
            used.iter().find(off).map(|layer| (order.width_on(*layer), layer))
        }) {
            let layer = layer_name(*layer);
            warn(track.span, format!("for its impedance this has to be {width:.3} mm wide on `{layer}`"));
        }
    }
    let mut pieces = Vec::new();
    for (index, place) in places.iter().enumerate() {
        let own = place.pad.and_then(|pad| pad.1);
        let comes = if index > 0 { Some(layers[index - 1]) } else { own };
        let changes = comes.is_some_and(|comes| comes != layers[index]);
        if changes {
            pieces.push(add_via(board, plan, sized, place.at, net));
        }
        if let (Some(own), Some(comes), false) = (own, comes, changes)
            && own != comes
        {
            let (own, comes) = (layer_name(own), layer_name(comes));
            warn(
                track.corners[index].span,
                format!("the pad is on `{own}`, and the track gets there on `{comes}`: add `on {own}`"),
            );
        }
        let Some(next) = places.get(index + 1).filter(|next| next.at != place.at) else { continue };
        let layer = layers[index];
        let width = stated.unwrap_or_else(|| usual(layer));
        board.segments.push(Segment { start: place.at, end: next.at, width, layer, net });
        pieces.push(Piece { net, line: (place.at, next.at), width, layers: vec![layer] });
    }
    Some(pieces)
}
