//! The board data model: what a `.kicad_pcb` is made of, in millimetres.

/// A copper layer of the board, in the order they lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Hash)]
pub enum Layer {
    #[default]
    Fcu,
    /// A layer inside the board, counted from 1 at the top.
    Inner(u8),
    Bcu,
}

/// The most layers inside a board that KiCad has.
pub const MOST_INNER: u8 = 30;

impl Layer {
    /// The KiCad name of the layer, as it appears in a `.kicad_pcb`.
    pub fn name(self) -> &'static str {
        match self {
            Layer::Fcu => "F.Cu",
            Layer::Inner(number) => {
                const NAMES: [&str; MOST_INNER as usize] = [
                    "In1.Cu", "In2.Cu", "In3.Cu", "In4.Cu", "In5.Cu", "In6.Cu", "In7.Cu",
                    "In8.Cu", "In9.Cu", "In10.Cu", "In11.Cu", "In12.Cu", "In13.Cu", "In14.Cu",
                    "In15.Cu", "In16.Cu", "In17.Cu", "In18.Cu", "In19.Cu", "In20.Cu", "In21.Cu",
                    "In22.Cu", "In23.Cu", "In24.Cu", "In25.Cu", "In26.Cu", "In27.Cu", "In28.Cu",
                    "In29.Cu", "In30.Cu",
                ];
                NAMES[usize::from(number.clamp(1, MOST_INNER)) - 1]
            }
            Layer::Bcu => "B.Cu",
        }
    }

    /// The layer a KiCad layer name denotes, if it is a copper layer.
    pub fn from_name(name: &str) -> Option<Layer> {
        match name {
            "F.Cu" => Some(Layer::Fcu),
            "B.Cu" => Some(Layer::Bcu),
            _ => {
                let number = name.strip_prefix("In")?.strip_suffix(".Cu")?.parse().ok()?;
                (1..=MOST_INNER).contains(&number).then_some(Layer::Inner(number))
            }
        }
    }

    /// The copper of a board with `count` layers, from the top.
    pub fn stack(count: usize) -> Vec<Layer> {
        let inner = (1..=count.saturating_sub(2) as u8).map(Layer::Inner);
        std::iter::once(Layer::Fcu).chain(inner).chain([Layer::Bcu]).collect()
    }

    /// True when this is the top copper layer.
    pub fn is_top(self) -> bool {
        self == Layer::Fcu
    }
}

/// The shape of a pad. SMD pads are drawn as given; through-hole pads get a
/// drill hole at their centre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadShape {
    Roundrect,
    Round,
    Oval,
    Rect,
    Trapezoid,
    Custom,
}


impl PadShape {
    /// The KiCad pad-shape token, if it names a shape.
    pub fn from_token(token: &str) -> Option<PadShape> {
        match token {
            "roundrect" => Some(PadShape::Roundrect),
            "circle" => Some(PadShape::Round),
            "oval" => Some(PadShape::Oval),
            "rect" => Some(PadShape::Rect),
            "trapezoid" => Some(PadShape::Trapezoid),
            "custom" => Some(PadShape::Custom),
            _ => None,
        }
    }
}

/// A pad of a footprint: a copper shape on the board, on one net.
#[derive(Debug, Clone, PartialEq)]
pub struct Pad {
    /// The pad number, as KiCad writes it (`"1"`, `"GND"`, ...).
    pub number: String,
    /// Whether the pad is surface-mount (`true`) or through-hole (`false`).
    pub smd: bool,
    pub shape: PadShape,
    /// The pad centre, relative to the footprint origin, in mm.
    pub at: [f64; 2],
    /// The rotation of the pad shape, degrees, as in the file.
    pub rotation: f64,
    /// Width and height of the pad, mm.
    pub size: [f64; 2],
    /// The layers the pad's copper sits on.
    pub layers: Vec<Layer>,
    /// The drill diameter, mm, for through-hole pads; `None` for SMD.
    pub drill: Option<f64>,
    /// How long and high the hole is where it is no round one; `drill` is
    /// then the less of the two.
    pub slot: Option<[f64; 2]>,
    /// Of a rectangle with round corners, their radius by its shorter side;
    /// `None` for KiCad's usual [`Pad::ROUND`].
    pub round: Option<f64>,
    /// The copper that a pad of its own shape has besides its rectangle, as
    /// polygons around its centre before it is turned.
    pub own: Vec<Vec<[f64; 2]>>,
    /// Where it is free of solder mask and gets paste; `None` for the usual.
    pub finish: Option<Finish>,
    /// The net index this pad connects to.
    pub net: usize,
    /// The footprint UUID this pad belongs to.
    pub footprint: String,
}

