//! `NgtSelectAllScenario`, `NgtGlobalClipboardScenario`, `NgtInspectorOnlyOptionScenario`,
//! `NgtOptionRemovesPortScenario` and `GraphViewLodScenario` — a canvas in a UI, by mouse and keyboard.

use std::collections::HashSet;

use glam::Vec2;
use ldlib2::gui::ui::elements::graph_view::GraphViewLod;
use ldlib2::gui::ui::elements::inspector::Inspector;
use ldlib2::gui::ui::elements::text::TextElement;
use ldlib2::gui::ui::style::values::Length;
use ldlib2::gui::ui::widget::UI;
use ldlib2::nodegraph::gui::{InspectorLink, NodePart, ValuePlace};
use ldlib2::nodegraph::*;
use uuid::Uuid;

use crate::desk::*;
use crate::nodes::*;

/// `NgtSelectAllScenario` — ctrl+A selects everything on the canvas, and not the variable, which is on the
/// blackboard.
#[test]
fn everything_on_the_canvas_is_selected_and_nothing_else() {
    pass("select all", |t| {
        let mut graph = graph();
        let left = node(&mut graph, "test_add", 0.0, 0.0);
        let right = node(&mut graph, "test_add", 400.0, 0.0);
        let wire = wire(&mut graph, left, right, "in1");
        let note = graph.create_sticky_note(Vec2::new(0.0, 300.0));
        let mat = Vec2::new(400.0, 300.0);
        let mat = graph.create_placemat("Group", mat, Vec2::new(200.0, 120.0));
        let speed = VariableCreationInfos::new("speed", TypeHandle::FLOAT, VariableKind::Local);
        let speed = graph.create_variable(speed).unwrap();
        let desk = open(t, "one of every element", graph)?;

        t.click(desk.title(left))?;
        let selected =
            || -> HashSet<Uuid> { desk.with(|view, _| view.selection().iter().copied().collect()) };
        t.check_equals(
            "only that node is selected",
            HashSet::from([left]),
            selected(),
        );
        t.check_focused("#graph");
        t.key(KEY_A, CTRL)?;
        let all = HashSet::from([left, right, wire, note, mat]);
        t.check_equals("every element is", all, selected());
        t.check("the variable is not", !selected().contains(&speed));
        Ok(())
    });
}

/// `NgtGlobalClipboardScenario` — a copy is there when nothing is selected any more, and when the canvas it
/// came from is closed. A graph that can take none of it does not offer it.
#[test]
fn a_copy_outlives_the_selection_and_the_canvas() {
    const PASTE: &str = "graph.paste";
    pass("clipboard", |t| {
        let mut graph = graph();
        let add = node(&mut graph, "test_add", 0.0, 0.0);
        let desk = open(t, "the source", graph)?;
        let menu = desk.open_context_menu(t)?;
        t.check_equals("there is nothing to paste yet", 0, count(&menu, PASTE));
        t.click(desk.title(add))?;
        t.key(67, CTRL)?;
        t.click(desk.empty_spot()?)?;
        t.check(
            "nothing is selected",
            desk.with(|view, _| view.selection().is_empty()),
        );
        let count_nodes = |desk: &Desk| desk.with(|_, graph| graph.nodes().count());
        let menu = desk.open_context_menu(t)?;
        t.check_equals("it can be pasted", 1, count(&menu, PASTE));
        pick_from(t, menu, &[PASTE])?;
        t.check_equals("and is", 2, count_nodes(&desk));

        let desk = open(t, "another graph", TestGraph::new().model())?;
        let menu = desk.open_context_menu(t)?;
        t.check_equals("it can be pasted there", 1, count(&menu, PASTE));
        pick_from(t, menu, &[PASTE])?;
        let titles = desk.with(|_, graph| {
            let titles = graph.nodes().map(|node| graph.title(node.uid).unwrap());
            titles.collect::<Vec<_>>()
        });
        t.check_equals(
            "as the node that was copied",
            vec!["Add".to_owned()],
            titles,
        );

        let desk = open(t, "a graph without that node", TestGraph::other().model())?;
        let menu = desk.open_context_menu(t)?;
        t.check_equals("it cannot be pasted here", 0, count(&menu, PASTE));
        t.focus("#graph")?;
        t.key(KEY_V, CTRL)?;
        t.check_equals("nor by its key", 0, count_nodes(&desk));
        Ok(())
    });
}

