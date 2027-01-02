//! Standard boards: their size, their shape and where their holes are, so
//! that they fit the case or the board they are for.
//!
//! The numbers are from the templates that KiCad has of these boards, and
//! for cases from what their makers print: CamdenBoss's table of circuit
//! boards for the CNMB boxes, Phoenix Contact's data sheet of the UM 72
//! profile and Hammond's drawings of the 1455 series.

use crate::board::{Footprint, Layer, Pad, PadShape};

/// A corner of a board, and what it is rounded by.
type Corner = (f64, f64, f64);

/// A standard board, lying as it is mostly drawn. All in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Format {
    /// How the code calls it.
    pub name: &'static str,
    /// What it is.
    pub title: &'static str,
    pub group: Group,
    pub size: [f64; 2],
    /// What the corners are rounded by.
    round: f64,
    /// The corners, of one that is no rectangle.
    path: &'static [Corner],
    /// The holes, by their middle and their diameter.
    holes: &'static [Corner],
    /// How it is held.
    pub mount: &'static str,
    /// Whether it can be as long as one likes.
    pub any_length: bool,
}

/// What a standard board is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    DinRail,
    Case,
    Rack,
    AddOn,
}

impl Group {
    pub const ALL: [Self; 4] = [Self::DinRail, Self::Case, Self::Rack, Self::AddOn];

    pub fn title(self) -> &'static str {
        match self {
            Self::DinRail => "DIN rail",
            Self::Case => "Cases",
            Self::Rack => "Racks",
            Self::AddOn => "Add-on boards",
        }
    }
}

const PLAIN: Format = Format {
    name: "",
    title: "",
    group: Group::Case,
    size: [0.0; 2],
    round: 0.0,
    path: &[],
    holes: &[],
    mount: "",
    any_length: false,
};

const fn din(name: &'static str, title: &'static str, width: f64) -> Format {
    Format {
        name,
        title,
        group: Group::DinRail,
        size: [width, 86.5],
        mount: "in the slots of the box, terminals at the top and the bottom",
        ..PLAIN
    }
}

const fn slid(name: &'static str, title: &'static str, size: [f64; 2]) -> Format {
    Format { name, title, size, mount: "slid in by its long edges: keep parts off those", ..PLAIN }
}

