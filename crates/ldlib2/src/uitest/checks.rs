//! The other half of `ScenarioBuilder` — what a scenario waits for, and what it says should be.
//!
//! # Checks
//!
//! A check that does not hold is noted, and the scenario goes on. For one it cannot go on without there is
//! [`TestContext::require`]. `assert!` works too, and says less: a panic ends the scenario.
//!
//! The ones by name are for what is looked for by a selector. If that finds nothing, or several, the check
//! does not hold and says why. In Java some do that, and some throw.
//!
//! `checkScreen` and `awaitScreen` ask for the class of a screen, and there are none. `checkServer`,
//! `waitUntilServer`, `serverGet` and `serverTicks` are the same without `Server`: a scenario holds both
//! sides, see [`super::wire`]. So are `awaitModularUI`, which here is over when
//! [`TestContext::open`] returns, and all that is about blocks, items and players.

use std::fmt::Debug;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, to_value};

use super::context::TestContext;
use super::report::{CheckResult, Failure, StepKind};
use super::target::{bounds_of, is_shown, state_of};
use crate::gui::ui::widget::UIElement;
use crate::nodegraph::gui::Area;

impl TestContext {
    // ---- waiting ----

    /// `repeat` — turns frames until `poll` is `Ok`. What it says until then is what the scenario was still
    /// waiting for, should it wait for longer than [`timeout_ms`](super::ScenarioOptions::timeout_ms).
    ///
    /// # Errors
    ///
    /// When it did.
    pub fn wait(
        &mut self,
        name: &str,
        mut poll: impl FnMut(&Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        self.run_step(StepKind::Wait, format!("wait for {name}"), |t| {
            let start = t.elapsed();
            let limit = Duration::from_millis(t.options.timeout_ms);
            while let Err(still) = poll(t) {
                if t.elapsed() - start >= limit {
                    let ms = limit.as_millis();
                    return Err(Failure::new(format!("After {ms} ms, still: {still}")));
                }
                t.frame()?;
            }
            Ok(())
        })
    }

    /// `waitUntil`.
    ///
    /// # Errors
    ///
    /// When it never holds.
    pub fn wait_until(
        &mut self,
        what: &str,
        mut holds: impl FnMut(&Self) -> bool,
    ) -> Result<(), Failure> {
        self.wait(what, |t| {
            let is_so = holds(t);
            is_so.then_some(()).ok_or_else(|| Failure::new(what))
        })
    }

    /// `waitForSync` and `MPScenarioBuilder.sync` — until two sides have the same value. When they never do,
    /// both are in the message, which says who is behind.
    ///
    /// # Errors
    ///
    /// When they never do.
    pub fn wait_for_sync<T: PartialEq + Debug>(
        &mut self,
        what: &str,
        mut server: impl FnMut(&Self) -> T,
        mut client: impl FnMut(&Self) -> T,
    ) -> Result<(), Failure> {
        self.wait(what, |t| {
            let (server, client) = (server(t), client(t));
            if server == client {
                return Ok(());
            }
            Err(Failure::new(format!(
                "{what}: the server has {server:?}, and the client {client:?}"
            )))
        })
    }

    /// `awaitElement` — until a selector matches something.
    ///
    /// # Errors
    ///
    /// When it never does.
    pub fn wait_for(&mut self, selector: &str) -> Result<(), Failure> {
        self.wait(selector, |t| match t.count(selector)? {
            0 => Err(Failure::new(format!("Nothing matches {selector}"))),
            _ => Ok(()),
        })
    }

    /// `waitForText`.
    ///
    /// # Errors
    ///
    /// When it never says that.
    pub fn wait_for_text(&mut self, selector: &str, expected: &str) -> Result<(), Failure> {
        self.wait(&format!("{selector} to say {expected:?}"), |t| {
            t.expect_text(selector, |text| text == expected)
        })
    }

    /// `waitForTextContains`.
    ///
    /// # Errors
    ///
    /// When it never does.
    pub fn wait_for_text_containing(&mut self, selector: &str, part: &str) -> Result<(), Failure> {
        self.wait(&format!("{selector} to say {part:?} somewhere"), |t| {
            t.expect_text(selector, |text| text.contains(part))
        })
    }

    fn expect_text(&self, selector: &str, is_it: impl Fn(&str) -> bool) -> Result<(), Failure> {
        let text = self.text(selector)?;
        if is_it(&text) {
            return Ok(());
        }
        Err(Failure::new(format!("{selector} says {text:?}")))
    }

    /// `frames`.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn frames(&mut self, count: usize) -> Result<(), Failure> {
        self.run_step(StepKind::Wait, format!("{count} frames"), |t| {
            (0..count).try_for_each(|_| t.frame())
        })
    }

