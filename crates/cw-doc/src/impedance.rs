//! From the impedance that the code asks for to widths: what the board is
//! made of, which planes are next to a net, and what that needs of its
//! tracks.

use cw_lang::ast;
use cw_lang::units::Value;
use cw_lang::{Diagnostic, Span};
use cw_pcb::{Board, Layer, Line, Plan, Sheet, Stackup, stackup};

use crate::elaborate::did_you_mean;
use crate::lower::layer_name;

/// What is asked of a net, or of the two of a pair.
#[derive(Debug, Clone)]
pub(crate) struct Ask {
    pub nets: Vec<usize>,
    pub ohms: f64,
    /// What the code says of a pair besides.
    pub width: Option<f64>,
    pub gap: Option<f64>,
    pub span: Span,
}

/// An impedance that the code asks for, and what gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct Impedance {
    /// One net, or the two of a pair.
    pub nets: Vec<String>,
    pub ohms: f64,
    /// What its tracks are on each layer that it may be on: how wide, how
    /// far apart, and the impedance that this has.
    pub on: Vec<(Layer, f64, Option<f64>, f64)>,
    pub span: Span,
}

/// Less than this most makers do not do, in millimetres.
const FINEST: f64 = 0.09;
/// How much an impedance may be off before that is told: what makers hold.
const OFF: f64 = 0.1;

/// The stackup that the code names or writes down.
pub(crate) fn stackup(said: &ast::Stackup, warnings: &mut Vec<Diagnostic>) -> Option<Stackup> {
    let mut warn = |span: Span, message: String| warnings.push(Diagnostic::warning(span, message));
    if let Some(file) = &said.file {
        return match crate::stackups::read(file) {
            Ok((_, stackup)) => Some(stackup),
            Err(why) => {
                warn(said.span, format!("{}: {why}", file.path.display()));
                None
            }
        };
    }
    if let Some(name) = &said.name {
        let found = stackup::known(&name.name);
        if found.is_none() {
            let known = cw_pcb::STACKUPS.iter().map(|known| known.name.to_string()).collect();
            let hint = did_you_mean(&name.name.to_lowercase(), known);
            warn(name.span, format!("there is no stackup `{}`{hint}. One of your own is a file `stackups/{}.toml`", name.name, cw_lang::stackups::plain(&name.name)));
        }
        return found.map(stackup::Known::stackup);
    }
    if said.sheets.is_empty() {
        return None;
    }
    let (mut copper, mut between, mut open) = (Vec::new(), Vec::new(), Vec::new());
    let mut sound = true;
    for sheet in &said.sheets {
        let thickness = sheet.thickness.length_mm();
        let er = sheet.er.as_ref().map_or(4.4, Value::scaled);
        if thickness <= 0.0 || er < 1.0 {
            warn(sheet.span, "a sheet has a thickness, and a constant of at least 1".into());
            return None;
        }
        if sheet.kind.name != "copper" {
            open.push(Sheet { core: sheet.kind.name == "core", thickness, er });
            continue;
        }
        if !copper.is_empty() {
            sound &= !open.is_empty();
            between.extend(Sheet::joined(&std::mem::take(&mut open)));
        }
        sound &= open.is_empty();
        copper.push(thickness);
    }
    if !sound || !open.is_empty() || copper.len() < 2 || copper.len() % 2 != 0 {
        let message = "a stackup begins and ends with `copper`, has an even number of these, and \
                       `prepreg` or `core` between each two";
        warn(said.span, message.into());
        return None;
    }
    Some(Stackup::new(copper, between))
}

