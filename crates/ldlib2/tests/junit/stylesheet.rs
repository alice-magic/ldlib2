//! `StylesheetTest` — text to rules.
//!
//! `rules.size()` is asked of [`Stylesheet::rules`], and `containsKey` is
//! [`declaration`](ldlib2::gui::ui::style::engine::StyleRule::declaration). The registry is an argument here, so
//! there is no `setUp`.
//!
//! - `background: color(0xff0000ff)` is no texture, in Java neither: `color(…)` goes after one. Java's tests
//!   assert only that the rule has the property, which it does either way, for a value is read when somebody
//!   wants it there. Here it is read at once, so what is said is both halves: the property is declared, and has
//!   no value.
//! - The comment in `testParseInvalidPropertyValue` says that a bad value is skipped. It is not. It takes part,
//!   and the property is as if it was never set: `style::engine::a_malformed_value_hides_what_is_under_it`.
//! - `testParseWithComments` "documents that comments are not supported", with a sheet that has none in it. They
//!   are supported, by Java's `Stylesheet.parse` as well.
//!
//! Not repeated: `testParseEmptyStylesheet`, `testParsePropertiesWithoutSemicolon`, `testParseWithComments`,
//! and that a removed rule is gone. `style::engine` has them in `a_sheet_may_be_empty`,
//! `a_missing_semicolon_takes_the_next_line_along`, `what_cannot_be_used_is_said_and_the_rest_works` and
//! `sheets_are_edited_in_place`.

use std::rc::Rc;

use ldlib2::gui::ui::style::engine::{HierarchicalStyleMatcher, LssWarning, StyleRule, Stylesheet};
use ldlib2::gui::ui::style::properties::{PropertyId, PropertyRegistry as P};
use ldlib2::gui::ui::style::values::StyleValue;

fn parse(lss: &str) -> Stylesheet {
    Stylesheet::parse(&P::with_builtins(), lss)
}

/// What each rule is about, in order.
fn selectors(sheet: &Stylesheet) -> Vec<String> {
    let rules = sheet.rules().into_iter();
    rules.map(|rule| rule.matcher.to_string()).collect()
}

/// Asserts that a sheet is one rule with these values and no others.
#[track_caller]
fn declares(lss: &str, expected: &[(PropertyId, StyleValue)]) {
    let sheet = parse(lss);
    let [rule] = &sheet.rules()[..] else {
        panic!("{lss} is not one rule");
    };
    assert_eq!(rule.declarations.len(), expected.len(), "{lss}");
    for (property, value) in expected {
        let own = rule.declaration(*property).unwrap();
        assert_eq!(own.value.as_ref(), Some(value), "{}", own.raw);
    }
}

fn color(rgb: u32) -> StyleValue {
    StyleValue::Color((0xff00_0000 | rgb) as i32)
}

/// `testParseMultipleProperties`, `testParseBooleanProperties`, `testParseFloatProperties`,
/// `testParseIntegerProperties`, `testParseColorProperties`: with their values, which Java does not look at.
#[test]
fn a_property_is_read_as_what_it_is() {
    declares(
        ".element { z-index: 10; text-shadow: false; font-size: 12.5; }",
        &[
            (P::Z_INDEX, 10.into()),
            (P::TEXT_SHADOW, false.into()),
            (P::FONT_SIZE, 12.5_f32.into()),
        ],
    );
    declares(
        ".element { text-shadow: true; allow-zoom: false; }",
        &[(P::TEXT_SHADOW, true.into()), (P::ALLOW_ZOOM, false.into())],
    );
    declares(
        ".element { font-size: 14.5; line-spacing: 1.2; percentage: 75.5; }",
        &[
            (P::FONT_SIZE, 14.5_f32.into()),
            (P::LINE_SPACING, 1.2_f32.into()),
            (P::PERCENTAGE, 75.5_f32.into()),
        ],
    );
    declares(
        ".element { z-index: 100; max-item: 10; }",
        &[(P::Z_INDEX, 100.into()), (P::MAX_ITEM, 10.into())],
    );
    declares(
        ".element { text-color: #ff0000; error-color: #00ff00; }",
        &[
            (P::TEXT_COLOR, color(0xff_0000)),
            (P::ERROR_COLOR, color(0x00_ff00)),
        ],
    );
}