    /// `ticks` and `serverTicks`, for they are the same.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn wait_ticks(&mut self, count: u64) -> Result<(), Failure> {
        self.run_step(StepKind::Wait, format!("{count} ticks"), |t| {
            let until = t.ticks.get().saturating_add(count);
            while t.ticks.get() < until {
                t.frame()?;
            }
            Ok(())
        })
    }

    /// `waitMs`.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn wait_ms(&mut self, ms: u64) -> Result<(), Failure> {
        self.run_step(StepKind::Wait, format!("{ms} ms"), |t| t.idle(ms))
    }

    // ---- checking ----

    /// `check`. Says whether it holds, too.
    pub fn check(&mut self, what: &str, holds: bool) -> bool {
        self.note(CheckResult {
            desc: what.to_owned(),
            passed: holds,
            ..CheckResult::default()
        })
    }

    /// `checkEquals`.
    pub fn check_equals<T: PartialEq + Debug>(
        &mut self,
        what: &str,
        expected: T,
        actual: T,
    ) -> bool {
        let passed = expected == actual;
        self.compare(what, passed, format!("{expected:?}"), format!("{actual:?}"))
    }

    fn compare(&mut self, what: &str, passed: bool, expected: String, actual: String) -> bool {
        self.note(CheckResult {
            desc: what.to_owned(),
            passed,
            expected: Some(expected),
            actual: Some(actual),
        })
    }

    /// `require` — for what makes no sense to go on without.
    ///
    /// # Errors
    ///
    /// When it does not hold.
    pub fn require(&mut self, what: &str, holds: bool) -> Result<(), Failure> {
        if holds {
            return Ok(());
        }
        Err(Failure::new(format!("It takes that {what}")))
    }

    /// `checkCount`, and with zero `checkNotExists`.
    pub fn check_count(&mut self, selector: &str, expected: usize) -> bool {
        let found = self.count(selector);
        let passed = found == Ok(expected);
        let actual = found.map_or_else(|why| why.to_string(), |count| count.to_string());
        let what = format!("so many {selector}");
        self.compare(&what, passed, expected.to_string(), actual)
    }

    /// `checkExists` — that there is one, or more.
    pub fn check_exists(&mut self, selector: &str) -> bool {
        let found = self.count(selector);
        let passed = found.as_ref().is_ok_and(|count| *count > 0);
        let actual = found.map_or_else(|why| why.to_string(), |count| count.to_string());
        let what = format!("there is {selector}");
        self.compare(&what, passed, "any".to_owned(), actual)
    }

    /// `checkText`.
    pub fn check_text(&mut self, selector: &str, expected: &str) -> bool {
        let what = format!("what {selector} says");
        let text = self.text(selector);
        let passed = text.as_ref().is_ok_and(|text| text == expected);
        self.compare(&what, passed, format!("{expected:?}"), said(text))
    }

    /// `checkTextContains`.
    pub fn check_text_contains(&mut self, selector: &str, part: &str) -> bool {
        let what = format!("what {selector} says");
        let text = self.text(selector);
        let passed = text.as_ref().is_ok_and(|text| text.contains(part));
        self.compare(&what, passed, format!("…{part:?}…"), said(text))
    }

    /// `checkValue` — of a widget that has one, as JSON: `3`, `"text"`, or whatever the widget holds.
    pub fn check_value(&mut self, selector: &str, expected: impl Serialize) -> bool {
        let what = format!("the value of {selector}");
        let expected = match to_value(expected) {
            Ok(expected) => expected,
            Err(why) => return self.compare(&what, false, why.to_string(), "not looked at".into()),
        };
        let value = self.el(selector).and_then(|element| {
            let value = self.stage.value(&element);
            value.ok_or_else(|| Failure::new(format!("{selector} has no value")))
        });
        let passed = value.as_ref().is_ok_and(|value| is_same(value, &expected));
        let actual = value.map_or_else(|why| why.to_string(), |value| value.to_string());
        self.compare(&what, passed, expected.to_string(), actual)
    }

    /// `checkBounds` — of where it is seen.
    pub fn check_bounds(&mut self, selector: &str, holds: impl FnOnce(Area) -> bool) -> bool {
        self.check_element(
            &format!("the place of {selector}"),
            selector,
            |element| holds(bounds_of(element)),
            |element| format!("{:?}", bounds_of(element)),
        )
    }

    /// `checkVisible`.
    pub fn check_visible(&mut self, selector: &str) -> bool {
        let what = format!("{selector} is visible");
        self.check_element(&what, selector, is_shown, |_| "hidden".to_owned())
    }

    /// `checkHidden` — or not there at all.
    pub fn check_hidden(&mut self, selector: &str) -> bool {
        let shown = self.query(selector).map(|query| {
            let shown = query.filter("visible", is_shown).list();
            shown.len()
        });
        let passed = shown == Ok(0);
        let actual = shown.map_or_else(|why| why.to_string(), |count| format!("{count} visible"));
        let what = format!("{selector} is hidden");
        self.compare(&what, passed, "none visible".to_owned(), actual)
    }

    /// `checkFocused`.
    pub fn check_focused(&mut self, selector: &str) -> bool {
        let what = format!("{selector} has the focus");
        self.check_element(&what, selector, UIElement::is_focused, states)
    }

    /// `checkHovered` — whether the pointer is on it, or on something in it.
    pub fn check_hovered(&mut self, selector: &str) -> bool {
        let what = format!("{selector} is hovered");
        let is_hovered = |element: &UIElement| element.has_class("__hovered__");
        self.check_element(&what, selector, is_hovered, states)
    }

    /// `checkClass`.
    pub fn check_class(&mut self, selector: &str, class: &str) -> bool {
        let what = format!("{selector} has the class {class}");
        let has_it = |element: &UIElement| element.has_class(class);
        let classes = |element: &UIElement| element.classes().join(" ");
        self.check_element(&what, selector, has_it, classes)
    }

    fn check_element(
        &mut self,
        what: &str,
        selector: &str,
        holds: impl FnOnce(&UIElement) -> bool,
        is_now: impl FnOnce(&UIElement) -> String,
    ) -> bool {
        let element = self.el(selector);
        let passed = element.as_ref().is_ok_and(holds);
        let actual = element.map_or_else(|why| why.to_string(), |element| is_now(&element));
        self.note(CheckResult {
            desc: what.to_owned(),
            passed,
            expected: None,
            actual: Some(actual),
        })
    }
}

/// Whether two values are equal, where 3 is 3.0.
fn is_same(value: &Value, other: &Value) -> bool {
    if value.is_f64() == other.is_f64() {
        return value == other;
    }
    value.as_f64().is_some() && value.as_f64() == other.as_f64()
}

fn said(text: Result<String, Failure>) -> String {
    text.map_or_else(|why| why.to_string(), |text| format!("{text:?}"))
}

fn states(element: &UIElement) -> String {
    let states = state_of(element);
    if states.is_empty() {
        return "in no state".to_owned();
    }
    states.join(" ")
}
