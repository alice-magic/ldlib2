//! `GridValueTest` — `grid-row` and `grid-column`: where an element begins and ends in a grid.
//!
//! `testParseInvalid` asserts nothing: "let's just ensure it doesn't crash". What the Java does with
//! `invalid syntax !` is in `parseNamedLine`, and here it is asserted: what does not end in a number is all
//! name.
//!
//! Not repeated: `style::values::grid_placements_read_and_write_back` has that these are written as they are
//! read. It does not look at what they were read as, which is what is here.

use ldlib2::gui::ui::style::values::{StyleValue, ValueKind};
use taffy::GridPlacement::{Auto, NamedLine, NamedSpan, Span};
use taffy::style_helpers::line;
use taffy::{GridPlacement, Line};

use crate::{read, reads_back};

fn named(name: &str, nth: i16) -> GridPlacement {
    NamedLine(name.to_owned(), nth)
}

fn until(name: &str, count: u16) -> GridPlacement {
    NamedSpan(name.to_owned(), count)
}

#[track_caller]
fn expect(text: &str, start: GridPlacement, end: GridPlacement) {
    let expected = StyleValue::GridLine(Line { start, end });
    assert_eq!(read(ValueKind::GridLine, text), Some(expected), "{text}");
}

/// `testParseAuto`, `testParseLineNumber`, `testParseNegativeLineNumber`, `testParseSpanNumber`,
/// `testParseNamedLine`, `testParseNamedLineWithOccurrence`, `testParseSpanNamedLine`,
/// `testParseSpanNamedLineWithCount`.
#[test]
fn a_start_alone_leaves_the_end_open() {
    expect("auto", Auto, Auto);
    expect("3", line(3), Auto);
    expect("-1", line(-1), Auto);
    expect("span 2", Span(2), Auto);
    expect("header", named("header", 1), Auto);
    expect("header 2", named("header", 2), Auto);
    expect("span header", until("header", 1), Auto);
    expect("span header 2", until("header", 2), Auto);
}

/// `testParseShorthandSyntax`, `testParseShorthandWithSpan`, `testParseShorthandWithNamedLines`,
/// `testParseComplexShorthand`, `testParseMixedShorthand`.
#[test]
fn a_slash_is_between_the_start_and_the_end() {
    expect("1 / 3", line(1), line(3));
    expect("1 / span 2", line(1), Span(2));
    expect("header / footer", named("header", 1), named("footer", 1));
    let (header, footer) = (named("header", 2), until("footer", 3));
    expect("header 2 / span footer 3", header, footer);
    expect("2 / header", line(2), named("header", 1));
    expect("header / 4", named("header", 1), line(4));
    expect("span 2 / footer", Span(2), named("footer", 1));
}

/// `testParseWhitespace` and `testParseEmpty`.
#[test]
fn space_is_only_between_words() {
    expect("  1  /  3  ", line(1), line(3));
    expect("  span   2  ", Span(2), Auto);
    expect("", Auto, Auto);
    expect("   ", Auto, Auto);
}

/// `testParseInvalid`, with an assertion.
#[test]
fn what_does_not_end_in_a_number_is_all_name() {
    expect("invalid syntax !", named("invalid syntax !", 1), Auto);
}

/// Those of `testRoundTripVariousSyntax` that the crate's own test does not have.
#[test]
fn a_placement_is_written_as_it_was() {
    for text in [
        "-1",
        "1 / 3",
        "1 / span 2",
        "header / footer",
        "span header",
        "header 2 / span footer 3",
    ] {
        reads_back(ValueKind::GridLine, text, text);
    }
    let auto = Line {
        start: Auto,
        end: Auto,
    };
    assert_eq!(StyleValue::GridLine(auto).to_json(), "auto");
}
