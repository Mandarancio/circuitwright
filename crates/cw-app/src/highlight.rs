//! What every view points out: the part picked in one of them, or what the
//! cursor is on in the code.

use std::collections::{BTreeSet, HashSet};

use cw_core::geometry::Point;
use cw_core::schematic::{Item, Schematic};
use cw_lsp::Focus;
use cw_netlist::Netlist;
use cw_pcb::{Board, Footprint, Layer, Pad};
use cw_view3d::{Lit, Triangle};
use uuid::Uuid;

use crate::theme;

/// A net as the views need it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Highlight {
    /// Parts, by reference.
    pub parts: BTreeSet<String>,
    /// Pins on their own, by the part's reference and their number.
    pub pins: BTreeSet<(String, String)>,
    /// Nets, by name.
    pub nets: BTreeSet<String>,
    /// The wires, junctions and labels of the nets on the sheet.
    items: HashSet<Uuid>,
    /// Those of the net that was clicked, whose pieces are tied together.
    tied: HashSet<Uuid>,
    /// The pins, those of the nets included, by the symbol.
    ends: HashSet<(Uuid, String)>,
}

impl Highlight {
    /// What `focus` is on a sheet, with the part `selected`. A pin brings
    /// the net it is on.
    pub fn new(
        focus: &Focus,
        selected: Option<&str>,
        netlist: &Netlist,
    ) -> Self {
        let mut lit = Self {
            parts: focus.parts.iter().cloned().chain(selected.map(String::from)).collect(),
            pins: focus.pins.clone(),
            nets: focus.nets.clone(),
            ..Self::default()
        };
        if lit.pins.is_empty() && lit.nets.is_empty() {
            return lit;
        }
        let references: std::collections::HashMap<Uuid, String> = netlist
            .symbols
            .iter()
            .map(|symbol| (symbol.uuid, cw_thermal::reference_of(symbol)))
            .collect();
        for net in &netlist.nets {
            let pointed = net.pins.iter().any(|pin| {
                let part = references.get(&pin.symbol).cloned().unwrap_or_default();
                lit.pins.contains(&(part, pin.number.clone()))
            });
            if pointed || lit.nets.contains(&net.name) {
                lit.nets.insert(net.name.clone());
                lit.items.extend(&net.items);
                lit.ends.extend(net.pins.iter().map(|pin| (pin.symbol, pin.number.clone())));
            }
        }
        // One that nothing is connected to is on no net.
        for (uuid, part) in &references {
            let own = lit.pins.iter().filter(|pin| pin.0 == *part);
            lit.ends.extend(own.map(|pin| (*uuid, pin.1.clone())));
        }
        lit
    }

    pub fn is_empty(&self) -> bool {
        self.parts.is_empty() && self.pins.is_empty() && self.nets.is_empty()
    }

    /// What to call it: the parts, or the nets that have a name.
    pub fn label(&self) -> Option<String> {
        const MOST: usize = 4;
        let pins = self.pins.iter().map(|(part, pin)| format!("{part}.{pin}"));
        let mut names: Vec<String> = self.parts.iter().cloned().chain(pins).collect();
        let nets = self.nets.iter().filter(|net| Uuid::parse_str(net).is_err());
        names.extend(nets.map(|net| format!("net {net}")));
        let more = names.len().saturating_sub(MOST);
        names.truncate(MOST);
        let more = if more > 0 { format!(" and {more} more") } else { String::new() };
        (!names.is_empty()).then(|| names.join(", ") + more.as_str())
    }

    /// The same with the net `name`, which was clicked.
    pub fn with_net(focus: &Focus, selected: Option<&str>, name: &str, netlist: &Netlist) -> Self {
        let mut focus = focus.clone();
        focus.nets.insert(name.to_string());
        let mut lit = Self::new(&focus, selected, netlist);
        let net = netlist.nets.iter().find(|net| net.name == name);
        lit.tied = net.map(|net| net.items.iter().copied().collect()).unwrap_or_default();
        lit
    }

