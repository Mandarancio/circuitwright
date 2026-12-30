//! Making the places of the parts in one use of a circuit those of all: they
//! go from the board into the circuit, as its layout.

use std::collections::BTreeMap;

use cw_doc::{Block, Shift};
use cw_lang::ast::{BoardItem, Ident, Spot};
use cw_lang::units::Value;
use cw_pcb::{Board, Layer};

use crate::edit::{self, Editor};

/// The name within the use of a circuit at `path`.
fn within<'a>(name: &'a str, path: &str) -> Option<&'a str> {
    name.strip_prefix(path)?.strip_prefix('.')
}

/// Whether a layout can be made of where the parts of `block` are.
pub fn can(block: &Block, board: &Board) -> bool {
    !block.laid_out && block.parts.iter().any(|part| board.footprint_by_reference(part).is_some())
}

/// Gives the circuit of `block` a layout, which is how its parts are now on
/// the board, and places the block with it. So are the other uses of the
/// circuit that have parts on the board, each where the same part of it is.
/// `paths` are the names of the parts in the code.
pub fn make_layout(
    code: &mut Editor,
    block: &Block,
    blocks: &[Block],
    paths: &BTreeMap<String, String>,
    board: &Board,
) -> bool {
    // What is around the first of its parts that is on the board.
    let on = |reference: &String| Some((board.footprint_by_reference(reference)?, paths.get(reference)?));
    let parts: Vec<_> = block.parts.iter().filter_map(on).collect();
    let Some((first, first_path)) = parts.first() else { return false };
    let flipped = first.layer == Layer::Bcu;
    let shift = Shift { at: first.at, rotation: 0.0, flipped };
    let mut lines = Vec::new();
    for (part, path) in &parts {
        let Some(name) = within(path, &block.path) else { continue };
        let side = shift.side(part.layer);
        lines.push(edit::place(name, shift.back(part.at), shift.turn_back(part.rotation), side));
    }

    // The names of its parts and the copper that is only about it go along.
    let of = |name: &Ident| within(&name.name, &block.path).map(str::to_string);
    let supply = |name: &Ident| (!name.name.contains('.')).then(|| name.name.clone());
    let place = |at: &[Value; 2]| shift.back(at.each_ref().map(Value::length_mm));
    let layer = |name: &Ident| {
        let known = match name.name.as_str() {
            "top" | "front" => Some(Layer::Fcu),
            "bottom" | "back" => Some(Layer::Bcu),
            other => Layer::from_name(other),
        };
        known.map_or(name.name.clone(), |known| edit::layer(shift.side(known)))
    };
    for item in code.items() {
        let line = match item {
            BoardItem::Label(label) => {
                let Some(name) = of(&label.part) else { continue };
                let size = label.size.as_ref().map_or(cw_pcb::board::LETTERS, Value::length_mm);
                let turn = label.rot.as_ref().map_or(0.0, Value::scaled);
                let by = |at: &[Value; 2]| Shift { at: [0.0; 2], ..shift }.back(at.each_ref().map(Value::length_mm));
                match (&label.at, label.shown) {
                    (_, false) => edit::label(&name, None),
                    (Some(at), true) => edit::label(&name, Some((by(at), shift.turn_back(turn), size))),
                    // Only turned or sized: as it is written.
                    (None, true) => code.code(label.span).replacen(&label.part.name, &name, 1),
                }
            }
            BoardItem::Via(via) => {
                let Some(name) = of(&via.net) else { continue };
                let size = via.size.as_ref().map(|size| size.each_ref().map(Value::length_mm));
                edit::via(&name, place(&via.at), size)
            }
            BoardItem::Track(track) => {
                let pins = track.corners.iter().filter_map(|corner| match &corner.at {
                    Spot::Pin(pin) => Some(pin),
                    Spot::Point(_) => None,
                });
                let pins: Vec<Option<String>> = pins.map(of).collect();
                let net = track.net.as_ref().map(|net| of(net).or(supply(net).filter(|_| !pins.is_empty())));
                if pins.iter().any(Option::is_none) || net == Some(None) || (pins.is_empty() && net.is_none()) {
                    continue;
                }
                let mut line = "track".to_string();
                if let Some(net) = net.flatten() {
                    line += &format!(" {net}");
                }
                for (index, corner) in track.corners.iter().enumerate() {
                    if index > 0 {
                        line += " to";
                    }
                    line += &match &corner.at {
                        Spot::Pin(pin) => format!(" {}", of(pin).unwrap_or_default()),
                        Spot::Point(at) => format!(" {}", edit::point(place(at))),
                    };
                    if let Some(on) = &corner.layer {
                        line += &format!(" on {}", layer(on));
                    }
                }
                if let Some(width) = &track.width {
                    line += &format!(" width {}mm", edit::number(width.length_mm()));
                }
                line
            }
            _ => continue,
        };
        lines.push(line);
    }
    code.lay_out(block.written, &lines);

    let name = within(first_path, &block.path).unwrap_or_default();
    let own_turn = shift.turn_back(first.rotation);
    for other in blocks.iter().filter(|other| other.written == block.written && other.put.is_none()) {
        let path = format!("{}.{name}", other.path);
        let part = paths.iter().find(|one| *one.1 == path).and_then(|one| board.footprint_by_reference(one.0));
        let Some(part) = part else { continue };
        // Where the layout has to be for this part to stay where it is.
        let flipped = part.layer == Layer::Bcu;
        let own = if flipped { -own_turn } else { own_turn };
        let turn = (part.rotation - own).rem_euclid(360.0);
        code.take_off(&other.path);
        code.place(&other.path, part.at, turn, part.layer);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pads(code: &str) -> Vec<(String, [i64; 2], Vec<Layer>)> {
        let lowered = made(code);
        let board = lowered.board.unwrap();
        let mut all: Vec<_> = board
            .pads()
            .map(|(part, pad)| {
                let at = part.pad_centre(pad).map(|value| (value * 1e4).round() as i64);
                (format!("{}.{}", part.reference, pad.number), at, pad.layers.clone())
            })
            .collect();
        all.sort_by(|a, b| a.0.cmp(&b.0));
        all
    }

    fn made(code: &str) -> cw_doc::Lowered {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}\n{code}");
        let lowered = cw_doc::lower_unrouted(&document).unwrap();
        assert!(lowered.warnings.is_empty(), "{:?}\n{code}", lowered.warnings);
        lowered
    }

    #[test]
    fn nothing_moves_when_a_layout_is_made() {
        for (side, turn) in [("top", 0), ("top", 90), ("bottom", 0), ("bottom", 90), ("bottom", 30)] {
            let code = format!(
                "circuit f {{\n    input in\n    R1, R2 = 1k\n    in -- R1 -- mid -- R2 -- GND\n}}\nVCC = 5V\n\
                 A1, A2 = f {{ in = VCC }}\nboard {{\n    size 90, 90\n    \
                 place A1.R1 at 30, 30 on {side} rotated {turn}\n    \
                 place A1.R2 at 36, 33 on {side} rotated 45\n    label A1.R2 at 3, 1 rotated 90\n    \
                 via A1.mid at 33, 30\n    place A2.R1 at 60, 60 on bottom rotated 90\n}}\n"
            );
            let lowered = made(&code);
            let (document, ..) = cw_lang::parse(&code);
            let texts = [code.as_str()];
            let mut editor = Editor::new(&document, &texts);
            let board = lowered.board.as_ref().unwrap();
            assert!(can(&lowered.blocks[0], board));
            assert!(make_layout(&mut editor, &lowered.blocks[0], &lowered.blocks, &lowered.paths, board));
            let after = editor.finish().remove(0).1;
            assert!(!after.contains("place A1.") && !after.contains("place A2."), "{after}");
            let (was, is) = (pads(&code), pads(&after));
            // The other use has all of its parts now.
            assert_eq!((was.len(), is.len()), (6, 8));
            for pad in &was {
                assert!(is.contains(pad), "{pad:?} of\n{after}\nis not in {is:?}");
            }
            let again = made(&after);
            let (now, then) = (again.board.unwrap(), lowered.board.unwrap());
            assert_eq!(now.vias.len(), 2);
            assert!(now.vias.iter().any(|via| via.at == then.vias[0].at));
            let label = |board: &Board| board.labels.iter().find(|label| label.part == "A1_R2").cloned();
            assert_eq!(label(&now), label(&then));
        }
    }
}
