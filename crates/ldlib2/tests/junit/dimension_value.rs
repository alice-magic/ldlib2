//! `DimensionValueTest` — a width or a height, as an amount.
//!
//! The words, and why `100px` is not `100.0px`, are in [`lpa_value`](crate::lpa_value).
//!
//! `50%` is `0.5` in Java and [`Length::Percent`]`(50.0)` here. The header of `style::values` says why: written
//! again it has to be what it was, and `33.33` through a hundredth and back is not. What the solver is given is
//! the fraction, so that is what is compared with Java's number.

use ldlib2::gui::ui::style::values::{Length, ValueKind};
use taffy::Dimension;

use crate::reads_back;

/// `testParseLength`, `testParseZero`, `testParseFloatingPoint`, `testParseSmallValues`,
/// `testParseLargeValues`, `testToStringLength`.
#[test]
fn an_amount_is_in_pixels_with_and_without_the_unit() {
    for (text, px, written) in [
        ("100px", 100.0, "100px"),
        ("50", 50.0, "50px"),
        ("-25px", -25.0, "-25px"),
        ("0", 0.0, "0px"),
        ("0px", 0.0, "0px"),
        ("12.5px", 12.5, "12.5px"),
        ("0.5px", 0.5, "0.5px"),
        ("9999px", 9999.0, "9999px"),
        ("100PX", 100.0, "100px"),
        ("  100px  ", 100.0, "100px"),
        // As Java writes it into a file.
        ("100.0px", 100.0, "100px"),
    ] {
        assert_eq!(Length::parse(text), Some(Length::Px(px)), "{text}");
        reads_back(ValueKind::Length, text, written);
    }
}

/// `testParsePercentage`, `testParseHundredPercent`, `testToStringPercent`, and the percentages of the others.
#[test]
fn a_percentage_is_a_fraction_to_the_solver_and_itself_when_written() {
    for (text, fraction, written) in [
        ("50%", 0.5, "50%"),
        ("0%", 0.0, "0%"),
        ("33.33%", 0.3333, "33.33%"),
        ("100%", 1.0, "100%"),
        ("0.1%", 0.001, "0.1%"),
        ("200%", 2.0, "200%"),
        ("50.0%", 0.5, "50%"),
    ] {
        let dimension = Length::parse(text).and_then(Length::to_dimension).unwrap();
        assert_eq!(dimension.tag(), Dimension::percent(0.0).tag(), "{text}");
        assert!((dimension.value() - fraction).abs() < 1e-6, "{text}");
        reads_back(ValueKind::Length, text, written);
    }
}
