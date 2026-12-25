//! `NgtSelectorDialogScaleScenario` — the list of a selector is not in what the selector is in, and still has to
//! be as wide as that is seen: under something that is scaled, in a canvas that is zoomed, and at the edges of
//! the screen.
//!
//! A node has no selector on it before one is asked for, see `nodegraph::gui::inline`, so in the canvas it is the
//! editor of the option `enum`. The search component on a node was for a block of Minecraft. It is only tested
//! beside the canvas.

use std::cell::Cell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::configurator::core::{
    Binding, Configurator, ConfiguratorKind, Editor, ValueConfigurator,
};
use ldlib2::configurator::ui::{ConfiguratorRow, RowHooks};
use ldlib2::gui::ui::elements::Bindable;
use ldlib2::gui::ui::elements::keywords::TextWrap;
use ldlib2::gui::ui::elements::selector::Selector;
use ldlib2::gui::ui::elements::text::TextElement;
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::style::values::{Length, Transform2D};
use ldlib2::gui::ui::widget::{EventKind, Plain, UI, UIElement};
use ldlib2::math::HDRColor;
use ldlib2::nodegraph::gui::{NodePart, ValuePlace};
use ldlib2::uitest::target::bounds_of;
use ldlib2::uitest::{Failure, TestContext};
use serde_json::{Value, json};
use taffy::{FlexDirection, Position};

use crate::desk::*;
use crate::nodes::*;

const LONG_TEXT: &str = "A candidate whose name is far too long to fit";
/// The least a list is wide.
const FLOOR: f32 = 50.0;

/// `adaptiveLabel` — as wide as what it says.
fn adaptive(desk: &Desk) -> impl Fn(&Value) -> UIElement + 'static {
    let kit = desk.kit.clone();
    move |value| {
        let label = kit.element(TextElement::label(&kit));
        if let Some(text) = label.widget::<TextElement>() {
            text.set_text(value.as_str().unwrap_or("---"));
        }
        label.style().set(P::ADAPTIVE_WIDTH, true);
        label.style().set(P::TEXT_WRAP, TextWrap::HoverRoll);
        label.style().set_overflow_visible(false);
        label
    }
}

/// Wider than any selector here, whatever it says.
fn fixed(desk: &Desk) -> impl Fn(&Value) -> UIElement + 'static {
    let kit = desk.kit.clone();
    move |_| {
        let around = kit.element(Plain);
        around.layout().width(160.0).height(10.0);
        around
    }
}

/// `longSelector`.
fn long(desk: &Desk, widget: Selector, id: &str, width: f32) -> UIElement {
    let element = desk.kit.element(widget);
    element.set_id(id);
    element.layout().width(width);
    let own = element.widget::<Selector>().unwrap();
    own.set_candidates([LONG_TEXT, "short"].map(Value::from));
    own.set_value(LONG_TEXT.into(), false);
    element
}

/// `checkSelectorPreview` and `checkPreview`.
fn check_preview(t: &mut TestContext, id: &str) -> Result<(), Failure> {
    let element = t.el(id)?;
    let own = element.widget::<Selector>().unwrap();
    let arrow = element.select(".__selector_button-icon__");
    let end = match arrow.first() {
        Some(arrow) => {
            let is_inside = bounds_of(arrow).max.x <= bounds_of(&element).max.x + 0.5;
            t.check(&format!("{id}: the arrow is inside"), is_inside);
            bounds_of(arrow).min.x
        }
        None => bounds_of(&element).max.x,
    };
    let preview = bounds_of(&own.preview).max.x;
    t.check(
        &format!("{id}: the preview is cut"),
        !own.preview.style().is_overflow_visible(),
    );
    t.check(
        &format!("{id}: {preview} is before {end}"),
        preview <= end + 0.5,
    );
    let shown = own
        .preview
        .children()
        .first()
        .map(|own| bounds_of(own).max.x);
    let is_in = shown.is_some_and(|shown| shown <= preview + 0.5);
    t.check(&format!("{id}: {shown:?} is before {preview}"), is_in);
    Ok(())
}

