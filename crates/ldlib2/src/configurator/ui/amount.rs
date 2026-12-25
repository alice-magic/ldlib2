//! `LPAConfigurator`, `DimensionConfigurator`, `LengthPercentConfigurator` and
//! `FloatOptionalConfigurator` — a number, and what it is a number of.
//!
//! All four are a field and a list beside it, and the field goes away while the list says something that
//! needs no number. They differ in what the list has and in what is written, which is [`Amount`].
//!
//! `LPA` is Taffy's `LengthPercentageAuto`, a margin or a padding, and `TaffyDimension` a width or a
//! height. Both are a [`Length`] in this crate, and are written as the text a stylesheet has for one:
//! `auto`, `10px`, `50%`, `min-content`. That is how a style saves them, too.
//!
//! # Deviations
//!
//! - There is no `content`, which `DimensionConfigurator` has on top: a [`Length`] has none.
//! - A `calc()` was shown as pixels in the one and as `auto` in the other. There are none here.
//! - `FloatOptionalConfigurator` only lets a number be pasted when it was given both a least and a
//!   greatest one. Here it is any in the range, with or without.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};
use taffy::FlexDirection;

use super::super::core::{Editor, NumberEditor, NumberType, ValueConfigurator};
use super::{CustomEditor, Edit};
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::text::Text;
use crate::gui::ui::elements::text_field::{FieldMode, TextField};
use crate::gui::ui::elements::{Bindable, Toolkit, set_displayed};
use crate::gui::ui::style::values::Length;
use crate::gui::ui::widget::{Plain, UIElement};

const PX: &str = "px";
const PERCENT: &str = "%";
/// The unit of an optional number that is there, and of one that is not.
const DEFINED: &str = "-";
const INITIAL: &str = "initial";

/// `LPAConfigurator.Unit`, as a stylesheet writes them. `setCandidates` is giving
/// [`Amount::length`] fewer.
pub const LENGTH_UNITS: &[&str] = &[
    "auto",
    PX,
    PERCENT,
    "min-content",
    "max-content",
    "fit-content",
    "stretch",
];

/// How the number and the unit are written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    /// A [`Length`], as text.
    Length,
    /// `{"value": …, "percent": …}`, which is an [`Editor::LengthPercent`].
    LengthPercent,
    /// `FloatOptional` — a number, or null.
    Optional,
}

/// One of the four.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Amount {
    format: Format,
    units: &'static [&'static str],
    number: NumberEditor,
}

impl Amount {
    /// `LPAConfigurator` and `DimensionConfigurator`, with some of the [`LENGTH_UNITS`].
    pub fn length(units: &'static [&'static str]) -> Self {
        Self {
            format: Format::Length,
            units,
            number: Self::pixels(),
        }
    }

    /// `LengthPercentConfigurator`.
    pub fn length_percent() -> Self {
        Self {
            format: Format::LengthPercent,
            units: &[PX, PERCENT],
            number: Self::pixels(),
        }
    }

    /// `FloatOptionalConfigurator`, with its `setRange` and `setWheel`.
    pub fn optional(number: NumberEditor) -> Self {
        Self {
            format: Format::Optional,
            units: &[INITIAL, DEFINED],
            number,
        }
    }

    /// Any float, a whole one per notch of the wheel.
    fn pixels() -> NumberEditor {
        NumberEditor {
            wheel: 1.0,
            ..NumberEditor::new(NumberType::Float, None)
        }
    }

    /// `updateTextFieldValue` and `updateSelector` — the number, if there is one, and the unit.
    fn read(&self, value: &Value) -> (Option<f64>, String) {
        match self.format {
            Format::Length => {
                let length = value.as_str().and_then(Length::parse).unwrap_or_default();
                match length {
                    Length::Px(px) => (Some(px.into()), PX.to_owned()),
                    Length::Percent(percent) => (Some(percent.into()), PERCENT.to_owned()),
                    keyword => (None, keyword.to_string()),
                }
            }
            Format::LengthPercent => {
                let amount = value.get("value").and_then(Value::as_f64);
                let is_percent = value.get("percent") == Some(&Value::Bool(true));
                let unit = if is_percent { PERCENT } else { PX };
                (Some(amount.unwrap_or(0.0)), unit.to_owned())
            }
            Format::Optional => match value.as_f64() {
                Some(number) => (Some(number), DEFINED.to_owned()),
                None => (None, INITIAL.to_owned()),
            },
        }
    }

    /// `onNumberUpdate` — the value for a number and a unit.
    fn write(&self, amount: f64, unit: &str) -> Value {
        let amount = amount as f32;
        match (self.format, unit) {
            (Format::Length, PX) => json!(Length::Px(amount).to_string()),
            (Format::Length, PERCENT) => json!(Length::Percent(amount).to_string()),
            (Format::Length, keyword) => json!(keyword),
            (Format::LengthPercent, unit) => json!({ "value": amount, "percent": unit == PERCENT }),
            (Format::Optional, DEFINED) => json!(amount),
            (Format::Optional, _) => Value::Null,
        }
    }

    /// `unitSelector.setOnValueChanged` — the number to go on with when another unit is picked. Ten
    /// pixels are not ten percent, so a [`Length`] starts from zero. A `LengthPercent` does not.
    fn carried(&self, amount: Option<f64>) -> f64 {
        match self.format {
            Format::Length => 0.0,
            Format::LengthPercent => amount.unwrap_or(0.0),
            Format::Optional => 0.0_f64.clamp(self.number.min, self.number.max),
        }
    }
}

