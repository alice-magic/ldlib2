//! `DimensionSizeValueTest` — a width and a height in one property.
//!
//! `LPSizeValueTest` asserts most of this again, for the size that takes no words. So whatever both have is
//! asserted here for both, and [`lp_size_value`](crate::lp_size_value) has where they part.
//!
//! A size is written as in [`lpa_value`](crate::lpa_value): `10px`, where Java has `10.0px`.

use ldlib2::gui::ui::style::values::{Length, StyleValue, ValueKind};
use taffy::Size;

use crate::{read, reads_back};

const BOTH: [ValueKind; 2] = [ValueKind::LengthSize, ValueKind::DefiniteSize];

#[track_caller]
pub fn size(kind: ValueKind, text: &str) -> [Length; 2] {
    let Some(StyleValue::LengthSize(size)) = read(kind, text) else {
        panic!("{text} is malformed");
    };
    [size.width, size.height]
}

/// `testParseSingleValue`, `testParseTwoValues`, `testParseMixedUnits`, `testParsePercentages`,
/// `testParseZero`, `testParseFloatingPoint`, `testParseNegativeValues`, `testParseUnitless`,
/// `testParseCaseInsensitive`, `testParseWhitespace`, `testParseHundredPercent`, `testParseSmallValues`,
/// `testParseLargeValues` and `testRoundTripVariousSyntax`, of both.
#[test]
fn a_width_comes_first_and_one_amount_is_both() {
    let (px, percent) = (Length::Px, Length::Percent);
    for kind in BOTH {
        for (text, expected, written) in [
            ("10px", [px(10.0); 2], "10px"),
            ("10px 20px", [px(10.0), px(20.0)], "10px 20px"),
            ("10px 50%", [px(10.0), percent(50.0)], "10px 50%"),
            ("50%", [percent(50.0); 2], "50%"),
            ("50% 75%", [percent(50.0), percent(75.0)], "50% 75%"),
            ("100% 100%", [percent(100.0); 2], "100%"),
            ("0", [px(0.0); 2], "0px"),
            ("-10px -5px", [px(-10.0), px(-5.0)], "-10px -5px"),
            ("100 200", [px(100.0), px(200.0)], "100px 200px"),
            ("100PX 50%", [px(100.0), percent(50.0)], "100px 50%"),
            ("  10px     20px  ", [px(10.0), px(20.0)], "10px 20px"),
            ("12.5px 33.33%", [px(12.5), percent(33.33)], "12.5px 33.33%"),
            ("0.5px 0.1%", [px(0.5), percent(0.1)], "0.5px 0.1%"),
            ("9999px 200%", [px(9999.0), percent(200.0)], "9999px 200%"),
        ] {
            assert_eq!(size(kind, text), expected, "{kind:?} from {text}");
            reads_back(kind, text, written);
        }
    }
}

/// `testParseTooManyValues`, of both. CSS would refuse it.
#[test]
fn a_third_amount_is_not_looked_at() {
    for kind in BOTH {
        assert_eq!(size(kind, "10px 20px 30px"), size(kind, "10px 20px"));
        assert_eq!(size(kind, "10px 20px junk"), size(kind, "10px 20px"));
    }
}

/// `testParseAuto`, `testParseMixedWithAuto`, `testParseAllAutoVariations`, `testParseEmpty`.
#[test]
fn either_may_be_auto() {
    let kind = ValueKind::LengthSize;
    for text in ["auto", "auto auto", "AUTO", "  auto  ", ""] {
        assert_eq!(size(kind, text), [Length::Auto; 2], "{text:?}");
        reads_back(kind, text, "auto");
    }
    assert_eq!(size(kind, "auto 100px"), [Length::Auto, Length::Px(100.0)]);
    reads_back(kind, "auto 100px", "auto 100px");
    reads_back(kind, "100px auto", "100px auto");
}

/// `testToStringOptimization`, `testToStringMixedUnits`, `testToStringMixedWithAuto`: of sizes no text was
/// read for.
#[test]
fn a_size_from_code_is_written_once_when_both_are_the_same() {
    let written = |width, height| StyleValue::LengthSize(Size { width, height }).to_json();
    let ten = Length::Px(10.0);
    assert_eq!(written(ten, ten), "10px");
    assert_eq!(written(Length::Auto, Length::Auto), "auto");
    assert_eq!(written(ten, Length::Px(20.0)), "10px 20px");
    assert_eq!(written(ten, Length::Percent(50.0)), "10px 50%");
    assert_eq!(written(Length::Auto, Length::Px(100.0)), "auto 100px");
}