/// The sides of the board, by their copper, on which a pad is free of solder
/// mask and on which it gets solder paste.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Finish {
    pub mask: Vec<Layer>,
    pub paste: Vec<Layer>,
}

impl Finish {
    /// The same for a part on the other side of the board.
    pub fn flipped(&self) -> Self {
        let other = |sides: &Vec<Layer>| {
            let other = |side: &Layer| if *side == Layer::Fcu { Layer::Bcu } else { Layer::Fcu };
            sides.iter().map(other).collect()
        };
        Self { mask: other(&self.mask), paste: other(&self.paste) }
    }
}

/// A footprint: placed components and their pads.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Footprint {
    /// The KiCad library identifier, `Resistor_SMD:R_0805_2012Metric`.
    pub library_id: String,
    /// The reference designator (`R1`), for matching against the schematic.
    pub reference: String,
    /// The footprint UUID.
    pub uuid: String,
    /// Position of the footprint origin, mm, board coordinates.
    pub at: [f64; 2],
    /// The footprint's rotation, degrees.
    pub rotation: f64,
    /// The layer the footprint sits on.
    pub layer: Layer,
    /// The pads, in file order.
    pub pads: Vec<Pad>,
    /// Openings for paste or in the mask that have no copper of their own,
    /// as those for the paste under a chip.
    pub windows: Vec<Pad>,
    /// The bodies of the part, for the 3D view.
    pub models: Vec<Model>,
    /// What its maker wants free of copper, as below an antenna, in board
    /// coordinates.
    pub keepouts: Vec<Keepout>,
}

/// A 3D model of a part, as a footprint names it.
#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    /// The file, which may begin with a variable of KiCad's.
    pub path: String,
    /// Where it is from the footprint's origin, in millimetres.
    pub offset: [f64; 3],
    pub scale: [f64; 3],
    /// Its turn about each axis, in degrees.
    pub rotate: [f64; 3],
}

impl Footprint {
    /// The centre of `pad`, one of this footprint's, in board coordinates.
    pub fn pad_centre(&self, pad: &Pad) -> [f64; 2] {
        let [x, y] = rotated(pad.at, self.rotation);
        [self.at[0] + x, self.at[1] + y]
    }
}

impl Pad {
    /// How round corners are where the pad does not say.
    pub const ROUND: f64 = 0.25;

    /// How far its copper is from its centre at most.
    pub fn reach(&self) -> f64 {
        let own = self.own.iter().flatten().map(|corner| corner[0].hypot(corner[1]));
        own.fold(self.size[0].hypot(self.size[1]) / 2.0, f64::max)
    }

    /// The same pad seen from the other side of the board, turned about the
    /// upright axis.
    pub fn flipped(&self) -> Self {
        let other = |layer: &Layer| match layer {
            Layer::Fcu => Layer::Bcu,
            Layer::Bcu => Layer::Fcu,
            inner => *inner,
        };
        Self {
            at: [-self.at[0], self.at[1]],
            rotation: -self.rotation,
            finish: self.finish.as_ref().map(Finish::flipped),
            layers: self.layers.iter().map(other).collect(),
            own: self.own.iter().map(|shape| shape.iter().map(|[x, y]| [-x, *y]).collect()).collect(),
            ..self.clone()
        }
    }

    /// The corners of the pad's box around its centre, turned as the pad
    /// is. The pad's rotation is absolute: KiCad's files have the
    /// footprint's already in it.
    pub fn corners(&self) -> [[f64; 2]; 4] {
        let [w, h] = [self.size[0] / 2.0, self.size[1] / 2.0];
        [[-w, -h], [w, -h], [w, h], [-w, h]].map(|corner| rotated(corner, self.rotation))
    }

    /// The width and height the turned pad takes up on the board.
    pub fn extent(&self) -> [f64; 2] {
        let corners = self.corners();
        [0, 1].map(|axis| 2.0 * corners.iter().map(|c| c[axis]).fold(0.0, f64::max))
    }
}

/// `point` turned by `degrees` as KiCad turns things: counter-clockwise as
/// seen, with y pointing down.
pub fn rotated(point: [f64; 2], degrees: f64) -> [f64; 2] {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [
        point[0] * cos + point[1] * sin,
        point[1] * cos - point[0] * sin,
    ]
}