impl CustomEditor for Amount {
    fn accept(&self, value: &Value) -> Option<Value> {
        match self.format {
            Format::Length => {
                let length = Length::parse(value.as_str()?)?.to_string();
                let (_, unit) = self.read(&json!(length));
                self.units.contains(&unit.as_str()).then(|| json!(length))
            }
            Format::LengthPercent => Editor::LengthPercent.accept(value),
            Format::Optional if value.is_null() => Some(Value::Null),
            Format::Optional => self.number.accept(value),
        }
    }

    fn create(&self, kit: &Toolkit, value: &ValueConfigurator, edit: Edit) -> UIElement {
        let spec = *self;
        let shown = Rc::new(RefCell::new(spec.read(&value.value())));
        let show = move |field: &UIElement, amount: Option<f64>| {
            set_displayed(field, amount.is_some());
            if let (Some(field), Some(amount)) = (field.widget::<TextField>(), amount) {
                field.set_value(amount.to_string(), false);
            }
        };

        let (typed, write) = (Rc::clone(&shown), Rc::clone(&edit));
        let field = bound(
            kit,
            TextField::new(kit),
            |field| {
                field.set_mode(FieldMode::Number(spec.number));
            },
            move |text| {
                let Ok(amount) = text.parse::<f64>() else {
                    return;
                };
                let unit = typed.borrow().1.clone();
                typed.borrow_mut().0 = Some(amount);
                write(spec.write(amount, &unit));
            },
        );
        field.layout().flex(Some(2.0));
        show(&field, shown.borrow().0);

        let (tools, unit) = (kit.clone(), shown.borrow().1.clone());
        let amount = field.downgrade();
        let selector = bound(
            kit,
            Selector::new(kit),
            |selector| {
                selector.set_candidates(spec.units.iter().map(|unit| json!(unit)));
                // Not a key: a percent sign alone is no translation.
                selector.set_row(move |unit| {
                    tools.text_row(Text::literal(unit.as_str().unwrap_or("---")))
                });
                selector.set_value(json!(unit), false);
            },
            move |unit| {
                let unit = unit.as_str().unwrap_or_default();
                let next = spec.write(spec.carried(shown.borrow().0), unit);
                shown.replace(spec.read(&next));
                if let Some(field) = amount.upgrade() {
                    show(&field, shown.borrow().0);
                }
                edit(next);
            },
        );
        selector.layout().flex(Some(1.0));

        let both = kit.element(Plain);
        both.layout().flex_direction(FlexDirection::Row);
        both.add_child(&field);
        both.add_child(&selector);
        both
    }
}

