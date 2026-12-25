//! `ElementQuery`, `ElementBounds` and `uitest.target` — finding elements, and saying which one it was.
//!
//! Selectors and ids are `widget.rs`'s: a query starts from [`ModularUI::select`] and drops what it does not
//! want. What a selector can say has no filter here, so `withId`, `withClass` and `type` by name are `#id`,
//! `.class` and `button`.
//!
//! # What was dropped
//!
//! - `ElementRef`, an element with the selector it was found by. A [`UIElement`] is a handle already, and
//!   says itself whether it is focused, hovered or active. What only the harness knows is [`bounds_of`],
//!   [`path_of`], and [`Stage::text`] and [`Stage::value`].
//! - That a query looks again each time it is asked, for a step was made long before it ran. Here it is
//!   made where it is used.
//! - `withIdMatching`, for want of regular expressions: [`ElementQuery::filter`].
//! - `FieldAccess`, which reads and writes private fields by name. Rust has no reflection. What a widget
//!   declares of its state is [`Widget::save`], a map by name, and anything else a scenario wants to look
//!   at it can hold on to, for it made it.
//! - The corners of `ElementBounds`, which only the overlay of a recording looked at.
//! - `ElementPath.slug`, a path as the name of a file. A [`Capture`](super::Capture) is not a file.

use glam::{Mat4, Vec2};

use super::game::Stage;
use super::report::Failure;
use crate::gui::ui::style::engine::HierarchicalStyleMatcher;
use crate::gui::ui::widget::{ModularUI, UIElement, Widget};
use crate::nodegraph::gui::Area;

/// How many of too many matches an error names.
const NAMED_MATCHES: usize = 5;

/// `ElementBounds.of` — the box around an element where it is seen, with its transform and those it is in.
/// [`UIElement::rect`] is where it was laid out, which for something in a zoomed canvas is elsewhere.
pub fn bounds_of(element: &UIElement) -> Area {
    project(
        &element.local_to_world(),
        element.position(),
        element.size(),
    )
}

/// The box around a box that `pose` moves.
pub(super) fn project(pose: &Mat4, position: Vec2, size: Vec2) -> Area {
    let corners = [Vec2::ZERO, size.with_y(0.0), size, size.with_x(0.0)];
    let seen = corners.map(|corner| {
        let corner = pose.transform_point3((position + corner).extend(0.0));
        corner.truncate()
    });
    Area::around(seen).unwrap_or_default()
}

/// `ElementRef.isVisible`. Whether what it is in is shown is not looked at.
pub(super) fn is_shown(element: &UIElement) -> bool {
    element.is_visible() && element.is_displayed()
}

/// `button#go`, for messages.
pub(super) fn label_of(element: &UIElement) -> String {
    let id = element.id();
    let mark = if id.is_empty() { "" } else { "#" };
    format!("{}{mark}{id}", element.element_name())
}

/// `ElementPath.of` — names an element in a way that is the same in every run:
/// `/element#root:0/button#go.primary:2`, each with its id, its classes and its place among its siblings.
/// The classes that come and go, like `__hovered__`, are left out.
pub fn path_of(element: &UIElement) -> String {
    let mut path = String::new();
    for part in element.path() {
        path += &format!("/{}", label_of(&part));
        let mut classes = part.classes();
        classes.retain(|class| !is_state(class));
        classes.sort_unstable();
        for class in classes {
            path += &format!(".{class}");
        }
        path += &format!(":{}", part.sibling_index().unwrap_or(0));
    }
    path
}

/// `ElementPath.resolve` — the element a report names, or `None` when the UI has no such one now.
pub fn at_path(ui: &ModularUI, path: &str) -> Option<UIElement> {
    let elements = ui.elements();
    elements
        .into_iter()
        .find(|element| path_of(element) == path)
}

/// `ElementPath.isStateClass`.
fn is_state(class: &str) -> bool {
    class.len() > 4 && class.starts_with("__") && class.ends_with("__")
}

/// `ElementRef.stateClasses` — `__hovered__` and its likes.
pub(super) fn state_of(element: &UIElement) -> Vec<String> {
    let mut classes = element.classes();
    classes.retain(|class| is_state(class));
    classes.sort_unstable();
    classes
}

