//! `GridAutoValueTest` — `grid-auto-rows` and `grid-auto-columns`: the tracks a grid adds by itself.
//!
//! Not repeated: `testParseInvalidSkipsToken`. That a track nobody can read is left out is in
//! `style::values::grid_templates_read_and_write_back`.
//!
//! A track of this and one of a template go through the same parser here. In Java one is a copy of the other,
//! and [`grid_template_value`](crate::grid_template_value) asserts the same of its copy.

use ldlib2::gui::ui::style::values::{StyleValue, ValueKind};
use taffy::style_helpers::{TaffyAuto, fit_content, fr, length, minmax, percent};
use taffy::{LengthPercentage, TrackSizingFunction};

use crate::{read, reads_back};

fn tracks(text: &str) -> Vec<TrackSizingFunction> {
    match read(ValueKind::GridAuto, text) {
        Some(StyleValue::GridAuto(tracks)) => tracks,
        other => panic!("{text} is {other:?}"),
    }
}

/// `testParseSingleTrack`, `testParseMultipleTracks`, `testParseKeywords`, `testParseFlexValues`,
/// `testParseMinmax`, `testParseFitContent`, `testParsePercentage`, `testParseComplexCombination`.
#[test]
fn tracks_are_written_as_they_are_read() {
    for (text, count) in [
        ("100px", 1),
        ("100px 1fr auto", 3),
        ("auto min-content max-content", 3),
        ("1fr 2fr 3fr", 3),
        ("minmax(100px, 1fr)", 1),
        ("fit-content(200px)", 1),
        ("50% 25%", 2),
        ("minmax(100px, 1fr) auto fit-content(300px)", 3),
    ] {
        assert_eq!(tracks(text).len(), count, "{text}");
        reads_back(ValueKind::GridAuto, text, text);
    }
}

/// The same, by what the solver is told. Java counts them.
#[test]
fn a_track_is_what_it_says() {
    assert_eq!(
        tracks("100px 2fr auto 25%"),
        [
            length(100.0_f32),
            fr(2.0_f32),
            TrackSizingFunction::AUTO,
            percent(0.25_f32)
        ]
    );
    assert_eq!(
        tracks("minmax(100px, 1fr) fit-content(200px)"),
        [
            minmax(length(100.0_f32), fr(1.0_f32)),
            fit_content(LengthPercentage::length(200.0))
        ]
    );
}

/// `testParseEmpty`.
#[test]
fn nothing_is_no_tracks() {
    assert_eq!(tracks(""), []);
}