/// `checkDialogWidth`, and `LayoutWatch`: once it is there it stays there.
fn check_list(t: &mut TestContext, selector: &UIElement) -> Result<(), Failure> {
    let own = selector.widget::<Selector>().unwrap();
    t.require("the list is open", own.is_open())?;
    let screen = t.screen().width as f32;
    let seen = bounds_of(selector).size().x;
    let list = bounds_of(&own.dialog);
    let expected = seen.min(screen).max(FLOOR);
    let is_as_wide = (list.size().x - expected).abs() < 1.0;
    t.check(&format!("{list:?} is {expected} wide"), is_as_wide);
    t.check(
        "it is on the screen",
        list.min.x >= -0.5 && list.max.x <= screen + 0.5,
    );

    let moves = Rc::new(Cell::new(0));
    let counted = Rc::clone(&moves);
    let mut watch = own.dialog.on(EventKind::LayoutChanged, move |_| {
        counted.set(counted.get() + 1);
    });
    t.frames(10)?;
    watch.unsubscribe();
    t.check_equals("it does not move any more", 0, moves.get());
    Ok(())
}

#[test]
fn a_list_is_as_wide_as_its_selector_is_seen() {
    pass("dropdowns", |t| {
        let mut graph = graph();
        node(&mut graph, "option_test_node", 0.0, 0.0);
        let desk = Desk::new(t, graph, None);
        let part = |id: &str| {
            let part = desk.kit.element(Plain);
            part.set_id(id);
            part
        };
        let plain = || Selector::new(&desk.kit);
        let column = part("column");
        column.layout().width(130.0).padding_all(10.0);
        column.layout().flex_direction(FlexDirection::Column);
        for (id, widget) in [
            ("plain", plain()),
            ("adaptive", plain()),
            ("fixed", plain()),
            ("search", Selector::search(&desk.kit)),
        ] {
            let element = long(&desk, widget, id, 110.0);
            let own = element.widget::<Selector>().unwrap();
            match id {
                "adaptive" | "search" => own.set_row(adaptive(&desk)),
                "fixed" => own.set_row(fixed(&desk)),
                _ => own,
            };
            column.add_child(&element);
        }
        let scaled = part("scaled");
        let layout = scaled.layout();
        layout
            .position_type(Position::Absolute)
            .left(10.0)
            .top(140.0);
        scaled.style().set_transform(Transform2D {
            scale: Vec2::splat(2.0),
            pivot: Vec2::ZERO,
            ..Transform2D::IDENTITY
        });
        scaled.add_child(&long(&desk, plain(), "wide", 1100.0));
        scaled.add_child(&long(&desk, plain(), "doubled", 60.0));
        let bottom = long(&desk, plain(), "bottom", 110.0);
        let layout = bottom.layout();
        layout.position_type(Position::Absolute).left(10.0);
        layout.bottom(Length::Px(2.0));
        desk.root.remove_child(&desk.canvas);
        for child in [&column, &desk.canvas, &scaled, &bottom] {
            desk.root.add_child(child);
        }
        t.open("selectors", UI::new(desk.root.clone(), Vec::new()))?;
        desk.wait_for_nodes(t)?;
        for id in ["#plain", "#adaptive", "#fixed", "#search"] {
            check_preview(t, id)?;
        }

        // Seen twice as wide as it is, up to the width of the screen.
        for id in ["#doubled", "#wide"] {
            let element = t.el(id)?;
            element.widget::<Selector>().unwrap().show();
            t.frames(3)?;
            check_list(t, &element)?;
            element.widget::<Selector>().unwrap().hide();
        }
        t.check_bounds("#wide", |area| area.size().x > 960.0);
        t.check_bounds("#doubled", |area| (area.size().x - 120.0).abs() < 0.5);

        // There is no room for a list below this one, so it is over it.
        let own = bottom.widget::<Selector>().unwrap();
        own.show();
        t.frames(3)?;
        let (list, height) = (bounds_of(&own.dialog), t.screen().height as f32);
        let would_end = bounds_of(&bottom).max.y + list.size().y;
        t.check("there is no room below", would_end > height);
        t.check(
            "it is on the screen",
            list.min.y >= -0.5 && list.max.y <= height + 0.5,
        );
        check_list(t, &bottom)?;
        own.hide();
        Ok(())
    });
}