/// `Selectors.validate` — refuses what the matcher would skip instead. It reads `#a, #b` as `#a #b`, which
/// matches nothing, and a scenario would take that for an element that is gone.
fn check_selector(selector: &str) -> Result<(), Failure> {
    let refuse = |why: &str| Err(Failure::new(format!("'{selector}' {why}")));
    if selector.trim().is_empty() {
        return refuse("is no selector");
    }
    if selector.contains(',') {
        return refuse("is a list of selectors; look for each of them");
    }
    if selector.contains('[') {
        return refuse("selects by an attribute; use filter() or with_text()");
    }
    let mut calls = selector.match_indices('(');
    if calls.any(|(at, _)| !selector[..at].to_ascii_lowercase().ends_with(":not")) {
        return refuse("has a pseudo-class that is not :not(); for :nth-child there is nth()");
    }
    let is_known = |c: char| c.is_ascii_alphanumeric() || " _-#.:*>()".contains(c);
    let is_closed = selector.matches('(').count() == selector.matches(')').count();
    let is_read = HierarchicalStyleMatcher::parse(selector).is_some();
    if !(selector.chars().all(is_known) && is_closed && is_read) {
        return refuse("is no selector");
    }
    Ok(())
}

/// `ElementQuery` — the elements a selector matches, without those that a filter drops.
#[derive(Clone)]
pub struct ElementQuery<'a> {
    stage: &'a Stage,
    found: Vec<UIElement>,
    /// What was asked for, for messages.
    asked: String,
}

impl<'a> ElementQuery<'a> {
    /// `ctx.in(ui, selector)` — what `selector` matches in any UI.
    ///
    /// # Errors
    ///
    /// For a selector the style engine does not know.
    pub fn new(stage: &'a Stage, ui: &ModularUI, selector: &str) -> Result<Self, Failure> {
        check_selector(selector)?;
        Ok(Self {
            stage,
            found: ui.select(selector),
            asked: selector.to_owned(),
        })
    }

    /// `where` — those of which `keep` is true. `what` says so in a message.
    pub fn filter(mut self, what: &str, keep: impl Fn(&UIElement) -> bool) -> Self {
        self.found.retain(|element| keep(element));
        self.asked += &format!(" ({what})");
        self
    }

    /// `type` — those that are a `W`.
    pub fn of<W: Widget>(self) -> Self {
        let name = std::any::type_name::<W>();
        let name = name.rsplit("::").next().unwrap_or(name);
        self.filter(name, |element| element.widget::<W>().is_some())
    }

    /// `excludeInternal` — those that are not a part of a widget.
    pub fn exclude_internal(self) -> Self {
        self.filter("not internal", |element| !element.is_internal())
    }

    /// `withText` — those that [say](Stage::text) just that. Not the caption in a button, for the button is
    /// who says it.
    pub fn with_text(self, text: &str) -> Self {
        let stage = self.stage;
        self.exclude_internal()
            .filter(&format!("says '{text}'"), |own| stage.text(own) == text)
    }

    /// `withTextContaining`.
    pub fn with_text_containing(self, part: &str) -> Self {
        let stage = self.stage;
        self.exclude_internal()
            .filter(&format!("says '…{part}…'"), |own| {
                stage.text(own).contains(part)
            })
    }

    /// `nth` — only the one at that place, counted from zero.
    pub fn nth(mut self, index: usize) -> Self {
        self.found = self.found.into_iter().skip(index).take(1).collect();
        self.asked += &format!(" (number {index})");
        self
    }

    /// `list` and `count`, in document order.
    pub fn list(self) -> Vec<UIElement> {
        self.found
    }

