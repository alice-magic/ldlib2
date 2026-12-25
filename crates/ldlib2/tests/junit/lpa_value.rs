//! `LPAValueTest` — a margin or an inset: an amount, or one of five words.
//!
//! `LPAValue` and `DimensionValue` have the same grammar and are one type here, [`Length`]. So what both
//! tests assert is asserted once: the words here, and the amounts in [`dimension_value`](crate::dimension_value).
//!
//! - `100.0px` is what Java writes, and `100px` what is written here. Both are read as the same, so nothing
//!   that Java saved is lost. The `.0` is `Float.toString`'s and nobody's decision: `GridAutoValueTest` asserts
//!   `100px` for the same length.
//! - There is no null to read. Java makes `auto` of it, as of an empty text.
//!
//! Not repeated: that `""` is `auto` and an amount without a unit is in pixels, which
//! `style::values::lengths_read_in_every_unit` has.

use ldlib2::gui::ui::style::values::{Length, ValueKind};

use crate::{read, reads_back};

/// `testParseAuto`, `testParseMinContent`, `testParseMaxContent`, `testParseFitContent`, `testParseStretch`
/// and their part of `testRoundTripVariousSyntax`.
#[test]
fn every_word_is_read_and_written_as_itself() {
    for (text, length) in [
        ("auto", Length::Auto),
        ("min-content", Length::MinContent),
        ("max-content", Length::MaxContent),
        ("fit-content", Length::FitContent),
        ("stretch", Length::Stretch),
    ] {
        assert_eq!(Length::parse(text), Some(length), "{text}");
        reads_back(ValueKind::Length, text, text);
    }
}

/// `testParseCaseInsensitive` and `testParseWhitespace`.
#[test]
fn case_and_space_around_it_do_not_matter() {
    assert_eq!(Length::parse("AUTO"), Some(Length::Auto));
    assert_eq!(Length::parse("Min-Content"), Some(Length::MinContent));
    assert_eq!(Length::parse("  auto  "), Some(Length::Auto));
    assert_eq!(Length::parse("   "), Some(Length::Auto));
}

/// `testParseInvalid`.
#[test]
fn a_word_it_does_not_know_is_none() {
    assert_eq!(Length::parse("invalid"), None);
    assert_eq!(read(ValueKind::Length, "invalid"), None);
}
