//! `test/ui/SliderTest` and `UIElementRegistryTest`.

use std::cell::Cell;
use std::rc::Rc;

use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::range::{Look, RangeBar};
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::widget::UIElement;
use ldlib2::uitest::Stage;
use ldlib2::utils::data::CompoundTag;

use crate::of;

const SLIDERS: [&str; 2] = ["slider-horizontal", "slider-vertical"];

fn slider(name: &str) -> UIElement {
    let element = Stage::new(()).elements.create(name);
    element.unwrap_or_else(|| panic!("no element is registered as {name}"))
}

/// `registeredUnderBothNames`.
#[test]
fn a_slider_is_registered_under_both_names() {
    for name in SLIDERS {
        let element = slider(name);
        let bar = of::<RangeBar>(&element);
        assert!(matches!(bar.look, Look::Slider { .. }), "{name}");
        assert_eq!(&*element.element_name(), name);
    }
}

/// `valueIsClampedToRange`.
#[test]
fn a_value_is_clamped_to_the_range() {
    let element = slider(SLIDERS[0]);
    let bar = of::<RangeBar>(&element);
    bar.set_range(10.0, 100.0);
    bar.set_value(500.0, true);
    assert_eq!(bar.value(), 100.0);
    bar.set_value(-5.0, true);
    assert_eq!(bar.value(), 10.0);
    bar.set_value(80.0, true);
    bar.set_range(10.0, 50.0);
    assert_eq!(bar.value(), 50.0, "it follows the range");
}

/// `normalizedValueRoundTrips`.
#[test]
fn a_normalized_value_round_trips() {
    let element = slider(SLIDERS[1]);
    let bar = of::<RangeBar>(&element);
    bar.set_range(10.0, 100.0);
    bar.set_normalized(0.5, true);
    assert_eq!(bar.value(), 55.0);
    assert!((bar.normalized() - 0.5).abs() <= 1e-6);
    bar.set_range(1.0, 1.0);
    assert!(bar.normalized().is_finite(), "of a range without length");
}

/// `listenersOnlyFireOnRealChanges`.
#[test]
fn listeners_only_hear_of_real_changes() {
    let element = slider(SLIDERS[0]);
    let bar = of::<RangeBar>(&element);
    bar.set_range(0.0, 10.0);
    let calls = Rc::new(Cell::new(0));
    let heard = Rc::clone(&calls);
    let _heard = bar.on_change(move |_| heard.set(heard.get() + 1));
    bar.set_value(5.0, true);
    bar.set_value(5.0, true);
    bar.set_value(7.0, false);
    assert_eq!((calls.get(), bar.value()), (1, 7.0));
}

/// `stepMovesByAFractionOfTheRange`.
#[test]
fn a_step_moves_by_a_fraction_of_the_range() {
    let element = slider(SLIDERS[0]);
    let bar = of::<RangeBar>(&element);
    bar.set_range(0.0, 100.0);
    element.style().set(P::SLIDER_STEP, 0.25_f32);
    bar.set_value(0.0, true);
    bar.step(0.25);
    assert_eq!(bar.value(), 25.0);
    // One notch of the wheel is one step of the style.
    bar.scroll_by_wheel(-1.0);
    assert_eq!(bar.value(), 50.0);
}

/// `uiRegistryTest` — every element loads from nothing. Java only looks whether that throws; it should also
/// still be what a new one is, but that no file which does not say so makes one focusable, there as here.
#[test]
fn every_registered_element_loads_from_an_empty_tag() {
    let stage = Stage::new(());
    let names: Vec<_> = stage.elements.names().collect();
    assert!(names.len() > 30, "{names:?}");
    for name in names {
        let element = stage.elements.create(name).unwrap();
        element.set_focusable(false);
        let fresh = element.encode();
        element.load(&CompoundTag::new(), &stage.elements);
        assert_eq!(element.encode(), fresh, "{name}");
    }
}
