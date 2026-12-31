//! The footprints of the language's own kinds of part: the usual one when
//! the code names none, and the one a short name such as `0603` means.

/// The sizes of chips, in hundredths of an inch and as KiCad writes them.
const SIZES: [(&str, &str); 9] = [
    ("0201", "0201_0603Metric"),
    ("0402", "0402_1005Metric"),
    ("0603", "0603_1608Metric"),
    ("0805", "0805_2012Metric"),
    ("1206", "1206_3216Metric"),
    ("1210", "1210_3225Metric"),
    ("1812", "1812_4532Metric"),
    ("2010", "2010_5025Metric"),
    ("2512", "2512_6332Metric"),
];

/// The footprint, `library:name`, of a part drawn as `symbol` with `pins`
/// pins. `said` is what the code calls it, in full or in short, if anything.
/// `None` when that means nothing, or the part is not of the language.
pub fn footprint(symbol: &str, pins: usize, said: Option<&str>) -> Option<String> {
    if let Some(full) = said.filter(|said| said.contains(':')) {
        return Some(full.to_string());
    }
    let kind = symbol.strip_prefix("elec-seed:")?;
    let chip = match kind {
        "R" => Some("Resistor_SMD:R"),
        "C" => Some("Capacitor_SMD:C"),
        "L" => Some("Inductor_SMD:L"),
        "LED" => Some("LED_SMD:LED"),
        "D" | "D_Schottky" => Some("Diode_SMD:D"),
        _ => None,
    };
    let Some(said) = said else {
        return Some(match (kind, chip) {
            ("D" | "D_Schottky", _) => "Diode_SMD:D_SOD-123".into(),
            (_, Some(chip)) => format!("{chip}_0805_2012Metric"),
            ("Q_NPN", _) => "Package_TO_SOT_THT:TO-92_Inline".into(),
            ("R_Pack04", _) => "Resistor_SMD:R_Array_Convex_4x0603".into(),
            ("SW_Push", _) => "Button_Switch_THT:SW_PUSH_6mm".into(),
            ("SW_SPST", _) => {
                "Button_Switch_THT:SW_DIP_SPSTx01_Slide_6.7x4.1mm_W7.62mm_P2.54mm_LowProfile".into()
            }
            ("R_Potentiometer", _) => "Potentiometer_THT:Potentiometer_Bourns_3296W_Vertical".into(),
            _ if kind.starts_with("Conn_") => {
                format!("Connector_PinHeader_2.54mm:PinHeader_1x{pins:02}_P2.54mm_Vertical")
            }
            _ => return None,
        });
    };
    // `0603`, or `R_0603`.
    let size = said.rsplit('_').next()?;
    let size = SIZES.iter().find(|known| known.0 == size)?.1;
    Some(format!("{}_{size}", chip?))
}

/// How `pkg=` says the footprint `id` of a part of the language, drawn as
/// `kind`, such as `R`: `None` for the usual one, a size where that is
/// enough, or all of it.
pub fn short(kind: &str, pins: usize, id: &str) -> Option<String> {
    let symbol = format!("elec-seed:{kind}");
    let is = |said| footprint(&symbol, pins, said).as_deref() == Some(id);
    if id.is_empty() || is(None) {
        return None;
    }
    let size = SIZES.iter().map(|size| size.0).find(|size| is(Some(size)));
    Some(size.unwrap_or(id).to_string())
}

#[cfg(test)]
mod tests {
    use super::{footprint, short};

    #[test]
    fn a_footprint_is_told_in_short_where_that_is_enough() {
        assert_eq!(short("R", 2, "Resistor_SMD:R_0603_1608Metric").as_deref(), Some("0603"));
        assert_eq!(short("C", 2, "Capacitor_SMD:C_0805_2012Metric"), None);
        assert_eq!(short("C", 2, "Resistor_SMD:R_0603_1608Metric").as_deref(), Some("Resistor_SMD:R_0603_1608Metric"));
        assert_eq!(short("Conn_01x04", 4, "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical"), None);
    }

    #[test]
    fn a_size_is_enough_and_so_is_nothing() {
        let of = |kind: &str, said| footprint(&format!("elec-seed:{kind}"), 2, said);
        assert_eq!(of("R", Some("0603")).unwrap(), "Resistor_SMD:R_0603_1608Metric");
        assert_eq!(of("C", Some("C_0402")).unwrap(), "Capacitor_SMD:C_0402_1005Metric");
        assert_eq!(of("LED", None).unwrap(), "LED_SMD:LED_0805_2012Metric");
        assert_eq!(of("R", Some("A:B")).unwrap(), "A:B");
        assert_eq!(of("R", Some("huge")), None);
        assert_eq!(of("Q_NPN", Some("0603")), None);
        assert_eq!(footprint("elec-part:ne555", 8, None), None);
        let header = footprint("elec-seed:Conn_01x04", 4, None).unwrap();
        assert_eq!(header, "Connector_PinHeader_2.54mm:PinHeader_1x04_P2.54mm_Vertical");
    }

    /// All the footprints named here are there, with a pad for each pin.
    #[test]
    fn kicad_has_the_usual_footprints() {
        if cw_pcb::library::footprint("Package_DIP:DIP-8_W7.62mm").is_err() {
            return;
        }
        for symbol in crate::library() {
            let Some(id) = footprint(&symbol.lib_id, symbol.pins.len(), None) else { continue };
            let found = cw_pcb::library::footprint(&id).unwrap();
            for pin in &symbol.pins {
                assert!(found.pads.iter().any(|pad| pad.number == pin.number), "{id} {}", pin.number);
            }
            assert_eq!(found.models.len(), 1, "{id}");
        }
        for (size, _) in super::SIZES {
            let id = footprint("elec-seed:R", 2, Some(size)).unwrap();
            assert!(cw_pcb::library::footprint(&id).is_ok(), "{id}");
        }
    }
}