/// `testParseSingleRule` and `testParseWithWhitespace`.
#[test]
fn space_goes_anywhere_between() {
    let sheet = parse(
        "

        .button   {
            background   :   color(0xff0000ff)  ;
            z-index  :  10  ;
        }

        ",
    );
    assert_eq!(selectors(&sheet), [".button"]);
    let rule = &sheet.rules()[0];
    assert_eq!(rule.declarations.len(), 2);
    assert_eq!(rule.declaration(P::Z_INDEX).unwrap().value, Some(10.into()));
    let background = rule.declaration(P::BACKGROUND).unwrap();
    assert_eq!(background.raw, "color(0xff0000ff)");
    assert_eq!(background.value, None);
}

/// `testParseMultipleRules`, `testParseMultipleSelectors`, `testParseHierarchicalSelector`,
/// `testParseEmptyRule`, `testParseComplexStylesheet`.
#[test]
fn every_selector_of_a_list_is_a_rule_with_the_whole_block() {
    let sheet = parse(".button, .link, .item { z-index: 5; }");
    assert_eq!(selectors(&sheet), [".button", ".link", ".item"]);
    for rule in sheet.rules() {
        let own = rule.declaration(P::Z_INDEX).unwrap();
        assert_eq!(own.value, Some(5.into()));
    }

    let sheet = parse(
        "
        .button, .link { background: color(0xff0000ff); z-index: 10; }

        .container .item { font-size: 14; text-color: #ffffff; text-shadow: true; }

        #special { percentage: 50.5; }

        .element { }
        ",
    );
    assert_eq!(
        selectors(&sheet),
        [
            ".button",
            ".link",
            ".container .item",
            "#special",
            ".element"
        ]
    );
    let counts: Vec<_> = sheet
        .rules()
        .iter()
        .map(|rule| rule.declarations.len())
        .collect();
    assert_eq!(counts, [2, 2, 3, 1, 0]);
}

/// `testParseInvalidProperty` and `testParseInvalidPropertyValue`.
#[test]
fn what_nobody_knows_is_left_out_and_what_nobody_can_read_has_no_value() {
    let sheet = parse(".element { invalid-property: somevalue; z-index: 5; }");
    let rule = &sheet.rules()[0];
    assert_eq!(rule.declarations.len(), 1);
    assert!(rule.declaration(P::Z_INDEX).is_some());
    let unknown = LssWarning::Property("invalid-property".to_owned());
    assert_eq!(sheet.warnings(), [unknown]);

    let sheet = parse(".element { z-index: not-a-number; font-size: 12.5; }");
    let rule = &sheet.rules()[0];
    assert_eq!(rule.declaration(P::Z_INDEX).unwrap().value, None);
    assert_eq!(
        rule.declaration(P::FONT_SIZE).unwrap().value,
        Some(12.5_f32.into())
    );
}

/// `testMergeStylesheets`, `testAddAndRemoveRule`, `testClearStylesheet`.
#[test]
fn a_sheet_can_be_put_together_and_emptied() {
    let sheet = parse(".button { z-index: 5; }");
    sheet.merge(&parse(".text { font-size: 12; }"));
    assert_eq!(selectors(&sheet), [".button", ".text"]);
    sheet.clear();
    assert_eq!(selectors(&sheet), [""; 0]);

    let matcher = HierarchicalStyleMatcher::parse(".button").unwrap();
    let rule = Rc::new(StyleRule::new(matcher, Rc::default()));
    sheet.add_rule(Rc::clone(&rule));
    assert_eq!(selectors(&sheet), [".button"]);
    assert!(sheet.remove_rule(&rule));
    assert!(sheet.rules().is_empty() && !sheet.remove_rule(&rule));
}