    /// `one`.
    ///
    /// # Errors
    ///
    /// When there is none, or more than one: whoever asked thinks of a certain element, and any of them
    /// would be a guess.
    pub fn one(self) -> Result<UIElement, Failure> {
        if let [element] = &self.found[..] {
            return Ok(element.clone());
        }
        if self.found.is_empty() {
            return Err(Failure::new(format!("Nothing matches {}", self.asked)));
        }
        let names = self.found.iter().take(NAMED_MATCHES).map(label_of);
        let names: Vec<_> = names.collect();
        let rest = if self.found.len() > NAMED_MATCHES {
            ", …"
        } else {
            ""
        };
        Err(Failure::new(format!(
            "{} elements match {}: {}{rest}",
            self.found.len(),
            self.asked,
            names.join(", ")
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gui::ui::elements::controls::Button;
    use crate::math::Size;
    use std::time::Instant;

    const LIST: &str = r#"<ui><root id="root" style="width: 100; height: 100">
        <button id="save" class="wide b a" text="Save"/>
        <button text="Save as"/>
        <button text="Quit"/>
        <element id="box" style="width: 20; height: 10"/>
    </root></ui>"#;

    fn open(stage: &Stage, xml: &str) -> ModularUI {
        let ui = ModularUI::new(stage.load(xml).unwrap(), Instant::now());
        ui.init(Size::of(100, 100));
        ui
    }

    #[test]
    fn a_query_that_matches_nothing_says_so() {
        let stage = Stage::new(());
        let ui = open(&stage, LIST);
        let query = |selector| ElementQuery::new(&stage, &ui, selector);
        assert!(query("#gone").unwrap().list().is_empty());
        let none = query("#gone").unwrap().one().unwrap_err();
        assert_eq!(none.to_string(), "Nothing matches #gone");
        let none = query("button").unwrap().with_text("Open").nth(0).one();
        let none = none.unwrap_err().to_string();
        assert_eq!(
            none,
            "Nothing matches button (not internal) (says 'Open') (number 0)"
        );
        assert!(query("button").unwrap().nth(7).one().is_err());
    }

    #[test]
    fn one_that_matches_several_does_not_pick() {
        let stage = Stage::new(());
        let ui = open(&stage, LIST);
        let query = |selector| ElementQuery::new(&stage, &ui, selector).unwrap();
        let several = query("button").one().unwrap_err().to_string();
        assert_eq!(
            several,
            "3 elements match button: button#save, button, button"
        );
        assert!(query("*").one().unwrap_err().to_string().ends_with(", …"));
        let save = query("*").with_text("Save").one().unwrap();
        assert_eq!(*save.id(), *"save", "and not the caption in it");
        assert_eq!(query("*").with_text_containing("Save").list().len(), 2);
        assert_eq!(query("*").of::<Button>().list().len(), 3);
        assert_eq!(
            *query("*").of::<Button>().nth(0).one().unwrap().id(),
            *"save"
        );
    }

    #[test]
    fn what_the_matcher_would_skip_is_refused() {
        let stage = Stage::new(());
        let ui = open(&stage, LIST);
        for wrong in [
            "#save >",
            "#",
            ":not()",
            ":not(#save",
            "#a ~ #b",
            "",
            " ",
            "#a, #b",
            "a[b]",
            "a:nth-child(2)",
            ":not(a):b(c)",
        ] {
            assert!(ElementQuery::new(&stage, &ui, wrong).is_err(), "{wrong}");
        }
        for right in ["button:not(.wide)", "#root > button", "*:NOT(.wide)"] {
            assert!(ElementQuery::new(&stage, &ui, right).is_ok(), "{right}");
        }
    }

    #[test]
    fn a_path_names_an_element_until_the_tree_is_another() {
        let stage = Stage::new(());
        let ui = open(&stage, LIST);
        let save = ui.find("save").unwrap();
        let path = path_of(&save);
        assert_eq!(path, "/element#root:0/button#save.a.b.wide:0");
        save.add_class("__hovered__");
        assert_eq!(path_of(&save), path);
        assert_eq!(state_of(&save), ["__hovered__"]);
        for element in ui.elements() {
            assert_eq!(at_path(&ui, &path_of(&element)), Some(element));
        }
        ui.root().remove_child(&save);
        assert_eq!(at_path(&ui, &path), None);
        assert_eq!(at_path(&ui, ""), None);
    }

    #[test]
    fn bounds_are_where_it_is_seen() {
        let stage = Stage::new(());
        let ui = open(&stage, LIST);
        let element = ui.find("box").unwrap();
        let laid_out = Area::new(element.position(), element.size());
        assert_eq!(bounds_of(&element), laid_out);
        assert!(ui.root().style().lss("transform", "scale(0.5)"));
        ui.settle();
        let seen = bounds_of(&element);
        assert!((seen.size() - Vec2::new(10.0, 5.0)).length() < 1e-3);
        assert_eq!(ui.hit_test(seen.center()), Some(element));
    }
}