/// All standard boards.
pub const FORMATS: &[Format] = &[
    din("din_1", "1 module, 17.5 mm (CamdenBoss CNMB/1)", 14.0),
    din("din_2", "2 modules, 36 mm (CamdenBoss CNMB/2)", 33.0),
    din("din_3", "3 modules, 53 mm (CamdenBoss CNMB/3)", 50.0),
    din("din_4", "4 modules, 71 mm (CamdenBoss CNMB/4)", 68.0),
    din("din_5", "5 modules, 88 mm (CamdenBoss CNMB/5)", 84.0),
    din("din_6", "6 modules, 106 mm (CamdenBoss CNMB/6)", 103.0),
    din("din_9", "9 modules, 159 mm (CamdenBoss CNMB/9)", 156.0),
    din("din_12", "12 modules, 212 mm (CamdenBoss CNMB/12)", 208.0),
    Format {
        name: "din_um72",
        title: "Open profile, 72 mm wide, any length (Phoenix Contact UM 72)",
        group: Group::DinRail,
        size: [100.0, 72.0],
        mount: "slid into the profile by its long edges: keep parts off those",
        any_length: true,
        ..PLAIN
    },
    slid("hammond_1455c801", "Hammond 1455C801, 80 mm long", [80.0, 50.0]),
    slid("hammond_1455c1201", "Hammond 1455C1201, 120 mm long", [120.0, 50.0]),
    slid("hammond_1455j1201", "Hammond 1455J1201, 120 mm long, low", [120.0, 75.0]),
    slid("hammond_1455j1601", "Hammond 1455J1601, 160 mm long, low", [160.0, 75.0]),
    slid("hammond_1455k1201", "Hammond 1455K1201, 120 mm long, high", [120.0, 75.0]),
    slid("hammond_1455k1601", "Hammond 1455K1601, 160 mm long, high", [160.0, 75.0]),
    slid("hammond_1455l1201", "Hammond 1455L1201, 120 mm long, low", [120.0, 100.0]),
    slid("hammond_1455l1601", "Hammond 1455L1601, 160 mm long, low", [160.0, 100.0]),
    slid("hammond_1455n1201", "Hammond 1455N1201, 120 mm long, high", [120.0, 100.0]),
    slid("hammond_1455n1601", "Hammond 1455N1601, 160 mm long, high", [160.0, 100.0]),
    Format {
        name: "hammond_1593k",
        title: "Hammond 1593K, held by four screws",
        size: [56.642, 57.658],
        // Around the two posts of the case.
        path: &[
            (0.0, 0.0, 0.0),
            (56.642, 0.0, 0.0),
            (56.642, 18.288, 0.0),
            (50.038, 18.288, 3.302),
            (50.038, 24.892, 3.302),
            (56.642, 24.892, 0.0),
            (56.642, 57.658, 0.0),
            (0.0, 57.658, 0.0),
            (0.0, 24.892, 0.0),
            (6.604, 24.892, 3.302),
            (6.604, 18.288, 3.302),
            (0.0, 18.288, 0.0),
        ],
        holes: &[
            (14.224, 14.732, 3.2),
            (42.418, 14.732, 3.2),
            (14.224, 42.926, 3.2),
            (42.418, 42.926, 3.2),
        ],
        mount: "four M3 screws",
        ..PLAIN
    },
    Format {
        name: "eurocard",
        title: "Eurocard 160 x 100, for 3U racks",
        group: Group::Rack,
        size: [160.0, 100.0],
        holes: &[(3.57, 5.55, 2.7), (157.24, 5.55, 2.7), (3.57, 94.45, 2.7), (157.24, 94.45, 2.7)],
        mount: "M2.5 screws for the connector and the front panel, or guides",
        ..PLAIN
    },
    Format {
        name: "raspberry_pi_hat",
        title: "Raspberry Pi HAT",
        group: Group::AddOn,
        size: [65.0, 56.0],
        round: 3.0,
        holes: &[(3.5, 3.5, 2.7), (61.5, 3.5, 2.7), (3.5, 52.5, 2.7), (61.5, 52.5, 2.7)],
        mount: "four M2.5 screws",
        ..PLAIN
    },
    Format {
        name: "raspberry_pi_uhat",
        title: "Raspberry Pi micro-HAT, as large as a Zero",
        group: Group::AddOn,
        size: [65.0, 30.0],
        round: 3.0,
        holes: &[(3.5, 3.5, 2.7), (61.5, 3.5, 2.7), (3.5, 26.5, 2.7), (61.5, 26.5, 2.7)],
        mount: "four M2.5 screws",
        ..PLAIN
    },
    Format {
        name: "arduino_uno",
        title: "Arduino Uno shield",
        group: Group::AddOn,
        size: [68.58, 53.34],
        path: &[
            (0.0, 0.0, 0.762),
            (63.5, 0.0, 0.0),
            (66.04, 2.54, 0.0),
            (66.04, 12.7, 0.0),
            (68.58, 15.24, 0.0),
            (68.58, 49.53, 0.0),
            (66.04, 52.07, 0.0),
            (66.04, 53.34, 0.762),
            (0.0, 53.34, 0.762),
        ],
        holes: &[(15.24, 2.54, 3.2), (13.97, 50.8, 3.2), (66.04, 17.78, 3.2), (66.04, 45.72, 3.2)],
        mount: "four M3 screws",
        ..PLAIN
    },
    Format {
        name: "arduino_mega",
        title: "Arduino Mega shield",
        group: Group::AddOn,
        size: [101.6, 53.34],
        path: &[
            (0.0, 0.0, 0.762),
            (96.52, 0.0, 0.0),
            (99.06, 2.54, 0.0),
            (99.06, 12.7, 0.0),
            (101.6, 15.24, 0.0),
            (101.6, 49.53, 0.0),
            (99.06, 52.07, 0.0),
            (99.06, 53.34, 0.762),
            (0.0, 53.34, 0.762),
        ],
        holes: &[
            (15.24, 2.54, 3.2),
            (90.17, 2.54, 3.2),
            (13.97, 50.8, 3.2),
            (96.52, 50.8, 3.2),
            (66.04, 17.78, 3.2),
            (66.04, 45.72, 3.2),
        ],
        mount: "six M3 screws",
        ..PLAIN
    },
    Format {
        name: "arduino_nano",
        title: "Arduino Nano",
        group: Group::AddOn,
        size: [43.18, 17.78],
        holes: &[
            (1.27, 1.27, 1.651),
            (41.91, 1.27, 1.651),
            (1.27, 16.51, 1.651),
            (41.91, 16.51, 1.651),
        ],
        mount: "its pins, or four M1.6 screws",
        ..PLAIN
    },
    Format {
        name: "beaglebone_cape",
        title: "BeagleBone cape",
        group: Group::AddOn,
        size: [86.36, 54.61],
        path: &[
            (5.715, 0.0, 0.0),
            (86.36, 0.0, 12.7),
            (86.36, 54.61, 12.7),
            (0.0, 54.61, 6.35),
            (0.0, 33.655, 0.0),
            (20.32, 33.655, 0.0),
            (20.32, 15.875, 0.0),
            (5.715, 15.875, 0.0),
        ],
        holes: &[
            (14.605, 3.175, 3.2),
            (80.645, 6.35, 3.2),
            (14.605, 51.435, 3.2),
            (80.645, 48.26, 3.2),
        ],
        mount: "four M3 screws",
        ..PLAIN
    },
    Format {
        name: "launchpad_40",
        title: "TI LaunchPad BoosterPack, 40 pins",
        group: Group::AddOn,
        size: [50.8, 34.29],
        mount: "its pins",
        ..PLAIN
    },
];

