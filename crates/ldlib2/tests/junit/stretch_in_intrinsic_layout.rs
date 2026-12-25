//! `StretchInIntrinsicLayoutTest` — the text of a closed selector has no width of its own, and is as wide as it is
//! stretched. Laying out again what is around it must not leave it at none.
//!
//! This is a test of the solver, with the style that every element starts from. In Java that solver is a fork of
//! taffy, and here it is taffy 0.9, so it is a question of its own. Java makes the nodes by hand. The solver is
//! nobody's business outside of `gui::ui::layout` here, so these are elements in a UI, whose root is as large as
//! what is in it, and `markDirty` is a change to the container.

use std::time::Instant;

use ldlib2::gui::ui::widget::{ModularUI, Plain, UI, UIElement};
use ldlib2::math::Size;
use ldlib2::uitest::Stage;

/// An element with these properties, in `parent`.
#[track_caller]
fn element(stage: &Stage, parent: Option<&UIElement>, properties: &[(&str, &str)]) -> UIElement {
    let element = stage.tools.element(Plain);
    for (name, raw) in properties {
        assert!(element.layout().lss(name, raw), "{name}: {raw}");
    }
    if let Some(parent) = parent {
        parent.add_child(&element);
    }
    element
}

/// `stretchedLabelKeepsItsWidthWhenItsContainerRelayouts`.
#[test]
fn a_stretched_label_keeps_its_width_when_it_is_laid_out_again() {
    let stage = Stage::new(());
    let root = element(&stage, None, &[]);
    let container = element(&stage, Some(&root), &[("min-width", "100")]);
    let selector = element(&stage, Some(&container), &[("height", "14")]);
    let display = [
        ("flex-direction", "row"),
        ("width", "100%"),
        ("height", "100%"),
    ];
    let display = element(&stage, Some(&selector), &display);
    let preview = [("flex", "1"), ("height", "100%")];
    let preview = element(&stage, Some(&display), &preview);
    let label = element(&stage, Some(&preview), &[("height", "9")]);

    let ui = ModularUI::new(UI::new(root, Vec::new()), Instant::now());
    ui.init(Size::of(400, 300));
    assert_eq!(label.size().x, 100.0);

    container.layout().min_height(20.0);
    assert!(ui.settle());
    assert_eq!(container.size().y, 20.0, "it was laid out again");
    assert_eq!((preview.size().x, label.size().x), (100.0, 100.0));
}
