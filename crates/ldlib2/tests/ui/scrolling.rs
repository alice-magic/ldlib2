//! `ScrollerAdaptiveSizeScenario`, `ScrollerShiftAxisScenario`, `TextFieldScrollScenario`, `TestOverflow`
//! and `TestSlots` — what does not fit where it is.

use glam::Vec2;
use ldlib2::configurator::core::NumberType;
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::edit::keys;
use ldlib2::gui::ui::elements::range::RangeBar;
use ldlib2::gui::ui::elements::scroll::ScrollerView;
use ldlib2::gui::ui::elements::text_field::{FieldMode, TextField};
use ldlib2::gui::ui::widget::{Modifiers, UIElement};
use ldlib2::uitest::{Failure, TestContext};
use taffy::Display;

use crate::{of, pass, value};

const ITEM: &str = r#"<element style="width: 40; height: 18"/>"#;

/// A view shaped like the strip of tabs of an editor's pane.
fn strip(id: &str, padding: f32, item: &str) -> String {
    format!(
        r#"<scroller-view id="{id}" style="width: 100%; padding-all: {padding}; adaptive-height: true;
                scroller-view-mode: horizontal; scroller-horizontal-display: never">{item}</scroller-view>"#
    )
}

/// `ScrollerAdaptiveSizeScenario` — a view as high as what is in it. Laid out empty it is 0 along that
/// axis, and must grow all the same; under a hidden ancestor it is 0 along both, and must not take its size
/// from that.
#[test]
fn a_view_that_fits_its_content_waits_until_it_is_shown() {
    pass("scroller_adaptive_size", |t| {
        let (empty, hidden) = (strip("empty", 0.0, ""), strip("hidden", 2.0, ITEM));
        let ui = t.stage.load(&format!(
            r#"<ui><root style="width: 220; height: 120; gap-all: 4">{empty}
                <element id="parent" style="width: 200; display: none">{hidden}</element></root></ui>"#
        ))?;
        for id in ["empty", "hidden"] {
            let view = ui.root.find(id).unwrap();
            of::<ScrollerView>(&view).port.layout().padding_all(0.0);
        }
        t.open("scrollers", ui)?;
        t.frames(5)?;
        t.check_bounds("#empty", |area| area.size().x > 0.0 && area.size().y == 0.0);
        let item = t
            .stage
            .load(&format!("<ui><root>{ITEM}</root></ui>"))?
            .root
            .children();
        of::<ScrollerView>(&t.el("#empty")?)
            .container
            .add_child(&item[0]);
        t.frames(5)?;
        t.check_equals("it fits the item", 18.0, t.el("#empty")?.size().y);

        t.check_equals("hidden", Vec2::ZERO, t.el("#hidden")?.size());
        t.el("#parent")?.layout().display(Display::Flex);
        t.frames(5)?;
        t.check_equals(
            "it fits the item and its padding",
            22.0,
            t.el("#hidden")?.size().y,
        );
        Ok(())
    });
}

/// How far a view is scrolled, sideways and down.
fn scrolled(t: &TestContext) -> Result<(f32, f32), Failure> {
    let element = t.el("#view")?;
    let view = of::<ScrollerView>(&element);
    Ok((
        value::<RangeBar>(&view.horizontal),
        value::<RangeBar>(&view.vertical),
    ))
}