/// The standard board the code calls `name`.
pub fn format(name: &str) -> Option<&'static Format> {
    FORMATS.iter().find(|format| format.name == name)
}

/// The edge of a board and its holes: each by its middle and its diameter.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Shape {
    pub outline: Vec<[f64; 2]>,
    pub holes: Vec<([f64; 2], f64)>,
}

impl Format {
    /// Its shape with the top left at 0, 0, as long as `length` where it can
    /// be.
    pub fn shape(&self, length: Option<f64>) -> Shape {
        let [width, height] = self.size;
        let width = length.filter(|_| self.any_length).unwrap_or(width);
        let outline = match self.path {
            [] => rectangle([width, height], self.round),
            path => rounded(path),
        };
        Shape { outline, holes: self.holes.iter().map(|(x, y, size)| ([*x, *y], *size)).collect() }
    }
}

impl Shape {
    /// Turned clockwise by some quarters, with the top left at 0, 0 again.
    pub fn turned(mut self, quarters: i32) -> Self {
        for _ in 0..quarters.rem_euclid(4) {
            let high = self.outline.iter().map(|at| at[1]).fold(0.0, f64::max);
            let turn = |at: &mut [f64; 2]| *at = [high - at[1], at[0]];
            self.outline.iter_mut().for_each(turn);
            self.holes.iter_mut().for_each(|hole| turn(&mut hole.0));
        }
        self
    }

    pub fn moved(mut self, by: [f64; 2]) -> Self {
        let shift = |at: &mut [f64; 2]| *at = [at[0] + by[0], at[1] + by[1]];
        self.outline.iter_mut().for_each(shift);
        self.holes.iter_mut().for_each(|hole| shift(&mut hole.0));
        self
    }
}

/// A rectangle from 0, 0 with its corners rounded.
pub fn rectangle([width, height]: [f64; 2], round: f64) -> Vec<[f64; 2]> {
    // `size -6, 4` is none, which is told by who asks.
    let (width, height) = (width.max(0.0), height.max(0.0));
    let round = round.max(0.0).min(width.min(height) / 2.0);
    let corners = [(0.0, 0.0), (width, 0.0), (width, height), (0.0, height)];
    rounded(&corners.map(|(x, y)| (x, y, round)))
}