/// `NgtInspectorOnlyOptionScenario` — each option is where it says, and not where it does not. Those that say
/// nothing are in both, and in the inspector all of them are below a heading.
#[test]
fn an_option_is_on_the_node_in_the_inspector_or_both() {
    pass("inspector only", |t| {
        let mut graph = graph();
        let node = node(&mut graph, "option_test_node", 0.0, 0.0);
        let desk = Desk::new(t, graph, None);
        let inspector = desk.kit.element(Inspector::new(&desk.kit));
        inspector.set_id("inspector");
        inspector
            .layout()
            .width(300.0)
            .height(Length::Percent(100.0));
        desk.root.add_child(&inspector);
        t.open(
            "a node with options",
            UI::new(desk.root.clone(), Vec::new()),
        )?;
        desk.wait_for_nodes(t)?;
        let _link = InspectorLink::new(&desk.canvas, &inspector).unwrap();

        for (option, is_on_node) in [
            ("enum", true),
            ("color", true),
            ("inspector_only", false),
            ("node_only", true),
        ] {
            let key = desk.with(|_, graph| graph.node(node).unwrap().option_key(option));
            let part = NodePart::Value(ValuePlace::Port(key));
            let is_there = desk.part(node, &part).is_some();
            t.check_equals(&format!("{option} on the node"), is_on_node, is_there);
        }

        t.click(desk.title(node))?;
        let labels = inspector.flatten().into_iter();
        let labels = labels.filter(|part| part.widget::<TextElement>().is_some());
        let names: Vec<_> = labels.map(|label| t.stage.text(&label)).collect();
        t.log(&format!("{names:?}"));
        let place = |name: &str| names.iter().position(|own| own == name);
        for option in ["enum", "color", "inspector_only"] {
            t.check(
                &format!("the inspector has {option}"),
                place(option).is_some(),
            );
        }
        t.check(
            "the inspector has no node_only",
            place("node_only").is_none(),
        );
        let headings = names.iter().filter(|name| *name == "graph.options");
        t.check_equals("one heading", 1, headings.count());
        let heading = place("graph.options");
        t.check("below what the node is", heading > place("graph.color"));
        t.check("above its options", heading < place("enum"));
        Ok(())
    });
}

/// `NgtOptionRemovesPortScenario` — a port goes while its editor is on the node.
///
/// **What differs.** In Java the editor of the port ticks once more and finds its value gone, and the scenario
/// listens to the log for that. No editor is there before somebody types here, so one is opened, and it has to
/// close by itself.
#[test]
fn a_port_goes_with_its_editor() {
    pass("option removes port", |t| {
        let mut graph = graph();
        let toggle = node(&mut graph, "toggle_port_test", 0.0, 0.0);
        let desk = open(t, "a node with a vector", graph)?;
        let vector = PortKey::input(toggle, "vector");
        let value = NodePart::Value(ValuePlace::Port(vector.clone()));
        let at = desk.part(toggle, &value);
        t.require("the vector is on the node", at.is_some())?;
        t.click(at.unwrap())?;
        let (_, editor) = desk.last_opened()?;
        t.check("it is being edited", editor.parent().is_some());

        desk.with(|_, graph| set_option(graph, toggle, "with_vector", false));
        t.wait_ms(250)?;
        t.check(
            "the port is gone",
            desk.with(|_, graph| graph.port(&vector).is_none()),
        );
        t.check("so is its place", desk.part(toggle, &value).is_none());
        t.check("and its editor", editor.parent().is_none());

        let option = desk.with(|_, graph| graph.node(toggle).unwrap().option_key("with_vector"));
        let option = desk.part(toggle, &NodePart::Value(ValuePlace::Port(option)));
        t.click(option.unwrap())?;
        t.check(
            "a click brings it back",
            desk.part(toggle, &value).is_some(),
        );
        Ok(())
    });
}

