//! `HierarchicalStyleMatcherTest` — a selector, by what it was read as and how it is written.
//!
//! - `parse` gives `None` where Java throws, so its three messages are one. They told apart an empty selector,
//!   one that ends in `>` and one that begins with it. A sheet says which selector it was, in
//!   [`LssWarning::Selector`](ldlib2::gui::ui::style::engine::LssWarning::Selector).
//! - `identity().left()` of a selector is in its [`SelectorType`].
//! - The comments of Java's test say `:hover` is `__hover__`. Its assertions say `__hovered__`, which is the
//!   class the UI sets, and they are right.
//!
//! Not repeated: the broken selectors and that `.__hovered__` is written `:hover`, which `style::engine` has in
//! `broken_selectors_are_none` and `selectors_print_as_they_are_read`.

use std::slice::from_ref;

use ldlib2::gui::ui::style::engine::{
    HierarchicalStyleMatcher, SelectorScope, SelectorType, StyleSelector,
};

#[track_caller]
fn parse(text: &str) -> HierarchicalStyleMatcher {
    HierarchicalStyleMatcher::parse(text).unwrap_or_else(|| panic!("{text} is malformed"))
}

/// The conditions of a selector that is about one element.
#[track_caller]
fn conditions(text: &str) -> Vec<StyleSelector> {
    let matcher = parse(text);
    let [group] = matcher.groups() else {
        panic!("{text} is about several");
    };
    group.matcher.0.clone()
}

fn any(kind: SelectorType) -> StyleSelector {
    let scope = SelectorScope::All;
    StyleSelector { kind, scope }
}

fn class(name: &str) -> StyleSelector {
    any(SelectorType::Class(name.to_owned()))
}

fn element(name: &str) -> SelectorType {
    SelectorType::Element(name.to_owned())
}

/// The `testParse_validSelector_…`, the `toString` of each `testPseudo_…`, and
/// `testToString_regularClassNotAffected`. Twice over, which is `testToString_stateClassRoundTrip`.
#[test]
fn a_selector_is_written_as_it_is_read() {
    for text in [
        "div",
        "div.class1",
        "div#myId",
        "div.class1.class2",
        "div#myId.class1",
        "div > span",
        "div span",
        "div:not(.class1)",
        "button:host :not(.label#id > child) > .class:host",
        "button:hover",
        "button:hover:focus",
        "button:my-state",
        "button:host",
        ".panel:hover",
        ".panel:hover > button:disabled",
        "div:hover span:focus",
        ".panel",
    ] {
        let written = parse(text).to_string();
        assert_eq!(written, text);
        assert_eq!(parse(&written), parse(text));
    }
}

/// `testPseudo_singleState_hover`, `testPseudo_multipleStates`, `testPseudo_customState`,
/// `testPseudo_classSelectorWithState`, `testPseudo_backwardCompat_explicitStateClass`,
/// `testPseudo_systemStateClasses_hovered_and_focused`.
#[test]
fn a_state_is_a_class_with_underscores() {
    let button = any(element("button"));
    for (text, classes) in [
        ("button:hover", &["__hovered__"][..]),
        ("button:hovered", &["__hovered__"]),
        ("button.__hovered__", &["__hovered__"]),
        ("button:focused", &["__focused__"]),
        ("button:hover:focus", &["__hovered__", "__focus__"]),
        ("button:my-state", &["__my-state__"]),
    ] {
        let mut expected = vec![button.clone()];
        expected.extend(classes.iter().map(|name| class(name)));
        assert_eq!(conditions(text), expected, "{text}");
    }
    let panel = [class("panel"), class("__hovered__")];
    assert_eq!(conditions(".panel:hover"), panel);
}

/// `testPseudo_scopeModifiersAreNotConvertedToClasses` and `testPseudo_scopeAndStateCombo`.
#[test]
fn a_scope_is_no_state() {
    let host = StyleSelector {
        kind: element("button"),
        scope: SelectorScope::Host,
    };
    assert_eq!(conditions("button:host"), from_ref(&host));
    assert_eq!(
        conditions("button:hover:host"),
        [host, class("__hovered__")],
        "the scope is that of the element, wherever it stands"
    );
}

/// `testPseudo_compoundSelectorWithChildCombinator`.
#[test]
fn a_child_knows_that_it_is_one() {
    let matcher = parse(".panel:hover > button:disabled");
    let groups = matcher.groups().iter();
    let is_child: Vec<_> = groups.map(|group| group.is_child_combinator).collect();
    assert_eq!(is_child, [false, true]);
}
