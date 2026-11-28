//! Typed quantities for document geometry.

/// A length in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Millimetres(pub f64);

/// An angle in degrees.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Degrees(pub f64);

/// A position or offset in the schematic plane.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Placement {
    pub position: Point,
    pub rotation: Degrees,
    pub mirror: Option<Mirror>,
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
