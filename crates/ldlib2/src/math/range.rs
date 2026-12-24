//! `math.Range` — an unordered pair of bounds, as a configurator slider stores them.
//!
//! The endpoints keep their Java [`Number`](crate::utils::Number) width so a config file writes
//! `5` back as `5` rather than `5.0`; [`Range::min`] and [`Range::max`] compare through
//! `as_f64`, which is what `getMin`/`getMax` do.

use serde::{Deserialize, Serialize};

use crate::utils::Number;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Range {
    pub a: Number,
    pub b: Number,
}

impl Range {
    pub const fn of(a: Number, b: Number) -> Self {
        Self { a, b }
    }

    /// A range of two `f64`s, for the callers that never cared about the width.
    pub fn of_f64(a: f64, b: f64) -> Self {
        Self {
            a: Number::Double(a),
            b: Number::Double(b),
        }
    }

    pub fn min(&self) -> Number {
        if self.a.as_f64() < self.b.as_f64() {
            self.a
        } else {
            self.b
        }
    }

    pub fn max(&self) -> Number {
        if self.a.as_f64() > self.b.as_f64() {
            self.a
        } else {
            self.b
        }
    }

    /// Whether `value` lies between the two endpoints, in either order.
    pub fn contains(&self, value: f64) -> bool {
        let low = self.min().as_f64();
        let high = self.max().as_f64();
        (low..=high).contains(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn min_and_max_order_the_pair() {
        let range = Range::of(Number::Int(9), Number::Int(2));
        assert_eq!(range.min(), Number::Int(2));
        assert_eq!(range.max(), Number::Int(9));
        assert!(range.contains(5.0));
        assert!(!range.contains(10.0));
    }

    #[test]
    fn an_inverted_range_still_works() {
        let range = Range::of_f64(-1.5, 3.5);
        assert_eq!(range.min().as_f64(), -1.5);
        assert_eq!(range.max().as_f64(), 3.5);
    }
}