/// `GraphViewLodScenario` — how much is drawn goes by how many pixels a unit is, and it all comes back.
///
/// The game of the harness says that a unit is one pixel, so a zoom is a pixel scale in here. That it should not
/// is [`a_canvas_goes_by_the_pixels_of_the_run`]. What Java looks at pictures for is asked of what is drawn: nodes by their titles, and wires. The sweep of the
/// grid through one of its levels was for the eye alone, and is dropped. It would have caught lines that jump.
#[test]
fn less_is_drawn_from_afar_and_all_of_it_from_near() {
    const GRID: usize = 6;
    pass("lod", |t| {
        let mut graph = graph();
        for row in 0..GRID {
            let mut before = None;
            for column in 0..GRID {
                let class = if column == 0 {
                    "test_constant"
                } else {
                    "test_add"
                };
                let at = Vec2::new(column as f32 * 220.0, row as f32 * 150.0);
                let own = node(&mut graph, class, at.x, at.y);
                if let Some(before) = before.replace(own) {
                    wire(&mut graph, before, own, "in1");
                }
            }
        }
        let desk = open(t, "a grid of nodes", graph)?;
        t.check_equals(
            "all of them",
            GRID * GRID,
            desk.with(|_, graph| graph.nodes().count()),
        );
        let zoom = |t: &mut ldlib2::uitest::TestContext, scale: f32| {
            desk.with(|view, _| {
                let middle = view.viewport.to_canvas(view.viewport.area.center());
                view.viewport.set_scale(scale);
                view.viewport.center_on(middle);
            });
            t.frames(2)?;
            let now = desk.with(|view, _| view.viewport.scale());
            t.check(&format!("the scale is {scale}"), (now - scale).abs() < 0.02);
            Ok::<_, ldlib2::uitest::Failure>(())
        };
        let shown = || {
            use ldlib2::nodegraph::gui::DrawItem;
            desk.with(|view, graph| {
                let items = view.draw_all(graph, &desk.kit);
                let is_wire = |item: &&DrawItem| matches!(item, DrawItem::Line { .. });
                let is_text = |item: &&DrawItem| matches!(item, DrawItem::Text { .. });
                let has = |is: &dyn Fn(&&DrawItem) -> bool| items.iter().any(|item| is(&item));
                (view.viewport.lod(), has(&is_wire), has(&is_text))
            })
        };
        for (scale, lod, wires, texts) in [
            (2.0, GraphViewLod::Full, true, true),
            // Small, and still to be read.
            (0.75, GraphViewLod::Full, true, true),
            (0.45, GraphViewLod::Simplified, true, false),
            (0.2, GraphViewLod::Block, false, false),
            (2.0, GraphViewLod::Full, true, true),
        ] {
            zoom(t, scale)?;
            t.check_equals(&format!("at {scale}"), (lod, wires, texts), shown());
        }
        // Whoever does not like it can turn it off.
        use ldlib2::gui::ui::style::properties::PropertyRegistry as P;
        desk.canvas.style().set(P::LOD_ENABLED, false);
        t.frames(2)?;
        zoom(t, 0.2)?;
        t.check_equals("turned off", (GraphViewLod::Full, true, true), shown());
        Ok(())
    });
}

/// `zoomToPixelScale` of the same scenario, which divides by the scale of the window and then asks the canvas
/// whether it agrees, to find just this.
#[test]
#[ignore = "port differs: HarnessGame has no gui_scale, so a canvas takes a run at scale 2 for one at 1"]
fn a_canvas_goes_by_the_pixels_of_the_run() {
    pass("lod by pixels", |t| {
        let mut graph = graph();
        node(&mut graph, "test_add", 0.0, 0.0);
        let desk = open(t, "a node", graph)?;
        // What the run is at, unless it is told otherwise. It has 1920 pixels and 960 units.
        const GUI_SCALE: f32 = 2.0;
        t.check_equals("units", 960, t.screen().width);
        let known = desk.with(|view, _| view.viewport.gui_scale);
        t.check_equals("pixels to a unit", GUI_SCALE, known);
        for (pixels, expected) in [
            (2.0, GraphViewLod::Full),
            (0.75, GraphViewLod::Full),
            (0.45, GraphViewLod::Simplified),
            (0.2, GraphViewLod::Block),
        ] {
            let lod = desk.with(|view, _| {
                view.viewport.set_scale(pixels / GUI_SCALE);
                view.viewport.lod()
            });
            t.check_equals(&format!("at {pixels} pixels to a unit"), expected, lod);
        }
        Ok(())
    });
}
