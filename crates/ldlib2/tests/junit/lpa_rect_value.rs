//! `LPARectValueTest` — margin and padding, with one to four sides.
//!
//! Not repeated: the order of four sides and which shorthand is written, which
//! `style::values::lengths_read_in_every_unit` has for pixels. Here the sides are of different kinds.
//!
//! `testRoundTripShorthandOptimization` makes its rectangles without the parser, and so does the last test here.

use ldlib2::gui::ui::style::values::{Length, StyleValue, ValueKind};
use taffy::Rect as Edges;

use crate::{read, reads_back};

/// The sides, clockwise from the top.
#[track_caller]
fn sides(text: &str) -> [Length; 4] {
    let Some(StyleValue::LengthRect(edges)) = read(ValueKind::LengthRect, text) else {
        panic!("{text} is malformed");
    };
    [edges.top, edges.right, edges.bottom, edges.left]
}

/// `testParseSingleValue`, `testParseTwoValues`, `testParseThreeValues`, `testParseWhitespace`,
/// `testParseEmpty`.
#[test]
fn sides_that_are_left_out_are_those_across() {
    let px = |sides: [f32; 4]| sides.map(Length::Px);
    assert_eq!(sides("10px"), px([10.0; 4]));
    assert_eq!(sides("10px 20px"), px([10.0, 20.0, 10.0, 20.0]));
    assert_eq!(sides("10px 20px 30px"), px([10.0, 20.0, 30.0, 20.0]));
    assert_eq!(sides("  10px   20px  "), sides("10px 20px"));
    assert_eq!(sides(""), [Length::Auto; 4]);
    assert_eq!(sides("auto"), [Length::Auto; 4]);
}

/// `testParseMixedUnits` and `testParseIntrinsicSizing`.
#[test]
fn each_side_may_be_of_another_kind() {
    assert_eq!(
        sides("10px 50% auto 20px"),
        [
            Length::Px(10.0),
            Length::Percent(50.0),
            Length::Auto,
            Length::Px(20.0)
        ]
    );
    let words = "min-content max-content fit-content stretch";
    assert_eq!(
        sides(words),
        [
            Length::MinContent,
            Length::MaxContent,
            Length::FitContent,
            Length::Stretch
        ]
    );
    for text in [words, "10px 50% auto 20px", "auto", "50%", "min-content"] {
        reads_back(ValueKind::LengthRect, text, text);
    }
}

/// `testParseInvalid`: one bad side is not left out, it costs all of them.
#[test]
fn a_bad_side_makes_all_of_it_malformed() {
    assert_eq!(read(ValueKind::LengthRect, "10px invalid 20px"), None);
}

/// `testRoundTripShorthandOptimization`.
#[test]
fn a_rectangle_from_code_is_written_as_short_as_it_can_be() {
    let written = |[top, right, bottom, left]: [f32; 4]| {
        let edges = Edges {
            top,
            right,
            bottom,
            left,
        };
        StyleValue::LengthRect(edges.map(Length::Px)).to_json()
    };
    assert_eq!(written([10.0; 4]), "10px");
    assert_eq!(written([10.0, 20.0, 10.0, 20.0]), "10px 20px");
    assert_eq!(written([10.0, 20.0, 30.0, 20.0]), "10px 20px 30px");
    assert_eq!(written([10.0, 20.0, 30.0, 40.0]), "10px 20px 30px 40px");
}