#[cfg(test)]
mod tests {
    use super::super::super::core::ConfigNumber;
    use super::super::fixture::{Field, parts, type_into};
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, of};

    struct Shown {
        field: Field,
        row: UIElement,
        ui: crate::gui::ui::widget::ModularUI,
    }

    impl Shown {
        fn new(bench: &Bench, amount: Amount, value: Value) -> Self {
            let field = Field::new(value);
            let described = field.describe(Editor::Custom(Rc::new(amount)));
            let (row, ui) = field.show(bench, described);
            Self { field, row, ui }
        }

        /// The number as it is written, while it is there, and the unit.
        fn read(&self) -> (Option<String>, String) {
            self.ui.settle();
            let text = parts::<TextField>(&self.row).remove(0);
            let raw = of::<TextField>(&text).raw_text();
            let unit = of::<Selector>(&parts::<Selector>(&self.row)[0]).value();
            let unit = unit.as_str().unwrap().to_owned();
            (text.is_displayed().then_some(raw), unit)
        }

        fn pick(&self, unit: &str) {
            let selector = parts::<Selector>(&self.row).remove(0);
            of::<Selector>(&selector).set_value(json!(unit), true);
        }

        fn type_in(&self, text: &str) {
            type_into(&parts::<TextField>(&self.row)[0], text);
        }
    }

    fn some(number: &str, unit: &str) -> (Option<String>, String) {
        (Some(number.to_owned()), unit.to_owned())
    }

    #[test]
    fn a_length_goes_from_nothing_to_all_of_it() {
        let bench = Bench::new();
        let shown = Shown::new(&bench, Amount::length(LENGTH_UNITS), json!("0%"));
        assert_eq!(shown.read(), some("0", "%"));
        for (typed, written, resolved) in [
            ("100", "100%", 80.0),
            ("0", "0%", 0.0),
            ("-50", "-50%", -40.0),
            ("12.5", "12.5%", 10.0),
        ] {
            shown.type_in(typed);
            assert_eq!(shown.field.get(), json!(written));
            let length = Length::parse(written).unwrap();
            assert_eq!(length.resolve(80.0), Some(resolved));
        }
        assert_eq!(shown.field.heard(), 4);
    }

    #[test]
    fn every_unit_can_be_picked_and_a_keyword_has_no_number() {
        let bench = Bench::new();
        let shown = Shown::new(&bench, Amount::length(LENGTH_UNITS), json!("10px"));
        assert_eq!(shown.read(), some("10", "px"));
        for unit in LENGTH_UNITS.iter().filter(|unit| **unit != PX) {
            shown.pick(unit);
            if *unit == PERCENT {
                assert_eq!(shown.field.get(), json!("0%"), "not ten");
                assert_eq!(shown.read(), some("0", "%"));
            } else {
                assert_eq!(shown.field.get(), json!(unit));
                assert_eq!(shown.read(), (None, (*unit).to_owned()));
            }
        }
        assert_eq!(shown.field.heard(), 6);
        // Back to one with a number, which can be typed again.
        shown.pick(PX);
        shown.type_in("3");
        assert_eq!(shown.field.get(), json!("3px"));
        for _ in 0..7 {
            shown.field.undo();
        }
        assert_eq!(shown.field.get(), json!("auto"));
        shown.ui.request_focus(None);
        shown.ui.tick();
        assert_eq!(shown.read(), (None, "auto".to_owned()));
    }

    #[test]
    fn a_length_that_is_not_offered_is_not_taken() {
        let padding = Amount::length(&[PX, PERCENT]);
        assert_eq!(padding.accept(&json!("50%")), Some(json!("50%")));
        assert_eq!(padding.accept(&json!(" 4 ")), Some(json!("4px")));
        for wrong in [json!("auto"), json!("wide"), json!(4), Value::Null] {
            assert_eq!(padding.accept(&wrong), None, "{wrong}");
        }
        let any = Amount::length(LENGTH_UNITS);
        assert_eq!(any.accept(&json!("stretch")), Some(json!("stretch")));
    }

    #[test]
    fn a_length_percent_keeps_its_number() {
        let bench = Bench::new();
        let start = json!({ "value": 12.0, "percent": false });
        let field = Field::new(start.clone());
        let (row, _ui) = field.show(&bench, field.describe(Editor::LengthPercent));
        let selector = parts::<Selector>(&row).remove(0);
        of::<Selector>(&selector).set_value(json!(PERCENT), true);
        assert_eq!(field.get(), json!({ "value": 12.0, "percent": true }));
        type_into(&parts::<TextField>(&row)[0], "100");
        assert_eq!(field.get(), json!({ "value": 100.0, "percent": true }));
        field.undo();
        field.undo();
        assert_eq!(field.get(), start);
    }

    #[test]
    fn a_number_that_may_be_missing() {
        let bench = Bench::new();
        let range = ConfigNumber::range(2.0, 5.0);
        let number = NumberEditor::new(NumberType::Float, Some(&range));
        let shown = Shown::new(&bench, Amount::optional(number), Value::Null);
        assert_eq!(shown.read(), (None, "initial".to_owned()));
        shown.pick(DEFINED);
        assert_eq!(shown.field.get(), json!(2.0), "the least there is");
        shown.type_in("5");
        assert_eq!(shown.field.get(), json!(5.0));
        shown.type_in("6");
        assert_eq!(shown.field.get(), json!(5.0));
        shown.pick(INITIAL);
        assert_eq!(shown.field.get(), Value::Null);

        let free = Amount::optional(NumberEditor::new(NumberType::Float, None));
        assert_eq!(free.accept(&json!(1e3)), Some(json!(1e3)));
        assert_eq!(free.accept(&json!("1")), None);
        assert_eq!(free.accept(&Value::Null), Some(Value::Null));
    }
}
