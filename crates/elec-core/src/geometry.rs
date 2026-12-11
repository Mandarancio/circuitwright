//! Typed quantities for document geometry.

/// A length in millimetres.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Millimetres(pub f64);

/// An angle in degrees.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Degrees(pub f64);

/// A position or offset in the schematic plane.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Point {
    pub x: Millimetres,
    pub y: Millimetres,
}

/// A width and height in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Size {
    pub width: Millimetres,
    pub height: Millimetres,
}

/// Which axis a symbol is mirrored across, if any.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Mirror {
    X,
    Y,
}

/// A position together with a rotation and an optional mirror.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub position: Point,
    pub rotation: Degrees,
    pub mirror: Option<Mirror>,
}

/// The grid a point snaps to, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Grid(pub Millimetres);

/// The grid KiCad places on a new sheet: 2.54 mm, one hundred mils.
pub const DEFAULT_GRID: Grid = Grid(Millimetres(2.54));

impl Grid {
    /// The point `point`, moved to the nearest multiple of the grid along
    /// each axis. A zero grid leaves the point alone.
    pub fn snap(&self, point: Point) -> Point {
        let step = self.0.0;
        if step == 0.0 {
            return point;
        }
        Point {
            x: Millimetres((point.x.0 / step).round() * step),
            y: Millimetres((point.y.0 / step).round() * step),
        }
    }
}

/// Rotates `point` about `anchor` by `degrees`, counter-clockwise.
pub fn rotate_point(point: Point, anchor: Point, degrees: Degrees) -> Point {
    // Quarter turns are exact: the sine and cosine of 90° and its multiples
    // are only approximations, and a rotated wire must keep its length.
    let quarter = degrees.0.rem_euclid(360.0) / 90.0;
    let (sin, cos) = match quarter.round() as i32 {
        0 => (0.0, 1.0),
        1 => (1.0, 0.0),
        2 => (0.0, -1.0),
        3 => (-1.0, 0.0),
        _ => {
            let radians = (degrees.0).to_radians();
            radians.sin_cos()
        }
    };
    let dx = point.x.0 - anchor.x.0;
    let dy = point.y.0 - anchor.y.0;
    Point {
        x: Millimetres(anchor.x.0 + dx * cos - dy * sin),
        y: Millimetres(anchor.y.0 + dx * sin + dy * cos),
    }
}

/// Mirrors `point` across the axis `mirror`.
pub fn mirror_point(point: Point, mirror: Mirror) -> Point {
    match mirror {
        Mirror::X => Point {
            x: Millimetres(-point.x.0),
            y: point.y,
        },
        Mirror::Y => Point {
            x: point.x,
            y: Millimetres(-point.y.0),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn millimetres_are_json_numbers() {
        assert_eq!(serde_json::to_string(&Millimetres(2.54)).unwrap(), "2.54");
        assert_eq!(serde_json::to_string(&Millimetres(-0.5)).unwrap(), "-0.5");
    }

    #[test]
    fn degrees_are_json_numbers() {
        assert_eq!(serde_json::to_string(&Degrees(90.0)).unwrap(), "90.0");
        assert_eq!(serde_json::to_string(&Degrees(-270.0)).unwrap(), "-270.0");
    }

    #[test]
    fn quantities_round_trip_through_json() {
        let mm: Millimetres = serde_json::from_str("1.27").unwrap();
        let deg: Degrees = serde_json::from_str("45.0").unwrap();
        assert_eq!(mm, Millimetres(1.27));
        assert_eq!(deg, Degrees(45.0));
    }

    #[test]
    fn quantities_compare_by_value() {
        assert_eq!(Millimetres(1.0), Millimetres(1.0));
        assert_ne!(Millimetres(1.0), Millimetres(1.1));
        assert_eq!(Degrees(0.0), Degrees(0.0));
        assert_ne!(Degrees(0.0), Degrees(360.0));
    }

    #[test]
    fn point_is_an_x_y_object() {
        let point = Point {
            x: Millimetres(1.5),
            y: Millimetres(-2.0),
        };
        assert_eq!(
            serde_json::to_value(point).unwrap(),
            serde_json::json!({ "x": 1.5, "y": -2.0 })
        );
        assert_eq!(
            serde_json::from_str::<Point>(r#"{"x": 1.5, "y": -2.0}"#).unwrap(),
            point
        );
    }

    #[test]
    fn placement_is_json() {
        let placement = Placement {
            position: Point {
                x: Millimetres(10.0),
                y: Millimetres(20.0),
            },
            rotation: Degrees(270.0),
            mirror: Some(Mirror::Y),
        };
        assert_eq!(
            serde_json::to_value(placement).unwrap(),
            serde_json::json!({
                "position": { "x": 10.0, "y": 20.0 },
                "rotation": 270.0,
                "mirror": "Y",
            })
        );
        assert_eq!(
            serde_json::from_value::<Placement>(serde_json::to_value(placement).unwrap()).unwrap(),
            placement
        );
    }
}