/// A copper track segment on one layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Start point, mm, board coordinates.
    pub start: [f64; 2],
    /// End point, mm, board coordinates.
    pub end: [f64; 2],
    /// Track width, mm.
    pub width: f64,
    pub layer: Layer,
    /// The net index the track belongs to.
    pub net: usize,
}

/// A via: a drilled, plated connection between layers at one point.
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    /// Position, mm, board coordinates.
    pub at: [f64; 2],
    /// Pad (copper) diameter, mm.
    pub size: f64,
    /// Drill diameter, mm.
    pub drill: f64,
    /// The layers the via connects.
    pub layers: Vec<Layer>,
    /// The net index the via belongs to.
    pub net: usize,
}

impl Via {
    /// Whether the via has copper on `layer`: on the two it names, and on
    /// all in between.
    pub fn on(&self, layer: Layer) -> bool {
        let ends = (self.layers.iter().min(), self.layers.iter().max());
        matches!(ends, (Some(top), Some(bottom)) if (*top..=*bottom).contains(&layer))
    }
}

/// A copper zone: a polygon of fill on one layer, on one net.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Zone {
    /// The net index the zone fills.
    pub net: usize,
    pub layer: Layer,
    /// The polygon corners, mm, board coordinates, in order.
    pub polygon: Vec<[f64; 2]>,
    /// The minimum track/pad width the zone respects, mm, as filled.
    pub min_thickness: f64,
    /// What the fill keeps from copper of other nets, mm.
    pub clearance: f64,
    /// Where zones overlap, the one with the highest is there.
    pub priority: u32,
    /// The copper itself, as polygons without holes. Empty when it is not
    /// filled.
    pub fill: Vec<Vec<[f64; 2]>>,
}

/// An area without some kinds of copper.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Keepout {
    /// The layers it is on; empty for all.
    pub layers: Vec<Layer>,
    pub polygon: Vec<[f64; 2]>,
    /// What may not be there.
    pub tracks: bool,
    pub vias: bool,
    pub planes: bool,
}

impl Keepout {
    /// That of a part as its library has it, where the part is.
    pub fn placed(&self, at: [f64; 2], rotation: f64, side: Layer) -> Self {
        let below = side == Layer::Bcu;
        let corner = |[x, y]: &[f64; 2]| {
            let [x, y] = rotated([if below { -x } else { *x }, *y], rotation);
            [at[0] + x, at[1] + y]
        };
        let turned = |layer: &Layer| match layer {
            Layer::Fcu if below => Layer::Bcu,
            Layer::Bcu if below => Layer::Fcu,
            layer => *layer,
        };
        Self {
            layers: self.layers.iter().map(turned).collect(),
            polygon: self.polygon.iter().map(corner).collect(),
            ..*self
        }
    }

    pub fn on(&self, layer: Layer) -> bool {
        self.layers.is_empty() || self.layers.contains(&layer)
    }

    /// How far a line is from it; nothing when any of it is within.
    pub fn off(&self, from: [f64; 2], to: [f64; 2]) -> f64 {
        off(&self.polygon, from, to)
    }

    /// Whether a track would be in it.
    pub fn bars_track(&self, line: ([f64; 2], [f64; 2]), width: f64, layer: Layer) -> bool {
        self.tracks && self.on(layer) && self.off(line.0, line.1) < width / 2.0 - 1e-6
    }

    /// Whether a via would be, which goes through all layers.
    pub fn bars_via(&self, at: [f64; 2], size: f64) -> bool {
        self.vias && self.off(at, at) < size / 2.0 - 1e-6
    }
}

/// A part of the board with a name, and what copper has to keep to there.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Area {
    pub name: String,
    /// The layers it is on; empty for all.
    pub layers: Vec<Layer>,
    pub polygon: Vec<[f64; 2]>,
    /// The distance between nets for all that reaches into it, in place of
    /// any other.
    pub clearance: Option<f64>,
}

impl Area {
    pub fn on(&self, layer: Layer) -> bool {
        self.layers.is_empty() || self.layers.contains(&layer)
    }

    /// How far a line is from it; nothing when any of it is within.
    pub fn off(&self, from: [f64; 2], to: [f64; 2]) -> f64 {
        off(&self.polygon, from, to)
    }
}