    /// The lines that tie the pieces of the clicked net together on a sheet:
    /// from name to name, as short as they can be, for no wire joins them.
    pub fn ties(&self, schematic: &Schematic) -> Vec<(Point, Point)> {
        if self.tied.is_empty() {
            return Vec::new();
        }
        let mut names = Vec::new();
        let mut points = Vec::new();
        let mut wires = Vec::new();
        for item in &schematic.items {
            match item {
                Item::Label(label) if self.tied.contains(&label.uuid) => names.push(label.at),
                Item::Junction(dot) if self.tied.contains(&dot.uuid) => points.push(dot.at),
                Item::Wire(wire) if self.tied.contains(&wire.uuid) => {
                    points.extend(&wire.points);
                    wires.extend(wire.points.windows(2).map(|ends| (ends[0], ends[1])));
                }
                _ => {}
            }
        }
        // The piece of each point, by the number of one of its points.
        let count = names.len();
        names.append(&mut points);
        let points = names;
        let mut piece: Vec<usize> = (0..points.len()).collect();
        let join = |piece: &mut Vec<usize>, a: usize, b: usize| {
            let (from, to) = (piece[a], piece[b]);
            piece.iter_mut().filter(|of| **of == from).for_each(|of| *of = to);
        };
        for wire in wires {
            let on: Vec<usize> = (0..points.len()).filter(|i| on_line(points[*i], wire)).collect();
            on.windows(2).for_each(|two| join(&mut piece, two[0], two[1]));
        }
        let mut pairs: Vec<(f64, usize, usize)> = (0..count)
            .flat_map(|a| (0..a).map(move |b| (a, b)))
            .map(|(a, b)| (distance(points[a], points[b]), a, b))
            .collect();
        pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut ties = Vec::new();
        for (length, a, b) in pairs {
            if piece[a] != piece[b] {
                join(&mut piece, a, b);
                if length > NEAR {
                    ties.push((points[a], points[b]));
                }
            }
        }
        ties
    }

    /// Whether a wire, a junction or a label of the sheet is part of it.
    pub fn has_item(&self, item: Uuid) -> bool {
        self.items.contains(&item)
    }

    /// Whether a pin of a symbol on the sheet is.
    pub fn has_pin(&self, symbol: Uuid, number: &str) -> bool {
        !self.ends.is_empty() && self.ends.contains(&(symbol, number.to_string()))
    }

    /// Whether the net `number` of a board is.
    pub fn has_net(&self, board: &Board, number: usize) -> bool {
        number != 0 && !self.nets.is_empty() && self.nets.contains(board.net_name(number))
    }

    /// Whether a pad of a board is.
    pub fn has_pad(&self, board: &Board, footprint: &Footprint, pad: &Pad) -> bool {
        self.has_net(board, pad.net)
            || self.pins.iter().any(|(part, pin)| *part == footprint.reference && *pin == pad.number)
    }

    /// The same for the 3D model of `board`, whose copper lies between the
    /// heights `low` and `high`: the parts by name, and the copper drawn
    /// over the model's own, for that is in one piece.
    pub fn in_3d(&self, board: Option<&Board>, (low, high): (f32, f32)) -> Lit {
        /// How far over the copper, for no part of it to show through.
        const OVER: f32 = 0.04;
        /// How far beyond its edges, to be told from copper as yellow.
        const WIDER: f64 = 0.15;
        let [r, g, b, _] = theme::PICKED.to_array();
        let colour = [r, g, b];
        let parts = self.parts.iter().cloned().collect();
        let mut lit = Lit { parts, extra: Vec::new(), colour };
        let Some(board) = board.filter(|_| !(self.nets.is_empty() && self.pins.is_empty())) else {
            return lit;
        };
        let mut face = |corners: [[f64; 2]; 4], layers: &[Layer]| {
            let heights = [(Layer::Fcu, high + OVER), (Layer::Bcu, low - OVER)];
            for (_, y) in heights.into_iter().filter(|(layer, _)| layers.contains(layer)) {
                let [a, b, c, d] = corners.map(|[x, z]| glam::vec3(x as f32, y, z as f32));
                lit.extra.extend([[a, b, c], [a, c, d]].map(|corners| Triangle { corners, colour }));
            }
        };
        for track in board.segments.iter().filter(|track| self.has_net(board, track.net)) {
            let along = [track.end[0] - track.start[0], track.end[1] - track.start[1]];
            let length = along[0].hypot(along[1]);
            if length == 0.0 {
                continue;
            }
            let [x, y] = along.map(|v| v / length * (track.width / 2.0 + WIDER));
            let ([ax, ay], [bx, by]) = (track.start, track.end);
            // A little beyond its ends, for bends to have no gap.
            let corners = [
                [ax - x - y, ay - y + x],
                [bx + x - y, by + y + x],
                [bx + x + y, by + y - x],
                [ax - x + y, ay - y - x],
            ];
            face(corners, &[track.layer]);
        }
        for footprint in &board.footprints {
            for pad in footprint.pads.iter().filter(|pad| self.has_pad(board, footprint, pad)) {
                let centre = footprint.pad_centre(pad);
                let mut pad = pad.clone();
                pad.size = pad.size.map(|size| size + 2.0 * WIDER);
                let corners = pad.corners().map(|[x, y]| [centre[0] + x, centre[1] + y]);
                face(corners, &pad.layers);
            }
        }
        lit
    }
}

