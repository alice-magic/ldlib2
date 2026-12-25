//! `GridTemplateValueTest` — `grid-template-rows` and `grid-template-columns`: tracks, repeats, and the names of
//! the lines between them.
//!
//! Java asserts the sizes of three lists. `repeats` is [`GridTemplate::components`], and `names` is
//! [`GridTemplate::line_names`], one entry for each line and empty for one without a name. `simples` is not
//! here: it is the first list without the repeats, for a solver that did not know them.
//!
//! "Parser is lenient and skips invalid tokens", says `testParseInvalidSyntax`, and asserts that it does not.
//! It does not.

use ldlib2::gui::ui::style::values::{GridTemplate, ValueKind};
use taffy::GridTemplateComponent::Repeat;
use taffy::RepetitionCount;

use crate::reads_back;

#[track_caller]
fn parse(text: &str) -> GridTemplate {
    GridTemplate::parse(text).unwrap_or_else(|| panic!("{text} is malformed"))
}

/// `testParseSimpleTracks`, `testParseKeywords`, `testParseFitContent`, `testParseMinmax`,
/// `testParsePercentage`.
#[test]
fn a_list_of_tracks_has_no_names() {
    for (text, count) in [
        ("100px 1fr 2fr", 3),
        ("auto min-content max-content", 3),
        ("fit-content(200px)", 1),
        ("minmax(100px, 1fr)", 1),
        ("50% 25%", 2),
    ] {
        let template = parse(text);
        assert_eq!(template.components.len(), count, "{text}");
        assert!(template.line_names.is_empty(), "{text}");
        reads_back(ValueKind::GridTemplate, text, text);
    }
}

/// `testParseNamedLines` and `testParseComplexCombination`.
#[test]
fn a_name_is_that_of_the_line_it_stands_at() {
    let text = "[start] 100px [middle] 1fr [end]";
    let template = parse(text);
    assert_eq!(template.components.len(), 2);
    assert_eq!(template.line_names, [["start"], ["middle"], ["end"]]);
    reads_back(ValueKind::GridTemplate, text, text);

    // The lines in a repeat are its own, so for the template it is one step.
    let text = "[start] 100px repeat(2, 1fr) [end]";
    let template = parse(text);
    assert_eq!(template.components.len(), 2);
    let names: [&[&str]; 3] = [&["start"], &[], &["end"]];
    assert_eq!(template.line_names, names);
    reads_back(ValueKind::GridTemplate, text, text);
}

/// `testParseRepeatFunction`, `testParseAutoFillRepeat`, `testParseAutoFitRepeat`, `testParseNestedMinmax`.
#[test]
fn a_repeat_is_kept_as_one() {
    for (text, count) in [
        ("repeat(3, 1fr)", RepetitionCount::Count(3)),
        ("repeat(3, minmax(100px, 1fr))", RepetitionCount::Count(3)),
        (
            "repeat(auto-fill, minmax(100px, 1fr))",
            RepetitionCount::AutoFill,
        ),
        ("repeat(auto-fit, 200px)", RepetitionCount::AutoFit),
    ] {
        let template = parse(text);
        let [Repeat(repeat)] = &template.components[..] else {
            panic!("{text} is {template:?}");
        };
        assert_eq!((repeat.count, repeat.tracks.len()), (count, 1), "{text}");
        reads_back(ValueKind::GridTemplate, text, text);
    }
}

/// `testParseEmpty` and `testParseInvalidSyntax`.
#[test]
fn nothing_is_an_empty_template_and_nonsense_is_none() {
    assert_eq!(parse(""), GridTemplate::default());
    assert_eq!(GridTemplate::parse("invalid(syntax"), None);
}