/// How far a line is from a polygon; nothing when any of it is within.
pub(crate) fn off(polygon: &[[f64; 2]], from: [f64; 2], to: [f64; 2]) -> f64 {
    use crate::geometry::{between_lines, inside, sides};
    if inside(from, polygon) || inside(to, polygon) {
        return 0.0;
    }
    sides(polygon).map(|side| between_lines((from, to), side)).fold(f64::INFINITY, f64::min)
}

/// A net of the board: a name and the pads/tracks/vias/zones that carry it.
#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    /// The KiCad net index. Index `0` is the unconnected net.
    pub index: usize,
    /// The net name; empty for the unconnected net.
    pub name: String,
}

/// A text on the silkscreen.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    pub text: String,
    /// Its middle, mm, board coordinates.
    pub at: [f64; 2],
    /// Degrees, counter-clockwise.
    pub rotation: f64,
    /// How high its letters are, mm.
    pub size: f64,
    /// The side of the board it is on.
    pub layer: Layer,
}

/// Where the reference of a part is on the silkscreen, when it is not in its
/// usual place.
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// The reference.
    pub part: String,
    pub shown: bool,
    /// Its middle, from the part's position, in mm along the board's axes.
    pub at: Option<[f64; 2]>,
    pub rotation: f64,
    pub size: f64,
}

/// How high the letters of the silkscreen usually are, in mm.
pub const LETTERS: f64 = 1.0;

impl Zone {
    /// Whether a place is in its region.
    pub fn has(&self, at: [f64; 2]) -> bool {
        crate::geometry::inside(at, &self.polygon)
    }
}

impl Text {
    /// The box around it before it is turned: about how wide it is, and how
    /// high.
    pub fn extent(&self) -> [f64; 2] {
        [self.text.chars().count().max(1) as f64 * self.size * 0.9, self.size * 1.2]
    }

    /// Whether a place is on it.
    pub fn is_at(&self, at: [f64; 2], margin: f64) -> bool {
        let [x, y] = rotated([at[0] - self.at[0], at[1] - self.at[1]], -self.rotation);
        let [width, height] = self.extent();
        x.abs() <= width / 2.0 + margin && y.abs() <= height / 2.0 + margin
    }
}

/// The whole board.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Board {
    /// The copper layers from the top; empty for the usual two.
    pub layers: Vec<Layer>,
    /// The net table, indexed by net index.
    pub nets: Vec<Net>,
    /// The footprints, in file order.
    pub footprints: Vec<Footprint>,
    /// The track segments, in file order.
    pub segments: Vec<Segment>,
    /// The vias, in file order.
    pub vias: Vec<Via>,
    /// The zones, in file order.
    pub zones: Vec<Zone>,
    /// The areas without copper.
    pub keepouts: Vec<Keepout>,
    /// The parts of the board with a name; of two that overlap the later one
    /// counts.
    pub areas: Vec<Area>,
    /// The nets that keep a distance of their own from others.
    pub spacing: Vec<(usize, f64)>,
    /// The nets that run side by side, and what is between them.
    pub coupled: Vec<([usize; 2], f64)>,
    /// The references of the parts that are not to be fitted.
    pub unfitted: Vec<String>,
    /// The texts on the silkscreen, but for the parts' references.
    pub texts: Vec<Text>,
    /// The references that are not in their usual place.
    pub labels: Vec<Label>,
    /// The corners of the board's edge, in order; empty when it states none.
    pub outline: Vec<[f64; 2]>,
    /// The board thickness, mm, as the file's `general.thickness`.
    pub thickness: f64,
    /// What it is made of, where it says.
    pub stackup: Option<crate::stackup::Stackup>,
}

impl Board {
    /// The copper layers from the top.
    pub fn copper(&self) -> Vec<Layer> {
        if self.layers.is_empty() { Layer::stack(2) } else { self.layers.clone() }
    }

    /// The distance that a net keeps, `usual` for one without its own.
    pub fn space(&self, net: usize, usual: f64) -> f64 {
        self.spacing.iter().find(|own| own.0 == net).map_or(usual, |own| own.1)
    }

    /// The least distance between the copper of two nets, where one of them
    /// is at `line` on `layer`: the larger one of the two nets, unless it is
    /// in an area that says otherwise.
    pub fn clearance(&self, nets: [usize; 2], line: ([f64; 2], [f64; 2]), layer: Layer, usual: f64) -> f64 {
        if let Some((_, gap)) = self.coupled.iter().find(|(pair, _)| pair.contains(&nets[0]) && pair.contains(&nets[1])) {
            return *gap;
        }
        let here = |area: &&Area| area.clearance.is_some() && area.on(layer) && area.off(line.0, line.1) <= 0.0;
        let area = self.areas.iter().rev().find(here).and_then(|area| area.clearance);
        area.unwrap_or_else(|| usual.max(self.space(nets[0], usual)).max(self.space(nets[1], usual)))
    }