/// Points no further apart, in millimetres, are one.
const NEAR: f64 = 0.01;

fn distance(a: Point, b: Point) -> f64 {
    (a.x.0 - b.x.0).hypot(a.y.0 - b.y.0)
}

/// Whether `point` is on the straight line between the two others.
fn on_line(point: Point, (a, b): (Point, Point)) -> bool {
    distance(a, point) + distance(point, b) - distance(a, b) < NEAR * NEAR
}

#[cfg(test)]
mod tests {
    use super::*;
    use cw_core::geometry::{Degrees, Millimetres};
    use cw_core::schematic::{Label, LabelKind, Wire};

    fn lit(code: &str, focus: Focus) -> (cw_doc::Lowered, Highlight) {
        let (document, problems, _) = cw_lang::parse(code);
        assert!(problems.is_empty(), "{problems:?}");
        let lowered = cw_doc::lower(&document).unwrap();
        let lit = Highlight::new(&focus, None, &lowered.netlist);
        (lowered, lit)
    }

    const CODE: &str = "VCC = 5V\nR1, R2 = 1k\nVCC -- R1 -- mid -- R2 -- GND\n\
                        board { place R1 at 5, 5\nplace R2 at 12, 5\nroute all 0.3mm }\n";

    #[test]
    fn a_net_is_its_wires_its_pins_its_pads_and_its_tracks() {
        let focus = Focus { nets: ["mid".to_string()].into(), ..Focus::default() };
        let (lowered, lit) = lit(CODE, focus);
        let wires = lowered.schematic.items.iter().filter(|item| {
            matches!(item, Item::Wire(wire) if lit.has_item(wire.uuid))
        });
        assert!(wires.count() >= 1);
        assert_eq!(lit.ends.len(), 2);
        let board = lowered.board.as_ref().unwrap();
        let pads: usize = board
            .footprints
            .iter()
            .map(|f| f.pads.iter().filter(|pad| lit.has_pad(board, f, pad)).count())
            .sum();
        assert_eq!(pads, 2);
        let tracks = board.segments.iter().filter(|track| lit.has_net(board, track.net)).count();
        let shown = lit.in_3d(Some(board), (0.0, 1.6));
        assert!(tracks > 0 && shown.extra.len() == 2 * (tracks + pads), "{}", shown.extra.len());
        assert_eq!(lit.label().unwrap(), "net mid");
    }

    #[test]
    fn a_clicked_net_ties_its_pieces_together_once() {
        let code = "VCC = 5V\nR1, R2, R3 = 1k\nVCC -- (R1.1, R2.1, R3.1)\n\
                    GND -- (R1.2, R2.2, R3.2)\n";
        let (lowered, plain) = lit(code, Focus::default());
        assert!(plain.ties(&lowered.schematic).is_empty());
        let mut sheet = lowered.schematic.clone();
        // Three names: one apart, and two on one wire.
        sheet.items.clear();
        let at = |x: f64, y: f64| Point { x: Millimetres(x), y: Millimetres(y) };
        let name = |at| Label {
            uuid: Uuid::new_v4(),
            kind: LabelKind::Global,
            text: "far".into(),
            at,
            rotation: Degrees(0.0),
            scope: String::new(),
        };
        for point in [at(0.0, 0.0), at(10.0, 0.0), at(50.0, 0.0)] {
            sheet.items.push(Item::Label(name(point)));
        }
        let ends = vec![at(-5.0, 0.0), at(10.0, 0.0)];
        sheet.items.push(Item::Wire(Wire { uuid: Uuid::new_v4(), points: ends }));
        let netlist = cw_netlist::resolve(&sheet, &[]);
        let lit = Highlight::with_net(&Focus::default(), None, "far", &netlist);
        assert_eq!(lit.ties(&sheet), [(at(50.0, 0.0), at(10.0, 0.0))]);
        assert_eq!(lit.label().unwrap(), "net far");
        let other = Highlight::with_net(&Focus::default(), None, "gone", &netlist);
        assert!(other.ties(&sheet).is_empty());
    }

    #[test]
    fn a_pin_brings_its_net_and_a_part_only_itself() {
        let focus = Focus { pins: [("R2".into(), "1".into())].into(), ..Focus::default() };
        let (_, pin) = lit(CODE, focus);
        assert_eq!((pin.nets.len(), pin.ends.len()), (1, 2));
        let focus = Focus { parts: ["R2".into()].into(), ..Focus::default() };
        let (lowered, part) = lit(CODE, focus);
        assert!(part.nets.is_empty() && part.items.is_empty());
        assert_eq!(part.in_3d(lowered.board.as_ref(), (0.0, 1.6)).parts, ["R2"]);
    }
}