/// `ScrollerShiftAxisScenario`. Each step looks at both axes, for what goes wrong is not that nothing
/// moves but that the other one does.
#[test]
fn shift_turns_the_wheel_sideways_where_there_is_a_sideways() {
    const LEFT_SHIFT: i32 = 340;
    pass("scroller_shift_axis", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 100%; height: 100%; padding-all: 20">
                <scroller-view id="view" style="width: 160; height: 120">
                    <element style="width: 600; height: 600"/>
                </scroller-view></root></ui>"#,
        )?;
        t.open("scroller", ui)?;
        let element = t.el("#view")?;
        let view = of::<ScrollerView>(&element);
        let overflows = view.content_extent().cmpgt(view.port.content_size()).all();
        t.require("the content overflows both ways", overflows)?;
        t.check_equals("at the start", (0.0, 0.0), scrolled(t)?);

        t.scroll("#view", -1.0)?;
        let first = scrolled(t)?;
        t.check("a plain wheel goes down", first.0 == 0.0 && first.1 > 0.0);

        let shifted = |t: &mut TestContext, by| {
            t.key_down(LEFT_SHIFT)?;
            t.scroll("#view", by)?;
            t.key_up(LEFT_SHIFT)?;
            scrolled(t)
        };
        let second = shifted(t, -1.0)?;
        t.check(
            "with shift it goes sideways",
            second.0 > 0.0 && second.1 == first.1,
        );
        let third = shifted(t, 1.0)?;
        t.check_equals("and back", (0.0, first.1), third);

        element.style().lss("scroller-view-mode", "vertical");
        t.frames(3)?;
        let before = scrolled(t)?;
        let after = shifted(t, -1.0)?;
        t.check("shift means nothing to a plain list", after.1 > before.1);
        Ok(())
    });
}

/// `getContentWidth` of the field, and how wide its text is. A character is six wide here.
fn widths(field: &UIElement) -> (f32, f32) {
    let characters = of::<TextField>(field).raw_text().chars().count();
    (field.content_size().x, characters as f32 * 6.0)
}

/// The scroll that puts the end of the text, with the caret, at the right edge.
fn most(field: &UIElement) -> f32 {
    let (room, text) = widths(field);
    (text - room + 1.0).max(0.0)
}

/// `TextFieldScrollScenario`.
#[test]
fn a_narrow_field_shows_its_start_but_while_it_is_edited() {
    const TEXT: &str = "Leading words matter most, the tail far less";
    pass("text_field_scroll", |t| {
        let ui = t.stage.load(
            r#"<ui><root style="width: 100%; height: 100%; padding-all: 10; gap-all: 4">
                <text-field id="field" style="width: 60"/>
                <text-field id="number" style="width: 40"/></root></ui>"#,
        )?;
        let (field, number) = (
            ui.root.find("field").unwrap(),
            ui.root.find("number").unwrap(),
        );
        let (text, digits) = (of::<TextField>(&field), of::<TextField>(&number));
        text.set_value(TEXT.to_owned(), true);
        digits.set_mode(FieldMode::number(
            NumberType::Long,
            i64::MIN as f64,
            i64::MAX as f64,
        ));
        digits.set_value("123456789012345678".to_owned(), false);
        t.open("fields", ui)?;
        for own in [&field, &number] {
            let (room, wide) = widths(own);
            t.check("it does not fit", wide > room);
            t.check_equals("and shows its start", 0.0, of::<TextField>(own).offset());
        }
        t.check_equals(
            "every digit is there",
            "123456789012345678".to_owned(),
            digits.raw_text(),
        );

        t.focus("#field")?;
        t.key(keys::END, Modifiers::default())?;
        t.check_equals(
            "focused, it shows the caret at its end",
            most(&field),
            text.offset(),
        );
        t.check("which is a real scroll", text.offset() > 0.0);
        t.blur()?;
        t.check_equals("blurred, it is back at the start", 0.0, text.offset());

        // The press comes after the focus: a scroll in between would move the text away from under it.
        let third = field.content_position()
            + Vec2::new((12.0 * 3.0 + 18.0) / 4.0, field.content_size().y / 2.0);
        t.click(
            field
                .local_to_world()
                .transform_point3(third.extend(0.0))
                .truncate(),
        )?;
        t.check_focused("#field");
        t.check_equals("the caret is where the click was", 2, text.caret());
        t.check_equals("and the text did not move", 0.0, text.offset());

        t.key(keys::END, Modifiers::default())?;
        t.check_equals("at the end again", most(&field), text.offset());
        let before = text.offset();
        field.layout().width(120.0);
        t.frames(3)?;
        let (room, wide) = widths(&field);
        t.check("still too narrow", wide > room);
        t.check("less is hidden", text.offset() < before);
        t.check_equals("as far as the text needs", most(&field), text.offset());
        field.layout().width(400.0);
        t.frames(3)?;
        let (room, wide) = widths(&field);
        t.check("now it fits", wide < room);
        t.check_equals("so it is shown from its start", 0.0, text.offset());
        Ok(())
    });
}