    /// The name of net `index`; empty when the index is out of range.
    pub fn net_name(&self, index: usize) -> &str {
        self.nets.get(index).map(|net| net.name.as_str()).unwrap_or("")
    }

    /// The reference of a part as it is on the silkscreen, `None` when it is
    /// not there. Its usual place is above the part.
    pub fn label(&self, part: &Footprint) -> Option<Text> {
        let own = self.labels.iter().find(|label| label.part == part.reference);
        if part.reference.is_empty() || own.is_some_and(|label| !label.shown) {
            return None;
        }
        let size = own.map_or(LETTERS, |label| label.size);
        let above = || {
            let top = |pad: &Pad| part.pad_centre(pad)[1] - part.at[1] - pad.extent()[1] / 2.0;
            [0.0, part.pads.iter().map(top).fold(0.0, f64::min) - 0.4 - size * 0.6]
        };
        let [x, y] = own.and_then(|label| label.at).unwrap_or_else(above);
        Some(Text {
            text: part.reference.clone(),
            at: [part.at[0] + x, part.at[1] + y],
            rotation: own.map_or(0.0, |label| label.rotation),
            size,
            layer: part.layer,
        })
    }

    /// Every pad on the board, with its footprint reference, in file order.
    pub fn pads(&self) -> impl Iterator<Item = (&Footprint, &Pad)> {
        self.footprints.iter().flat_map(|f| f.pads.iter().map(move |p| (f, p)))
    }

    /// The areas without copper: the board's own and those of its parts.
    pub fn bare_areas(&self) -> impl Iterator<Item = &Keepout> {
        self.keepouts.iter().chain(self.footprints.iter().flat_map(|part| &part.keepouts))
    }

    /// Whether planes are kept off a place.
    pub fn bare_at(&self, layer: Layer, at: [f64; 2]) -> bool {
        self.bare_areas().any(|area| area.planes && area.on(layer) && crate::geometry::inside(at, &area.polygon))
    }

    /// The zone a layer has at a place, the one on top.
    pub fn plane_at(&self, layer: Layer, at: [f64; 2]) -> Option<&Zone> {
        if self.bare_at(layer, at) {
            return None;
        }
        let there = |zone: &&Zone| zone.layer == layer && crate::geometry::inside(at, &zone.polygon);
        self.zones.iter().filter(there).max_by_key(|zone| zone.priority)
    }

    /// The footprint whose reference designator is `reference`, if any.
    pub fn footprint_by_reference(&self, reference: &str) -> Option<&Footprint> {
        self.footprints
            .iter()
            .find(|f| f.reference.eq_ignore_ascii_case(reference))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_names_round_trip() {
        assert_eq!(Layer::Fcu.name(), "F.Cu");
        assert_eq!(Layer::Bcu.name(), "B.Cu");
        assert_eq!(Layer::from_name("F.Cu"), Some(Layer::Fcu));
        assert_eq!(Layer::from_name("B.Cu"), Some(Layer::Bcu));
        assert_eq!(Layer::from_name("F.SilkS"), None);
        for layer in Layer::stack(6) {
            assert_eq!(Layer::from_name(layer.name()), Some(layer));
        }
        assert!(Layer::stack(4).is_sorted());
    }

    #[test]
    fn net_name_lookup() {
        let board = Board {
            nets: vec![
                Net { index: 0, name: String::new() },
                Net { index: 1, name: "GND".into() },
            ],
            ..Default::default()
        };
        assert_eq!(board.net_name(1), "GND");
        assert_eq!(board.net_name(0), "");
        assert_eq!(board.net_name(99), "");
    }

    #[test]
    fn footprint_by_reference_is_case_insensitive() {
        let board = Board {
            footprints: vec![Footprint {
                windows: Vec::new(),
                library_id: "Resistor_SMD:R_0805_2012Metric".into(),
                reference: "R1".into(),
                uuid: "f".into(),
                at: [0.0; 2],
                rotation: 0.0,
                layer: Layer::Fcu,
                pads: vec![],
                models: Vec::new(),
                keepouts: Vec::new(),
            }],
            ..Default::default()
        };
        assert!(board.footprint_by_reference("r1").is_some());
        assert!(board.footprint_by_reference("R2").is_none());
    }
}