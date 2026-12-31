//! What a board is made of, from the top: copper and what is between it.

use crate::board::{Board, Layer};

/// What is between two layers of copper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sheet {
    /// A core comes with its copper; prepreg glues, and flows around the
    /// copper next to it.
    pub core: bool,
    pub thickness: f64,
    /// How much more a field is slowed in it than in air.
    pub er: f64,
}

/// The solder mask, on both sides.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mask {
    pub over_copper: f64,
    pub over_board: f64,
    pub er: f64,
}

/// All sizes are in millimetres.
#[derive(Debug, Clone, PartialEq)]
pub struct Stackup {
    /// One of [`STACKUPS`] or of the user's own; empty for another.
    pub name: String,
    /// How thick each layer of copper is, from the top.
    pub copper: Vec<f64>,
    /// What is between them: one less.
    pub between: Vec<Sheet>,
    pub mask: Mask,
    /// How much narrower a track is above than below, from etching.
    pub etch: f64,
}

/// A stackup of a maker of boards.
#[derive(Debug)]
pub struct Known {
    /// How the code calls it.
    pub name: &'static str,
    pub title: &'static str,
    /// Of the outer and the inner layers.
    copper: [f64; 2],
    /// The sheets between each two layers of copper, whose thicknesses and
    /// constants are those after pressing.
    between: &'static [&'static [(bool, f64, f64)]],
    mask: Mask,
    etch: f64,
}

const CORE: bool = true;
const PREPREG: bool = false;

/// JLCPCB's: 1.2 mil on the board and 0.6 mil on the copper. A track is
/// 0.7 mil narrower above.
const JLC_MASK: Mask = Mask { over_copper: 0.01524, over_board: 0.03048, er: 3.8 };
const JLC_ETCH: f64 = 0.01778;
const JLC_COPPER: [f64; 2] = [0.035, 0.0152];
/// OSH Park gives 0.6 mil and no constant: that of JLCPCB's.
const OSH_MASK: Mask = Mask { over_copper: 0.01524, over_board: 0.01524, er: 3.8 };

/// The figures are the makers' own, of December 2026:
/// <https://jlcpcb.com/impedance>, <https://docs.oshpark.com/services>. OSH
/// Park gives no constant for the thick cores, which are of the material of
/// its thin ones.
pub const STACKUPS: &[Known] = &[
    Known {
        name: "fr4_2",
        title: "2 layers, 1.6 mm FR4",
        copper: [0.035; 2],
        between: &[&[(CORE, 1.5, 4.5)]],
        mask: JLC_MASK,
        etch: 0.0,
    },
    Known {
        name: "jlc04161h_7628",
        title: "JLCPCB, 4 layers, 0.21 mm to the planes (the usual one)",
        copper: JLC_COPPER,
        between: &[&[(PREPREG, 0.2104, 4.4)], &[(CORE, 1.065, 4.6)], &[(PREPREG, 0.2104, 4.4)]],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc04161h_3313",
        title: "JLCPCB, 4 layers, 0.1 mm to the planes",
        copper: JLC_COPPER,
        between: &[&[(PREPREG, 0.0994, 4.1)], &[(CORE, 1.265, 4.6)], &[(PREPREG, 0.0994, 4.1)]],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc04161h_2116",
        title: "JLCPCB, 4 layers, 0.12 mm to the planes",
        copper: JLC_COPPER,
        between: &[&[(PREPREG, 0.1164, 4.16)], &[(CORE, 1.265, 4.6)], &[(PREPREG, 0.1164, 4.16)]],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc04161h_1080",
        title: "JLCPCB, 4 layers, 0.08 mm to the planes",
        copper: JLC_COPPER,
        between: &[&[(PREPREG, 0.0764, 3.91)], &[(CORE, 1.265, 4.6)], &[(PREPREG, 0.0764, 3.91)]],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc06161h_3313",
        title: "JLCPCB, 6 layers, 0.1 mm to the next (the usual one)",
        copper: JLC_COPPER,
        between: &[
            &[(PREPREG, 0.0994, 4.1)],
            &[(CORE, 0.55, 4.6)],
            &[(PREPREG, 0.1088, 4.16)],
            &[(CORE, 0.55, 4.6)],
            &[(PREPREG, 0.0994, 4.1)],
        ],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc06161h_7628",
        title: "JLCPCB, 6 layers, 0.21 mm to the next",
        copper: JLC_COPPER,
        between: &[
            &[(PREPREG, 0.2104, 4.4)],
            &[(CORE, 0.4, 4.6)],
            &[(PREPREG, 0.2028, 4.4)],
            &[(CORE, 0.4, 4.6)],
            &[(PREPREG, 0.2104, 4.4)],
        ],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc06161h_2116",
        title: "JLCPCB, 6 layers, 0.22 mm to the next",
        copper: JLC_COPPER,
        between: &[
            &[(PREPREG, 0.127, 4.16), (PREPREG, 0.0964, 4.1)],
            &[(CORE, 0.3, 4.6)],
            &[(PREPREG, 0.4168, 4.4)],
            &[(CORE, 0.3, 4.6)],
            &[(PREPREG, 0.0964, 4.1), (PREPREG, 0.127, 4.16)],
        ],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "jlc06161h_1080",
        title: "JLCPCB, 6 layers, 0.08 mm to the next",
        copper: JLC_COPPER,
        between: &[
            &[(PREPREG, 0.0764, 3.91)],
            &[(CORE, 0.55, 4.6)],
            &[(PREPREG, 0.2028, 4.4)],
            &[(CORE, 0.55, 4.6)],
            &[(PREPREG, 0.0764, 3.91)],
        ],
        mask: JLC_MASK,
        etch: JLC_ETCH,
    },
    Known {
        name: "oshpark_2",
        title: "OSH Park, 2 layers",
        copper: [0.0356; 2],
        between: &[&[(CORE, 1.524, 4.5)]],
        mask: OSH_MASK,
        etch: 0.0,
    },
    Known {
        name: "oshpark_4",
        title: "OSH Park, 4 layers",
        copper: [0.0432, 0.0175],
        between: &[&[(PREPREG, 0.1999, 3.61)], &[(CORE, 0.9906, 3.66)], &[(PREPREG, 0.1999, 3.61)]],
        mask: OSH_MASK,
        etch: 0.0,
    },
    Known {
        name: "oshpark_6",
        title: "OSH Park, 6 layers",
        copper: [0.0432, 0.0175],
        between: &[
            &[(PREPREG, 0.1107, 3.23)],
            &[(CORE, 0.1016, 3.66)],
            &[(CORE, 0.9256, 3.66)],
            &[(CORE, 0.1016, 3.66)],
            &[(PREPREG, 0.1107, 3.23)],
        ],
        mask: OSH_MASK,
        etch: 0.0,
    },
];

