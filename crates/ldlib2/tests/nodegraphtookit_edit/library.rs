//! `NgtPortRecommendationScenario`, `NgtNodeDescriptionScenario` and `NgtDescriptionControlsScenario` — the
//! library the canvas opens, what it recommends for a wire, and what it says about a node.
//!
//! What a description looks like in each of the nine themes is dropped, and so is the picture that the second of
//! the three is there to take. Both would have caught a stylesheet that forgets a part.

use std::rc::Rc;

use glam::Vec2;
use ldlib2::gui::ui::elements::keywords::TextWrap;
use ldlib2::gui::ui::elements::library::LibraryNode;
use ldlib2::gui::ui::elements::text::TextElement;
use ldlib2::gui::ui::elements::tree_list::TreeList;
use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
use ldlib2::gui::ui::util::ITreeNode;
use ldlib2::gui::ui::widget::{Plain, UIElement};
use ldlib2::nodegraph::gui::library::{Describe, LibraryPanel};
use ldlib2::nodegraph::gui::{LibraryItem, Request};
use ldlib2::nodegraph::*;
use ldlib2::uitest::target::bounds_of;
use ldlib2::uitest::{Failure, TestContext};

use crate::desk::*;
use crate::nodes::*;

type Tree = TreeList<LibraryNode<LibraryItem>>;

/// Drops a wire where there is nothing, and gives the classes that are recommended then.
fn drop_wire(
    t: &mut TestContext,
    desk: &Desk,
    port: &PortKey,
) -> Result<Vec<LibraryItem>, Failure> {
    let spot = desk.empty_spot()?;
    t.drag(desk.connector(port), spot)?;
    let (request, element) = desk.last_opened()?;
    let is_for_it =
        matches!(&request, Request::Library { end: Some(end), .. } if end.port == *port);
    t.require("the library is asked for", is_for_it)?;
    let panel = element.widget::<LibraryPanel>().expect("a library");
    let tree = panel.recommended.widget::<Tree>().and_then(Tree::root);
    let tree = tree.ok_or_else(|| Failure::new("Nothing is recommended"))?;
    let is_at_top = (bounds_of(&panel.recommended).min.y - bounds_of(&panel.results).min.y).abs();
    t.check(&format!("it is seen at once, {is_at_top}"), is_at_top < 8.0);
    let items = tree
        .children()
        .iter()
        .map(|node| node.key().clone())
        .collect();
    panel.hide();
    Ok(items)
}

/// `NgtPortRecommendationScenario`. A library lives as long as its window here, so none is scrolled from before.
#[test]
fn a_wire_is_offered_its_own_type_and_its_own_group_first() {
    pass("recommendation", |t| {
        let mut graph = graph();
        let add = node(&mut graph, "test_add", 0.0, 0.0);
        let desk = open(t, "one node", graph)?;
        let items = drop_wire(t, &desk, &PortKey::input(add, "in1"))?;
        // A constant has exactly that type as well, and its tree comes first.
        let is_node = matches!(&items[0], LibraryItem::Node { group, .. } if group == "test");
        t.check(&format!("{:?} is a node of its group", items[0]), is_node);

        let mut graph = TestGraph::recommendations().model();
        let source = node(&mut graph, "rec_order_source", 0.0, 0.0);
        let desk = open(t, "a node for each tier", graph)?;
        let items = drop_wire(t, &desk, &PortKey::output(source, "out"))?;
        let classes: Vec<_> = items
            .iter()
            .map(|item| match item {
                LibraryItem::Node { class, .. } => class.as_str(),
                _ => "not a node",
            })
            .collect();
        let expected = vec![
            "rec_order_same_group_float",
            "rec_order_other_group_float",
            "rec_order_same_group_object",
            "rec_order_other_group_object",
        ];
        t.check_equals("the best first", expected, classes);
        Ok(())
    });
}

const PARAGRAPH: &str = "This node exists to test the item library. It has three float inputs, so \
    dropping a float wire on an empty canvas lets you expand this entry and choose which one of alpha / beta / \
    gamma the new wire connects to.";

