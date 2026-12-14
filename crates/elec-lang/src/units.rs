//! Unit-aware value parsing: `10k`, `100nF`, `35um`, `5V`, `1.5`, `2m`, `10meg`.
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
    let num_str = &text[num_start..i];
    // reject things like "1.2.3"
    if !num_str.contains('.') && !num_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let magnitude: f64 = num_str.parse().ok()?;
    let magnitude = if negative { -magnitude } else { magnitude };
    let suffix = &text[i..];
    let (prefix, base) = parse_suffix(suffix)?;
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
    // Multi-char suffixes first (case-sensitive per convention).
    let (prefix, base) = match s {
        "meg" => (Some(SiPrefix::Mega), None),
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
        "kOhm" | "kΩ" => (Some(SiPrefix::Kilo), Some(BaseUnit::Ohm)),
        "MOhm" | "MΩ" => (Some(SiPrefix::Mega), Some(BaseUnit::Ohm)),
        "mOhm" => (Some(SiPrefix::Milli), Some(BaseUnit::Ohm)),
        // standalone base units
        "V" => (None, Some(BaseUnit::Volt)),
        "kV" => (Some(SiPrefix::Kilo), Some(BaseUnit::Volt)),
        "mV" => (Some(SiPrefix::Milli), Some(BaseUnit::Volt)),
        "H" => (None, Some(BaseUnit::Henry)),
        "s" => (None, Some(BaseUnit::Second)),
        "ms" => (Some(SiPrefix::Milli), Some(BaseUnit::Second)),
        "us" | "\u{3bc}s" => (Some(SiPrefix::Micro), Some(BaseUnit::Second)),
        "ns" => (Some(SiPrefix::Nano), Some(BaseUnit::Second)),
        "R" => (None, Some(BaseUnit::Ohm)),
        "W" => (None, Some(BaseUnit::Ohm)), // watts as resistance alias is a stretch; keep for leniency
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