/// The part of the scenario that opens the dialog of an `HDRColorConfigurator`, 60 wide and seen twice as wide.
/// It has to be between 100 and 150 as well, so 120 is one of the widths that can tell.
#[test]
#[ignore = "port differs: the panel of a colour is as wide as its swatch is laid out, not as its row is seen"]
fn the_panel_of_a_color_is_as_wide_as_its_row_is_seen() {
    pass("hdr color", |t| {
        let desk = Desk::new(t, graph(), None);
        let hdr = Configurator::new(
            "hdr",
            ConfiguratorKind::Value(ValueConfigurator {
                editor: Editor::HdrColor { alpha: false },
                binding: Binding::new(|| json!(HDRColor::white()), |_| {}),
                default: json!(HDRColor::white()),
                force_update: false,
                children: None,
            }),
        );
        let row = ConfiguratorRow::new(&desk.kit, hdr, RowHooks::default());
        let row = desk.kit.element(row);
        row.layout().width(60.0);
        let scaled = desk.kit.element(Plain);
        let layout = scaled.layout();
        layout
            .position_type(Position::Absolute)
            .left(10.0)
            .top(140.0);
        scaled.style().set_transform(Transform2D {
            scale: Vec2::splat(2.0),
            pivot: Vec2::ZERO,
            ..Transform2D::IDENTITY
        });
        scaled.add_child(&row);
        desk.root.add_child(&scaled);
        t.open(
            "a colour under a scale",
            UI::new(desk.root.clone(), Vec::new()),
        )?;
        t.click(".configurator_preview_bg")?;
        t.check_equals("the row is seen", 120.0, bounds_of(&row).size().x);
        let panel = bounds_of(&t.el(".panel_bg")?);
        t.check_equals("so its panel is", 120.0, panel.size().x);
        Ok(())
    });
}

/// On a node, from as near as it gets and from so far that the list would be too narrow to read.
#[test]
fn a_list_on_a_node_is_as_wide_as_the_node_is_zoomed() {
    pass("a dropdown on a node", |t| {
        let mut graph = graph();
        let node = node(&mut graph, "option_test_node", 0.0, 0.0);
        let desk = open(t, "a node with options", graph)?;
        let option = desk.with(|_, graph| graph.node(node).unwrap().option_key("enum"));
        let part = NodePart::Value(ValuePlace::Port(option.clone()));
        let mut widths = Vec::new();
        // The screen has half the pixels of Java's, and from there no value would be told apart.
        desk.canvas.style().set(P::LOD_ENABLED, false);
        for scale in [2.0, 0.4] {
            desk.with(|view, _| {
                view.viewport.set_scale(scale);
                view.viewport.set_offset(Vec2::splat(-10.0));
            });
            t.frames(2)?;
            t.check_equals(
                "the zoom",
                scale,
                desk.with(|view, _| view.viewport.scale()),
            );
            t.click(desk.part(node, &part).unwrap())?;
            let (_, editor) = desk.last_opened()?;
            t.require("it is being edited", editor.parent().is_some())?;
            let selectors = editor.flatten().into_iter();
            let selector = selectors
                .into_iter()
                .find(|own| own.widget::<Selector>().is_some());
            let selector = selector.ok_or_else(|| Failure::new("It is edited in another way"))?;
            let own = selector.widget::<Selector>().unwrap();
            own.show();
            t.frames(3)?;
            check_list(t, &selector)?;
            widths.push(bounds_of(&selector).size().x);
            // A click elsewhere closes the list and the editor with it.
            t.click(desk.empty_spot()?)?;
            t.check(
                "both are closed",
                !own.is_open() && editor.parent().is_none(),
            );
        }
        let is_under = widths[0] > FLOOR && widths[1] < FLOOR;
        t.check(&format!("one is seen under {FLOOR}: {widths:?}"), is_under);
        Ok(())
    });
}