/// `TestDescriptionNode.createDescriptionUI`.
fn description(t: &TestContext) -> Describe {
    let kit = t.stage.tools.clone();
    Rc::new(move |class| {
        if class.name != "test_description" {
            return None;
        }
        let around = kit.element(Plain);
        around.add_class("description");
        for (text, times) in [(class.node.display_name(), 1), (PARAGRAPH.to_owned(), 4)] {
            for _ in 0..times {
                let label = kit.element(TextElement::label(&kit));
                label.widget::<TextElement>()?.set_text(text.as_str());
                label.style().set(P::TEXT_WRAP, TextWrap::Wrap);
                label.style().set(P::ADAPTIVE_HEIGHT, true);
                around.add_child(&label);
            }
        }
        Some(around)
    })
}

/// Opens the library at a place on screen, as the menu does.
fn open_library(t: &mut TestContext, desk: &Desk, at: Vec2) -> Result<UIElement, Failure> {
    let library = Request::Library {
        position: desk.with(|view, _| view.viewport.to_canvas(at)),
        end: None,
    };
    let canvas = &desk.canvas;
    let describe = Some(description(t));
    let element = ldlib2::nodegraph::gui::library::open(&desk.kit, canvas, &library, describe);
    t.frames(3)?;
    element.ok_or_else(|| Failure::new("The library did not open"))
}

/// Selects a node in it, as a click on its row would.
fn select(t: &mut TestContext, library: &UIElement, class: &str) -> Result<(), Failure> {
    let panel = library.widget::<LibraryPanel>().expect("a library");
    let is_it = |node: &LibraryNode<LibraryItem>| matches!(node.key(), LibraryItem::Node { class: own, .. } if own == class);
    let trees = panel.trees.flatten().into_iter();
    let found = trees.filter_map(|element| {
        let root = element.widget::<Tree>()?.root()?;
        let node = root.flatten().into_iter().find(is_it)?;
        Some((element, node))
    });
    let found: Vec<_> = found.collect();
    let [(tree, node)] = &found[..] else {
        return Err(Failure::new(format!(
            "{class} is there {} times",
            found.len()
        )));
    };
    tree.widget::<Tree>()
        .unwrap()
        .set_selected([node.clone()], true);
    t.frames(3)
}

