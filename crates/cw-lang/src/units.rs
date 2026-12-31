//! Unit-aware value parsing: `10k`, `100nF`, `35um`, `5V`, `1.5`, `2m`, `10meg`, `4k7`,
//! `1e-6`, `5%`.
//!
//! A value is magnitude + optional SI prefix + optional base unit. The DSL
//! never loses unit information; the document model assigns meaning per
//! context (resistor value → ohms, cap → farads, etc.).

use crate::span::Span;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SiPrefix {
    Giga,
    Mega,
    Kilo,
    Milli,
    Micro,
    Nano,
    Pico,
    /// `%`: a hundredth.
    Percent,
}

impl SiPrefix {
    pub fn factor(self) -> f64 {
        match self {
            SiPrefix::Giga => 1e9,
            SiPrefix::Mega => 1e6,
            SiPrefix::Kilo => 1e3,
            SiPrefix::Milli => 1e-3,
            SiPrefix::Micro => 1e-6,
            SiPrefix::Nano => 1e-9,
            SiPrefix::Pico => 1e-12,
            SiPrefix::Percent => 1e-2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BaseUnit {
    Ohm,
    Farad,
    Henry,
    Volt,
    Ampere,
    Meter,
    Second,
    Hertz,
    Watt,
    Celsius,
}

/// A parsed value: magnitude, optional prefix, optional base unit.
#[derive(Debug, Clone, PartialEq)]
pub struct Value {
    pub magnitude: f64,
    pub prefix: Option<SiPrefix>,
    pub base: Option<BaseUnit>,
    /// The literal text as written (for round-tripping / formatting).
    pub text: String,
    pub span: Span,
}

impl Value {
    /// Magnitude scaled by the SI prefix (base unit ignored).
    pub fn scaled(&self) -> f64 {
        match self.prefix {
            Some(p) => self.magnitude * p.factor(),
            None => self.magnitude,
        }
    }

    /// The value as ngspice reads it. Its suffixes are not SI's: `1M` is a
    /// thousandth there, and `1F` a femto.
    pub fn spice(&self) -> String {
        let suffix = self.text.trim_start_matches(|c: char| "+-.0123456789".contains(c));
        if ["", "k", "K", "m", "u", "n", "p", "meg"].contains(&suffix) {
            self.text.clone()
        } else {
            format!("{:e}", self.scaled())
        }
    }

    /// The value as a length in millimetres, the board model's unit.
    ///
    /// A bare number (`10`) is already millimetres. A prefixed number is an
    /// SI length: the prefix scales the magnitude to metres (`250um` →
    /// 2.5e-4 m), and metres convert to millimetres by ×1000, so `250um`
    /// reads as 0.25 mm. Board geometry only writes `um` and bare numbers.
    pub fn length_mm(&self) -> f64 {
        match self.prefix {
            Some(p) => self.magnitude * p.factor() * 1e3,
            None => self.magnitude,
        }
    }
}

/// Parse a numeric token's text (e.g. "35um", "10k", "1.5", "100nF") into a
/// Value. Returns `None` if the text is not a valid number+unit.
pub fn parse_value(text: &str, span: Span) -> Option<Value> {
    let bytes = text.as_bytes();
    let mut i = 0;
    // optional leading sign: -0.5, +12k
    let mut negative = false;
    match bytes.first() {
        Some(b'-') => {
            i += 1;
            negative = true;
        }
        Some(b'+') => {
            i += 1;
        }
        _ => {}
    }
    // number part: digits + at most one dot
    let mut dots = 0;
    let num_start = i;
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => i += 1,
            b'.' => {
                dots += 1;
                if dots > 1 {
                    return None;
                }
                i += 1;
            }
            _ => break,
        }
    }
    if i == num_start || bytes[num_start] == b'.' {
        return None; // no number part, or leading dot with no digits
    }
    let digits = |s: &str| s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    let mut number = text[num_start..i].to_string();
    let mut suffix = text[i..].to_string();
    if let Some(rest) = suffix.strip_prefix(['e', 'E']) {
        // An exponent: `1e-6`.
        let sign = usize::from(rest.starts_with(['+', '-']));
        let length = digits(&rest[sign..]);
        if length > 0 {
            number.push_str(&format!("e{}", &rest[..sign + length]));
            suffix = rest[sign + length..].to_string();
        }
    }
    // The prefix in the place of the point: `4k7`, `2R2`, `3V3`, `4n7F`.
    let letter = suffix.chars().next().filter(|c| c.is_alphabetic());
    if let (0, Some(letter)) = (dots, letter) {
        let rest = &suffix[letter.len_utf8()..];
        let length = digits(rest);
        if length > 0 {
            number.push_str(&format!(".{}", &rest[..length]));
            suffix = format!("{letter}{}", &rest[length..]);
        }
    }
    let magnitude: f64 = number.parse().ok()?;
    let magnitude = if negative { -magnitude } else { magnitude };
    let (prefix, base) = parse_suffix(&suffix)?;
    Some(Value {
        magnitude,
        prefix,
        base,
        text: text.to_string(),
        span,
    })
}

/// Parse a suffix like "k", "um", "nF", "meg" into (prefix, base).
/// Returns None for invalid suffixes.
fn parse_suffix(s: &str) -> Option<(Option<SiPrefix>, Option<BaseUnit>)> {
    if s.is_empty() {
        return Some((None, None));
    }
    // A keyboard's micro sign is not the Greek letter.
    let s = &s.replace('\u{b5}', "\u{3bc}");
    let (prefix, base) = match s.as_str() {
        "%" => (Some(SiPrefix::Percent), None),
        "meg" | "Meg" | "MEG" | "M" => (Some(SiPrefix::Mega), None),
        "k" | "K" => (Some(SiPrefix::Kilo), None),
        "G" => (Some(SiPrefix::Giga), None),
        "m" => (Some(SiPrefix::Milli), None),
        "um" | "u" | "\u{3bc}" => (Some(SiPrefix::Micro), None),
        "n" => (Some(SiPrefix::Nano), None),
        "p" => (Some(SiPrefix::Pico), None),
        // base-qualified capacitance
        "mF" => (Some(SiPrefix::Milli), Some(BaseUnit::Farad)),
        "uF" | "\u{3bc}F" => (Some(SiPrefix::Micro), Some(BaseUnit::Farad)),
        "nF" => (Some(SiPrefix::Nano), Some(BaseUnit::Farad)),
        "pF" => (Some(SiPrefix::Pico), Some(BaseUnit::Farad)),
        "F" => (None, Some(BaseUnit::Farad)),
        // base-qualified current
        "mA" => (Some(SiPrefix::Milli), Some(BaseUnit::Ampere)),
        "uA" | "\u{3bc}A" => (Some(SiPrefix::Micro), Some(BaseUnit::Ampere)),
        "nA" => (Some(SiPrefix::Nano), Some(BaseUnit::Ampere)),
        "pA" => (Some(SiPrefix::Pico), Some(BaseUnit::Ampere)),
        "A" => (None, Some(BaseUnit::Ampere)),
        // base-qualified resistance
        "Ohm" | "ohm" | "ohms" | "Ω" | "\u{2126}" => (None, Some(BaseUnit::Ohm)),
        "kOhm" | "kohm" | "kΩ" | "k\u{2126}" => (Some(SiPrefix::Kilo), Some(BaseUnit::Ohm)),
        "MOhm" | "Mohm" | "MΩ" | "M\u{2126}" => (Some(SiPrefix::Mega), Some(BaseUnit::Ohm)),
        "mOhm" | "mohm" | "mΩ" => (Some(SiPrefix::Milli), Some(BaseUnit::Ohm)),
        // standalone base units
        "V" => (None, Some(BaseUnit::Volt)),
        "kV" => (Some(SiPrefix::Kilo), Some(BaseUnit::Volt)),
        "mV" => (Some(SiPrefix::Milli), Some(BaseUnit::Volt)),
        "uV" | "\u{3bc}V" => (Some(SiPrefix::Micro), Some(BaseUnit::Volt)),
        "H" => (None, Some(BaseUnit::Henry)),
        "mH" => (Some(SiPrefix::Milli), Some(BaseUnit::Henry)),
        "uH" | "\u{3bc}H" => (Some(SiPrefix::Micro), Some(BaseUnit::Henry)),
        "nH" => (Some(SiPrefix::Nano), Some(BaseUnit::Henry)),
        "pH" => (Some(SiPrefix::Pico), Some(BaseUnit::Henry)),
        "mm" => (Some(SiPrefix::Milli), Some(BaseUnit::Meter)),
        "GHz" => (Some(SiPrefix::Giga), Some(BaseUnit::Hertz)),
        "ps" => (Some(SiPrefix::Pico), Some(BaseUnit::Second)),
        "s" => (None, Some(BaseUnit::Second)),
        "ms" => (Some(SiPrefix::Milli), Some(BaseUnit::Second)),
        "us" | "\u{3bc}s" => (Some(SiPrefix::Micro), Some(BaseUnit::Second)),
        "ns" => (Some(SiPrefix::Nano), Some(BaseUnit::Second)),
        "R" => (None, Some(BaseUnit::Ohm)),
        "W" => (None, Some(BaseUnit::Watt)),
        "mW" => (Some(SiPrefix::Milli), Some(BaseUnit::Watt)),
        "uW" | "\u{3bc}W" => (Some(SiPrefix::Micro), Some(BaseUnit::Watt)),
        "C" | "°C" => (None, Some(BaseUnit::Celsius)),
        "Hz" => (None, Some(BaseUnit::Hertz)),
        "kHz" => (Some(SiPrefix::Kilo), Some(BaseUnit::Hertz)),
        "MHz" => (Some(SiPrefix::Mega), Some(BaseUnit::Hertz)),
        _ => return None,
    };
    Some((prefix, base))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    fn sp() -> Span {
        Span::new(0, 0)
    }

    #[test]
    fn values_are_read_as_engineers_write_them() {
        for (text, value, base) in [
            ("4k7", 4700.0, None),
            ("2R2", 2.2, Some(BaseUnit::Ohm)),
            ("3V3", 3.3, Some(BaseUnit::Volt)),
            ("4n7F", 4.7e-9, Some(BaseUnit::Farad)),
            ("1M", 1e6, None),
            ("10kΩ", 1e4, Some(BaseUnit::Ohm)),
            ("10\u{b5}H", 1e-5, Some(BaseUnit::Henry)),
            ("1e-6", 1e-6, None),
            ("5%", 0.05, None),
            ("10mm", 0.01, Some(BaseUnit::Meter)),
        ] {
            let parsed = parse_value(text, sp()).unwrap_or_else(|| panic!("{text}"));
            assert!((parsed.scaled() - value).abs() < value * 1e-9, "{text}: {}", parsed.scaled());
            assert_eq!(parsed.base, base, "{text}");
        }
        assert_eq!(parse_value("1N4148", sp()), None);
        assert_eq!(parse_value("10mm", sp()).unwrap().length_mm(), 10.0);
    }

    #[test]
    fn ngspice_gets_numbers_it_reads_alike() {
        for (text, spice) in [("10k", "10k"), ("1M", "1e6"), ("4k7", "4.7e3"), ("1F", "1e0"), ("1MHz", "1e6")] {
            assert_eq!(parse_value(text, sp()).unwrap().spice(), spice);
        }
    }

    #[test]
    fn parse_plain() {
        let v = parse_value("1.5", sp()).unwrap();
        assert_eq!(v.magnitude, 1.5);
        assert_eq!(v.prefix, None);
        assert_eq!(v.base, None);
        assert_eq!(v.scaled(), 1.5);
    }

    #[test]
    fn parse_prefixes() {
        assert!((parse_value("10k", sp()).unwrap().scaled() - 10e3).abs() < 1e-9);
        assert!((parse_value("100n", sp()).unwrap().scaled() - 100e-9).abs() < 1e-15);
        assert!((parse_value("2m", sp()).unwrap().scaled() - 2e-3).abs() < 1e-15);
        assert!((parse_value("1meg", sp()).unwrap().scaled() - 1e6).abs() < 1e-9);
        assert!((parse_value("35um", sp()).unwrap().scaled() - 35e-6).abs() < 1e-15);
        assert!((parse_value("1G", sp()).unwrap().scaled() - 1e9).abs() < 1e-6);
    }

    #[test]
    fn parse_base_units() {
        let v = parse_value("5V", sp()).unwrap();
        assert_eq!(v.base, Some(BaseUnit::Volt));
        assert_eq!(v.prefix, None);
        assert_eq!(v.scaled(), 5.0);

        let v = parse_value("100nF", sp()).unwrap();
        assert_eq!(v.base, Some(BaseUnit::Farad));
        assert_eq!(v.prefix, Some(SiPrefix::Nano));
        assert!((v.scaled() - 100e-9).abs() < 1e-15);
    }

    #[test]
    fn parse_invalid() {
        assert!(parse_value("abc", sp()).is_none());
        assert!(parse_value("", sp()).is_none());
        assert!(parse_value(".", sp()).is_none());
        assert!(parse_value("1..2", sp()).is_none());
        assert!(parse_value("10x", sp()).is_none());
    }

    #[test]
    fn scaled_matches_literal() {
        // 10k in a resistor context = 10000 ohms
        let v = parse_value("10k", sp()).unwrap();
        assert_eq!(v.scaled(), 10_000.0);
    }
}