/// The lines along a path whose corners are rounded.
fn rounded(path: &[Corner]) -> Vec<[f64; 2]> {
    /// The lines that a quarter of a circle is made of.
    const LINES: usize = 8;
    let mut points: Vec<[f64; 2]> = Vec::new();
    for (i, &(x, y, round)) in path.iter().enumerate() {
        if round <= 0.0 {
            points.push([x, y]);
            continue;
        }
        let way = |to: Corner| {
            let (dx, dy) = (to.0 - x, to.1 - y);
            let length = dx.hypot(dy);
            [dx / length, dy / length]
        };
        let (a, b) = (way(path[(i + path.len() - 1) % path.len()]), way(path[(i + 1) % path.len()]));
        // All rounded corners are square ones.
        let middle = [x + (a[0] + b[0]) * round, y + (a[1] + b[1]) * round];
        for line in 0..=LINES {
            let (sin, cos) = (line as f64 / LINES as f64 * std::f64::consts::FRAC_PI_2).sin_cos();
            let at = [0, 1].map(|axis| middle[axis] - (b[axis] * cos + a[axis] * sin) * round);
            points.push(at.map(|value| (value * 1e5).round() / 1e5));
        }
    }
    points.dedup();
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

/// The hole a screw goes through, by the name of its thread.
pub fn screw(name: &str) -> Option<f64> {
    SCREWS.iter().find(|screw| screw.0 == name).map(|screw| screw.1)
}

/// The usual screws and their holes, as KiCad's library has them.
pub const SCREWS: [(&str, f64); 4] = [("m2", 2.2), ("m2.5", 2.7), ("m3", 3.2), ("m4", 4.3)];

/// How far the middle of a hole at a corner is from the edges, where nobody
/// says: as much as the head of the screw needs.
pub fn inset(hole: f64) -> f64 {
    hole / 2.0 + 2.4
}

/// A hole as a part of the board: it has no copper, and all copper keeps
/// clear of it.
pub fn hole(reference: &str, uuid: &str, at: [f64; 2], size: f64) -> Footprint {
    let screw = SCREWS.iter().find(|screw| screw.1 == size);
    let thread = screw.map(|screw| format!("_{}", screw.0.to_uppercase())).unwrap_or_default();
    Footprint {
        library_id: format!("MountingHole:MountingHole_{size}mm{thread}"),
        reference: reference.into(),
        uuid: uuid.into(),
        at,
        pads: vec![Pad {
            slot: None,
            round: None,
            own: Vec::new(),
            finish: None,
            number: String::new(),
            smd: false,
            shape: PadShape::Round,
            at: [0.0; 2],
            rotation: 0.0,
            size: [size; 2],
            layers: vec![Layer::Fcu, Layer::Bcu],
            drill: Some(size),
            net: 0,
            footprint: uuid.into(),
        }],
        ..Footprint::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::inside;

    #[test]
    fn every_format_has_its_size_and_its_holes_inside() {
        for format in FORMATS {
            for quarters in 0..4 {
                let shape = format.shape(None).turned(quarters);
                let most = |axis: usize| shape.outline.iter().map(|at| at[axis]).fold(0.0, f64::max);
                let least = |axis: usize| shape.outline.iter().map(|at| at[axis]).fold(1e9, f64::min);
                let [w, h] = format.size;
                let size = if quarters % 2 == 0 { [w, h] } else { [h, w] };
                for (axis, size) in size.into_iter().enumerate() {
                    assert!((most(axis) - size).abs() < 1e-3, "{}", format.name);
                    assert!(least(axis).abs() < 1e-3, "{}", format.name);
                }
                assert!(shape.holes.iter().all(|hole| inside(hole.0, &shape.outline)), "{}", format.name);
            }
        }
    }

    #[test]
    fn corners_are_rounded_to_the_inside() {
        let outline = rectangle([10.0, 6.0], 2.0);
        assert_eq!(outline.len(), 36);
        assert!(outline.iter().all(|at| (0.0..=10.0).contains(&at[0]) && (0.0..=6.0).contains(&at[1])));
        assert!(!inside([0.3, 0.3], &outline));
        assert!(inside([0.8, 0.8], &outline));
        assert_eq!(rectangle([10.0, 6.0], 0.0).len(), 4);
    }

    #[test]
    fn only_some_are_of_any_length() {
        let long = |name: &str| {
            let outline = format(name).unwrap().shape(Some(150.0)).outline;
            outline.iter().map(|at| at[0]).fold(0.0, f64::max)
        };
        assert_eq!(long("din_um72"), 150.0);
        assert_eq!(long("din_4"), 68.0);
    }
}