/// `NgtNodeDescriptionScenario` and `NgtDescriptionControlsScenario`, on the panel the canvas opens. That it can
/// be scrolled as far as it is drawn is tested in `a_description_is_magnified_as_a_whole`, next to the panel.
#[test]
fn a_node_is_described_beside_the_library_as_large_as_one_likes() {
    pass("description", |t| {
        let mut graph = graph();
        node(&mut graph, "test_add", 0.0, 0.0);
        let desk = open(t, "a graph", graph)?;
        let library = open_library(t, &desk, Vec2::new(120.0, 70.0))?;
        select(t, &library, "test_description")?;
        let panel = library.widget::<LibraryPanel>().unwrap();
        t.check_count(".description", 1);
        let texts = || labels(&library);
        let title = t.stage.text(&texts()[0]);
        t.check_equals("its title", "Description Test".to_owned(), title);

        let is_beside = |panel: &LibraryPanel| {
            let (bar, body) = (bounds_of(&panel.zoom_bar), bounds_of(&panel.description));
            let is_right = body.min.x > bounds_of(&library).min.x;
            let gap = if is_right {
                bar.min.x - body.max.x
            } else {
                bar.max.x - body.min.x
            };
            gap.abs() < 1.0 && (bar.min.y - body.min.y).abs() < 1.0
        };
        t.check("the buttons are at its outer edge", is_beside(panel));
        let (zoom_in, zoom_out) = (
            ".__item-library_description-zoom-in__",
            ".__item-library_description-zoom-out__",
        );
        let is_on = |t: &TestContext, button: &str| t.el(button).map(|own| own.is_active());
        for button in [zoom_in, zoom_out] {
            let is_square = |size: Vec2| size.y > 0.0 && (size.x - size.y).abs() < 0.5;
            t.check_bounds(button, |area| is_square(area.size()));
        }
        t.check(
            "it cannot be smaller than it is",
            !is_on(t, zoom_out)? && is_on(t, zoom_in)?,
        );

        // Drawn larger than it is laid out, and as wide as before.
        let drawn = || {
            let texts = texts();
            let label = &texts[1];
            (
                bounds_of(label).size().x / label.size().x,
                bounds_of(label).size().x,
            )
        };
        let (_, width) = drawn();
        t.click(zoom_in)?;
        t.check_equals("a step larger", 1.25, panel.description_zoom());
        t.check(
            "so it is drawn",
            (drawn().0 - 1.25).abs() < 0.01 && (drawn().1 - width).abs() < 0.5,
        );
        t.check("it can be smaller now", is_on(t, zoom_out)?);
        for _ in 0..6 {
            if is_on(t, zoom_in)? {
                t.click(zoom_in)?;
            }
        }
        t.check_equals("as large as it goes", 2.0, panel.description_zoom());
        t.check("and no larger", !is_on(t, zoom_in)?);
        let (title, body) = (bounds_of(&texts()[0]), bounds_of(&panel.description));
        t.check("the title stays inside", body.grown(0.5).covers(title));
        t.hover(Vec2::new(
            title.center().x,
            title.min.y + title.size().y * 0.8,
        ))?;
        t.check(
            "and is where it is seen",
            texts()[0].is_self_or_child_hovered(),
        );

        select(t, &library, "test_add")?;
        t.check(
            "nothing is said about others",
            !panel.description.is_displayed(),
        );
        select(t, &library, "test_description")?;
        t.check("the next is as large", (drawn().0 - 2.0).abs() < 0.01);
        for _ in 0..4 {
            t.click(zoom_out)?;
        }
        t.check_equals("back to what it was", 1.0, panel.description_zoom());
        t.check("and no smaller", !is_on(t, zoom_out)?);

        let before = bounds_of(&panel.description);
        let edge = Vec2::new(before.max.x - 1.0, before.center().y);
        t.drag(edge, edge + Vec2::new(60.0, 0.0))?;
        let after = bounds_of(&panel.description);
        t.check(
            "it was pulled wider",
            after.size().x > before.size().x + 40.0,
        );
        t.check("and the buttons followed", is_beside(panel));
        panel.hide();

        // At the right edge of the screen there is only room on the left.
        let corner = Vec2::new(t.screen().width as f32, 70.0);
        let library = open_library(t, &desk, corner)?;
        select(t, &library, "test_description")?;
        let panel = library.widget::<LibraryPanel>().unwrap();
        let (own, body) = (bounds_of(&library), bounds_of(&panel.description));
        t.check("the library is on the screen", own.max.x <= corner.x + 0.5);
        t.check(
            "and its description on the left",
            body.max.x <= own.min.x + 0.5,
        );
        t.check("with the buttons", bounds_of(&panel.zoom_bar).min.x >= 0.0);
        Ok(())
    });
}

/// *The zoom survives the reopen.* In Java a view has one library for as long as it lives, and it is as large as
/// it was made and says things as large as was wanted. Here the canvas remembers that.
#[test]
fn a_library_opens_as_it_was_left() {
    pass("reopen the library", |t| {
        let desk = open(t, "a graph", graph())?;
        let library = open_library(t, &desk, Vec2::new(120.0, 70.0))?;
        let panel = library.widget::<LibraryPanel>().unwrap();
        panel.set_description_zoom(1.5);
        panel.set_description_width(180.0);
        panel.set_size(Vec2::new(170.0, 210.0));
        panel.hide();
        let library = open_library(t, &desk, Vec2::new(300.0, 70.0))?;
        let panel = library.widget::<LibraryPanel>().unwrap();
        t.check_equals("the zoom", 1.5, panel.description_zoom());
        t.check_equals("its size", Vec2::new(170.0, 210.0), library.size());
        select(t, &library, "test_description")?;
        let width = panel.description.size().x;
        t.check_equals("and that of the description", 180.0, width);
        Ok(())
    });
}

/// The labels of the description, the title first.
fn labels(library: &UIElement) -> Vec<UIElement> {
    let described = library.select(".description");
    described
        .first()
        .map(UIElement::children)
        .unwrap_or_default()
}