/// Gives the nets the widths that what is asked for needs, in each of
/// `plans`. The board has its planes and its parts.
pub(crate) fn fit(
    asks: &[Ask],
    board: &Board,
    gap: f64,
    plans: [&mut Plan; 2],
    warnings: &mut Vec<Diagnostic>,
) -> Vec<Impedance> {
    let Some(first) = asks.first() else { return Vec::new() };
    let mut said: Vec<Diagnostic> = Vec::new();
    // Of several nets in one line it is told once.
    let mut warn = |span: Span, message: String| {
        if !said.iter().any(|one| one.span == span) {
            said.push(Diagnostic::warning(span, message));
        }
    };
    let Some(stack) = board.stack() else {
        let message = format!(
            "say what the board is made of for its impedance, as `stackup {{ … }}`: there is no usual \
             one of {} layers",
            board.copper().len()
        );
        warnings.push(Diagnostic::warning(first.span, message));
        return Vec::new();
    };
    if board.stackup.is_none() {
        let message = format!(
            "the impedance is worked out for `stackup {}`: write that, or the one that the board is \
             made with, in the `board`",
            stack.name
        );
        warnings.push(Diagnostic::warning(first.span, message));
    }

    let copper = board.copper();
    let mut found = Vec::new();
    let mut widths: Vec<(usize, Vec<(Layer, f64)>)> = Vec::new();
    let mut pairs: Vec<([usize; 2], f64, f64, Vec<Layer>)> = Vec::new();
    for ask in asks {
        let name = |net: usize| board.net_name(net).to_string();
        let pads: Vec<_> = board.pads().filter(|(_, pad)| ask.nets.contains(&pad.net)).collect();
        if pads.is_empty() {
            continue;
        }
        let at: Vec<[f64; 2]> = pads.iter().map(|(part, pad)| part.pad_centre(pad)).collect();
        // What is around it on a layer, where there is a plane next to that.
        let line = |layer: Layer| {
            let planes = board.planes_beside(layer, &at);
            let own = board.zones.iter().filter(|zone| {
                zone.layer == layer && !ask.nets.contains(&zone.net) && at.iter().all(|at| zone.has(*at))
            });
            let beside = own.map(|zone| zone.clearance).reduce(f64::min);
            Line::new(&stack, &copper, layer, planes, beside)
        };
        let lines: Vec<(Layer, Line)> =
            copper.iter().filter_map(|layer| Some((*layer, line(*layer)?))).collect();
        // The layers it has to be on, for pads that are on one only.
        let mut held: Vec<Layer> = Vec::new();
        for (_, pad) in pads.iter().filter(|(_, pad)| pad.drill.is_none()) {
            held.extend(pad.layers.first().filter(|layer| !held.contains(layer)));
        }
        let main = held.first().or(lines.first().map(|line| &line.0)).copied().unwrap_or(Layer::Fcu);
        let missing = held.iter().chain([&main]).find(|layer| lines.iter().all(|line| line.0 != **layer));
        if let Some(layer) = missing {
            let next = match copper.len() {
                2 if *layer == Layer::Fcu => "plane GND on bottom".to_string(),
                2 => "plane GND on top".to_string(),
                count if *layer == Layer::Fcu || count < 4 => "plane GND on inner1".to_string(),
                count => format!("plane GND on inner{}", count - 2),
            };
            let message = format!(
                "no plane is next to all of `{}` on `{}`, so it has no impedance of its own: add one, \
                 as `{next}`",
                name(ask.nets[0]),
                layer_name(*layer)
            );
            warn(ask.span, message);
            continue;
        }

        let Some((_, line)) = lines.iter().find(|line| line.0 == main) else { continue };
        let mut on: Vec<(Layer, f64, Option<f64>, f64)> = Vec::new();
        if let [first, second] = ask.nets[..] {
            // As close as it may be, unless the width is given.
            let (width, gap) = match (ask.width, ask.gap) {
                (Some(width), Some(gap)) => (Some(width), Some(gap)),
                (Some(width), None) => (Some(width), line.gap_for(ask.ohms, width)),
                (None, gap_said) => {
                    let gap = gap_said.unwrap_or(gap);
                    (line.width_for(ask.ohms, Some(gap)), Some(gap))
                }
            };
            let Some((width, gap)) = width.zip(gap) else {
                let what = if ask.width.is_some() { "gap" } else { "width" };
                warn(ask.span, format!("no {what} gives {} ohm on this stackup", ask.ohms));
                continue;
            };
            let here = line.pair(width, gap);
            for (layer, line) in &lines {
                // It keeps its width: only layers that are alike do.
                let ohms = line.pair(width, gap);
                if (ohms / here - 1.0).abs() < 0.02 {
                    on.push((*layer, width, Some(gap), ohms));
                }
            }
            pairs.push(([first, second], width, gap, on.iter().map(|on| on.0).collect()));
        } else {
            for (layer, line) in &lines {
                if let Some(width) = line.width_for(ask.ohms, None) {
                    on.push((*layer, width, None, line.single(width)));
                }
            }
            if !on.iter().any(|on| on.0 == main) {
                warn(ask.span, format!("no width gives {} ohm on this stackup", ask.ohms));
                continue;
            }
            widths.push((ask.nets[0], on.iter().map(|on| (on.0, on.1)).collect()));
        }
        // The one that counts comes first.
        on.sort_by_key(|on| on.0 != main);
        let (_, width, gap, ohms) = on[0];
        if (ohms / ask.ohms - 1.0).abs() > OFF {
            warn(ask.span, format!("this has {ohms:.0} ohm, not {}: leave out the width or the gap", ask.ohms));
        } else if width < FINEST || gap.is_some_and(|gap| gap < FINEST) {
            let size = gap.map_or(width, |gap| gap.min(width));
            let message = format!(
                "{} ohm needs {size:.3} mm here, which is finer than most makers do: take a stackup with \
                 more between the layers",
                ask.ohms
            );
            warn(ask.span, message);
        }
        found.push(Impedance { nets: ask.nets.iter().map(|net| name(*net)).collect(), ohms: ask.ohms, on, span: ask.span });
    }
    for plan in plans {
        for (net, on) in &widths {
            for order in plan.orders.iter_mut().filter(|order| order.net == *net) {
                let held = found_main(&found, board.net_name(*net));
                order.width = held.unwrap_or(on[0].1);
                order.on.clone_from(on);
            }
        }
        for (nets, width, gap, on) in &pairs {
            for pair in plan.pairs.iter_mut().filter(|pair| pair.nets == *nets) {
                (pair.width, pair.gap) = (*width, *gap);
                pair.on.clone_from(on);
            }
        }
    }
    warnings.extend(said);
    found
}

/// How wide the track of a net is where its pads are.
fn found_main(found: &[Impedance], net: &str) -> Option<f64> {
    found.iter().find(|one| one.nets == [net]).map(|one| one.on[0].1)
}
