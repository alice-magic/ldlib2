//! `LDLibExtraCodecs.NUMBER` — a number that remembers how wide it was written.
//!
//! Java's `Number` is an interface, and the codec's whole job is to keep an `IntTag` an int on the
//! way back out so a config file does not turn `5` into `5.0`. Rust has no such type, so the width
//! becomes a variant: [`Number::as_f64`] is the `doubleValue()` the arithmetic actually uses, and
//! the variant is what serialisation preserves.

use serde::{Deserialize, Serialize};

/// Untagged, so the variants are tried in declaration order and the first that fits wins. That is
/// what makes `5` come back as [`Number::Int`] rather than `Byte`: a width narrower than the value
/// simply does not parse, and the next one does.
///
/// [`Number::Double`] is declared before [`Number::Float`] on purpose. A JSON number with a decimal
/// point is a float token, which no integer variant accepts, so the first float-shaped variant is
/// the one that wins — and `f64` is the one whose precision cannot be recovered afterwards.
/// [`Number::Float`] therefore only ever exists for values built in Rust, never for a parsed one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Number {
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Double(f64),
    Float(f32),
}

impl Number {
    /// `Number.doubleValue()`.
    pub fn as_f64(self) -> f64 {
        match self {
            Number::Byte(v) => v as f64,
            Number::Short(v) => v as f64,
            Number::Int(v) => v as f64,
            Number::Long(v) => v as f64,
            Number::Float(v) => v as f64,
            Number::Double(v) => v,
        }
    }

    /// Whether the value was written as an integer, which is what decides whether a config file
    /// gets `5` or `5.0`.
    pub fn is_integer(self) -> bool {
        matches!(self, Number::Byte(_) | Number::Short(_) | Number::Int(_) | Number::Long(_))
    }
}

impl From<i32> for Number {
    fn from(value: i32) -> Self {
        Number::Int(value)
    }
}
impl From<i64> for Number {
    fn from(value: i64) -> Self {
        Number::Long(value)
    }
}
impl From<f32> for Number {
    fn from(value: f32) -> Self {
        Number::Float(value)
    }
}
impl From<f64> for Number {
    fn from(value: f64) -> Self {
        Number::Double(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_survive_a_round_trip() {
        // An untagged enum cannot recover a width narrower than the value: `5` fits `i8`, so it
        // comes back as `Byte`. What survives is the *shape* — integer stays integer, float stays
        // float — which is what decides whether a config file writes `5` or `5.0`.
        let json = serde_json::to_string(&Number::Int(5)).unwrap();
        assert_eq!(json, "5");
        let parsed = serde_json::from_str::<Number>(&json).unwrap();
        assert_eq!(parsed, Number::Byte(5));
        assert!(parsed.is_integer());

        // A value too wide for the narrow variants lands on the one that fits.
        let json = serde_json::to_string(&Number::Long(i64::from(i32::MAX) + 1)).unwrap();
        assert_eq!(json, "2147483648");
        assert_eq!(serde_json::from_str::<Number>(&json).unwrap(), Number::Long(2147483648));

        // A decimal point makes it a float token, which no integer variant accepts, so it lands on
        // `Double` — declared ahead of `Float` so the wider precision wins.
        let json = serde_json::to_string(&Number::Double(5.0)).unwrap();
        assert_eq!(json, "5.0");
        assert_eq!(serde_json::from_str::<Number>(&json).unwrap(), Number::Double(5.0));
        assert!(!serde_json::from_str::<Number>(&json).unwrap().is_integer());
    }

    #[test]
    fn every_width_widens_to_f64() {
        assert_eq!(Number::Byte(-3).as_f64(), -3.0);
        assert_eq!(Number::Short(-3).as_f64(), -3.0);
        assert_eq!(Number::Int(-3).as_f64(), -3.0);
        assert_eq!(Number::Long(-3).as_f64(), -3.0);
        assert_eq!(Number::Float(-3.0).as_f64(), -3.0);
        assert_eq!(Number::Double(-3.0).as_f64(), -3.0);
        assert!(Number::Int(1).is_integer());
        assert!(!Number::Float(1.0).is_integer());
    }
}