impl Sheet {
    /// Several sheets as one: a field goes through all of them.
    pub fn joined(sheets: &[Self]) -> Option<Self> {
        let thickness: f64 = sheets.iter().map(|sheet| sheet.thickness).sum();
        let slowed: f64 = sheets.iter().map(|sheet| sheet.thickness / sheet.er).sum();
        let core = !sheets.is_empty() && sheets.iter().all(|sheet| sheet.core);
        (thickness > 0.0).then_some(Self { core, thickness, er: thickness / slowed })
    }
}

impl Known {
    pub fn layers(&self) -> usize {
        self.between.len() + 1
    }

    pub fn stackup(&self) -> Stackup {
        let last = self.between.len();
        let sheet = |&(core, thickness, er): &(bool, f64, f64)| Sheet { core, thickness, er };
        let joined = |sheets: &&[_]| Sheet::joined(&sheets.iter().map(sheet).collect::<Vec<_>>());
        Stackup {
            name: self.name.to_string(),
            copper: (0..=last).map(|at| self.copper[usize::from(at != 0 && at != last)]).collect(),
            between: self.between.iter().filter_map(joined).collect(),
            mask: self.mask,
            etch: self.etch,
        }
    }
}

/// The stackup of that name, written as makers do (`JLC04161H-7628`) or as
/// the code does.
pub fn known(name: &str) -> Option<&'static Known> {
    let name = name.to_lowercase().replace('-', "_");
    STACKUPS.iter().find(|known| known.name == name)
}

impl Stackup {
    /// One that is likely, for a board that does not say.
    pub fn usual(layers: usize) -> Option<Self> {
        STACKUPS.iter().find(|known| known.layers() == layers).map(Known::stackup)
    }

    /// One of these sheets, with the mask that is usual.
    pub fn new(copper: Vec<f64>, between: Vec<Sheet>) -> Self {
        Self { name: String::new(), copper, between, mask: JLC_MASK, etch: 0.0 }
    }

    /// Whether another has the same sheets, whatever it is called.
    pub fn alike(&self, other: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() < 1e-3;
        self.copper.len() == other.copper.len()
            && self.copper.iter().zip(&other.copper).all(|(a, b)| near(*a, *b))
            && self.between.iter().zip(&other.between).all(|(a, b)| {
                a.core == b.core && near(a.thickness, b.thickness) && near(a.er, b.er)
            })
    }

    /// All of it, the mask on both sides included.
    pub fn thickness(&self) -> f64 {
        let between: f64 = self.between.iter().map(|sheet| sheet.thickness).sum();
        let all = self.copper.iter().sum::<f64>() + between + 2.0 * self.mask.over_copper;
        (all * 1e4).round() / 1e4
    }
}

impl Board {
    /// What the board is made of, as far as it says, or else what is usual.
    pub fn stack(&self) -> Option<Stackup> {
        self.stackup.clone().or_else(|| Stackup::usual(self.copper().len()))
    }

    /// The layers next to `layer` that have a plane under all of `at`.
    pub fn planes_beside(&self, layer: Layer, at: &[[f64; 2]]) -> [Option<Layer>; 2] {
        let copper = self.copper();
        let Some(own) = copper.iter().position(|other| *other == layer) else { return [None; 2] };
        let has = |layer: &&Layer| {
            let zones = self.zones.iter().filter(|zone| zone.layer == **layer);
            { zones }.any(|zone| at.iter().all(|at| zone.has(*at) && !self.bare_at(**layer, *at)))
        };
        [copper[..own].iter().rev().find(has).copied(), copper[own + 1..].iter().find(has).copied()]
    }
}