/// `TestOverflow` — what sticks out of a box is there to be clicked, unless that hides its overflow. In
/// Java somebody types `overflow: hidden` into the editor beside it and looks.
#[test]
fn what_hides_its_overflow_hides_it_from_the_pointer_too() {
    pass("overflow", |t| {
        let ui = t.stage.load(
            r##"<ui><root style="width: 300; height: 150; flex-direction: row">
                <element style="flex: 2; height: 100%"/>
                <element id="center" style="flex: 1; aspect-rate: 1"><element id="image" style="width: 100%; height: 100%"/></element>
                <element style="flex: 1; height: 100%">
                    <element id="container" style="width: 100%; height: 100%"><color-selector id="wide" style="width: 150%"/></element>
                </element></root></ui>"##,
        )?;
        t.open("overflow", ui)?;
        t.check_bounds("#center", |area| area.size().x == 75.0);
        t.check_bounds("#wide", |area| area.size().x == 112.5);
        let (container, wide) = (t.el("#container")?, t.el("#wide")?);
        let beyond = container.position() + Vec2::new(container.size().x + 10.0, 10.0);
        let hits = |t: &TestContext| {
            let hit = t.ui().and_then(|ui| ui.hit_test(beyond));
            hit.is_some_and(|hit| wide.is_ancestor_of(&hit))
        };
        t.check("it is hit where it sticks out", hits(t));
        for (lss, is_hit) in [("hidden", false), ("visible", true)] {
            container.style().lss("overflow", lss);
            t.frames(2)?;
            t.check_equals(lss, is_hit, hits(t));
            t.check_equals("and is as large as ever", 112.5, wide.size().x);
        }
        Ok(())
    });
}

/// `TestSlots` — fifteen rows of nine slots in a window of 140, over the inventory. What is scrolled out
/// of it is not in the way of what is below.
#[test]
fn slots_are_scrolled_behind_those_of_the_inventory() {
    pass("slots", |t| {
        let slots = r#"<item-slot/>"#.repeat(9);
        let row = |index| {
            format!(r#"<element id="row-{index}" style="flex-direction: row">{slots}</element>"#)
        };
        let rows: String = (0..15).map(row).collect();
        let ui = t.stage.load(&format!(
            r#"<ui><root style="gap-all: 3"><scroller-view id="view" style="height: 140">{rows}</scroller-view>
                <inventory-slots id="inventory"/></root></ui>"#
        ))?;
        t.open("slots", ui)?;
        t.check_count("#row-0 item-slot", 9);
        t.check_count("#inventory item-slot", 36);
        t.check_bounds("#view", |area| area.size().y == 140.0);
        let last = t.el("#row-14")?;
        let inventory = t.el("#inventory")?;
        t.check(
            "the last row starts below the view",
            last.position().y > inventory.position().y,
        );
        let middle = last.position() + last.size() / 2.0;
        let hit = t.require_ui()?.hit_test(middle);
        t.check(
            "and is not hit there",
            !hit.is_some_and(|hit| last.is_ancestor_of(&hit)),
        );
        let view = t.el("#view")?;
        t.require(
            "it is scrolled to",
            of::<ScrollerView>(&view).scroll_to(&last),
        )?;
        t.frames(2)?;
        t.hover("#row-14")
    });
}
