//! The canvas as a whole. What one file does by itself is tested in that file.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use uuid::Uuid;

use super::area::Area;
use super::canvas::{GraphView, Hit, Refresh, Request, WireTarget};
use super::command::{Command, CommandError, Connection, NewNode, NodeSource, PortalCut};
use super::draw::DrawItem;
use super::fixture::{graph, input, measure, node, output, pair};
use super::preferences::Preferences;
use super::snap::SnapAnchor;
use super::wire::WireRouteStyle;
use crate::gui::ui::elements::Game;
use crate::gui::ui::elements::graph_view::GraphViewLod;
use crate::gui::ui::widget::Modifiers;
use crate::nodegraph::{
    Capabilities, ChangeHints, ElementId, GraphModel, WireReroutePointModel, WireSide,
};

const PLAIN: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    ..PLAIN
};
const ALT: Modifiers = Modifiers { alt: true, ..PLAIN };

/// A clipboard, and nothing else.
#[derive(Clone, Default)]
struct Clipboard(Rc<RefCell<String>>);

impl Game for Clipboard {
    fn clipboard(&self) -> String {
        self.0.borrow().clone()
    }

    fn set_clipboard(&self, text: &str) {
        self.0.replace(text.to_owned());
    }
}

/// A view of 1000 by 600 at 100, 50 on screen, with the corner of the canvas in its corner, that does
/// not snap and has straight wires.
fn view(graph: &GraphModel) -> GraphView {
    let preferences = Preferences {
        snap_to_grid: false,
        snap_to_elements: false,
        wire_style: WireRouteStyle::Straight,
        ..Preferences::default()
    };
    let mut view = GraphView::new(graph, preferences);
    view.measures = measure(graph);
    view.viewport.area = Area::new(Vec2::new(100.0, 50.0), Vec2::new(1000.0, 600.0));
    view
}

/// Where a place on the canvas is on screen.
fn at(view: &GraphView, x: f32, y: f32) -> Vec2 {
    view.viewport.to_screen(Vec2::new(x, y))
}

/// Presses the left button at one place on the canvas, moves, and lets go at the other.
fn drag(
    view: &mut GraphView,
    graph: &mut GraphModel,
    from: (f32, f32),
    to: (f32, f32),
    modifiers: Modifiers,
) -> Result<(), CommandError> {
    let (from, to) = (at(view, from.0, from.1), at(view, to.0, to.1));
    view.pointer_move(graph, from, modifiers);
    assert!(view.pointer_down(graph, from, 0, modifiers));
    view.pointer_move(graph, from.midpoint(to), modifiers);
    view.pointer_move(graph, to, modifiers);
    view.pointer_up(graph, to, 0, modifiers)
}

fn click(view: &mut GraphView, graph: &mut GraphModel, x: f32, y: f32, modifiers: Modifiers) {
    drag(view, graph, (x, y), (x, y), modifiers).unwrap();
}

mod looking {
    use super::*;

    #[test]
    fn an_empty_canvas_does_nothing_and_is_fine_with_everything() {
        let mut graph = graph();
        let mut view = view(&graph);
        let game = Clipboard::default();
        assert!(!view.frame_all(&graph) && !view.frame_selection(&graph));
        assert!(view.stacked(&graph).is_empty());
        view.select_all(&graph);
        drag(&mut view, &mut graph, (0.0, 0.0), (500.0, 500.0), PLAIN).unwrap();
        assert!(view.selection().is_empty() && view.region().is_none());
        for command in [
            "undo",
            "redo",
            "copy",
            "cut",
            "duplicate",
            "paste",
            "select-all",
        ] {
            assert_eq!(
                view.execute(&mut graph, command, &game),
                Ok(true),
                "{command}"
            );
        }
        assert_eq!(view.key_down(&mut graph, 261), Ok(true));
        assert!(!view.undo(&mut graph) && !graph.is_dirty());
        assert_eq!(view.hit_test(&graph, at(&view, 10.0, 10.0)), None);
        let is_grid = |item: &DrawItem| matches!(item, DrawItem::Fill { .. });
        assert!(view.draw(&graph).iter().all(is_grid));

        // The first node that is made does not make the view jump to it.
        view.set_area(&graph, view.viewport.area);
        let before = view.viewport.clone();
        node(&mut graph, "Add", 5000.0, 5000.0);
        view.measures = measure(&graph);
        view.set_area(&graph, view.viewport.area);
        assert_eq!(view.viewport, before);
    }

    #[test]
    fn a_graph_is_all_in_view_when_it_was_laid_out() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = GraphView::new(&graph, Preferences::default());
        let area = Area::new(Vec2::ZERO, Vec2::new(860.0, 400.0));
        view.set_area(&graph, area);
        assert_eq!(view.viewport.scale(), 1.0, "nothing to go by yet");
        view.measures = measure(&graph);
        view.set_area(&graph, area);
        // 400 wide with 15 around it, into twice that.
        assert_eq!(view.viewport.scale(), 2.0);
        let seen = view.viewport.visible();
        assert!([first, second].iter().all(|uid| {
            let area = view.scene(&graph).area(*uid);
            seen.covers(area.unwrap())
        }));
        // Only once: from then on it is the user's.
        view.viewport.set_offset(Vec2::ZERO);
        view.set_area(&graph, area);
        assert_eq!(view.viewport.offset(), Vec2::ZERO);
        view.select(&graph, [second]);
        assert!(view.frame_selection(&graph));
        assert_eq!(view.viewport.visible().center(), Vec2::new(350.0, 25.0));
    }

    #[test]
    fn right_and_middle_move_the_canvas_and_the_wheel_zooms_it() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut view = view(&graph);
        let (from, to) = (at(&view, 50.0, 40.0), at(&view, 90.0, 10.0));
        for (button, step) in [(2, 1.0), (1, 2.0)] {
            assert!(view.pointer_down(&graph, from, button, PLAIN));
            view.pointer_move(&graph, to, PLAIN);
            view.pointer_up(&mut graph, to, button, PLAIN).unwrap();
            assert_eq!(view.viewport.offset(), Vec2::new(-40.0, 30.0) * step);
        }
        assert_eq!(graph.position(first), Some(Vec2::ZERO));
        assert!(view.take_requests().is_empty(), "no menu after a drag");

        // Zoomed, what is hit moves along.
        view.viewport.set_offset(Vec2::ZERO);
        let place = at(&view, 100.0, 50.0);
        assert!(view.wheel(place, -5.0));
        assert_eq!(view.viewport.scale(), 0.5);
        assert_eq!(
            view.hit_test(&graph, place - Vec2::ONE),
            Some(Hit::Element(first))
        );
        let inside = place - Vec2::new(49.0, 24.0);
        assert_eq!(view.hit_test(&graph, inside), Some(Hit::Element(first)));
        assert_eq!(view.hit_test(&graph, inside - Vec2::X * 2.0), None);
        assert!(!view.wheel(Vec2::ZERO, 1.0), "beside the canvas");
    }

    #[test]
    fn at_both_ends_of_the_zoom_a_drag_goes_as_far_as_the_pointer() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        for steps in [100.0, -100.0] {
            let mut view = view(&graph);
            let corner = view.viewport.area.min;
            view.wheel(corner, steps);
            graph.set_position(first, Vec2::ZERO);
            let scale = view.viewport.scale();
            assert_eq!(scale, if steps > 0.0 { 2.0 } else { 0.1 });
            let from = corner + Vec2::splat(4.0);
            view.pointer_down(&graph, from, 0, PLAIN);
            let to = from + Vec2::new(60.0, 30.0);
            view.pointer_up(&mut graph, to, 0, PLAIN).unwrap();
            let moved = graph.position(first).unwrap() * scale;
            assert!(moved.distance(Vec2::new(60.0, 30.0)) < 1e-3, "{moved}");
        }
    }

    #[test]
    fn what_is_in_front_is_hit_and_what_is_not_drawn_is_not() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mat = graph.create_placemat("Mat", Vec2::new(-50.0, -50.0), Vec2::new(500.0, 300.0));
        let point = graph
            .insert_reroute_point(wire, 0, Vec2::new(188.0, 19.0))
            .unwrap();
        let mut view = view(&graph);
        view.viewport.set_offset(Vec2::splat(-100.0));
        let hit = |view: &GraphView, x, y| view.hit_test(&graph, at(view, x, y));
        assert_eq!(hit(&view, 50.0, 10.0), Some(Hit::Element(first)));
        assert_eq!(
            hit(&view, 102.0, 25.0),
            Some(Hit::Port(output(first, "out")))
        );
        assert_eq!(hit(&view, 298.0, 37.0), Some(Hit::Port(input(second, "b"))));
        assert_eq!(hit(&view, 150.0, 25.0), Some(Hit::Element(wire)));
        assert_eq!(hit(&view, 193.5, 25.0), Some(Hit::Dot(point, WireSide::To)));
        assert_eq!(hit(&view, 200.0, 25.0), Some(Hit::Element(point)));
        assert_eq!(
            hit(&view, 206.5, 25.0),
            Some(Hit::Dot(point, WireSide::From))
        );
        assert_eq!(hit(&view, 0.0, -30.0), Some(Hit::Element(mat)), "its title");
        assert_eq!(hit(&view, 0.0, 200.0), None, "and not the rest of it");

        // No connectors in an outline, and nothing but boxes from far away.
        view.viewport.set_scale(0.5);
        assert_eq!(hit(&view, 206.5, 25.0), Some(Hit::Element(point)));
        assert_eq!(hit(&view, 299.0, 25.0), Some(Hit::Element(wire)));
        view.viewport.set_scale(0.2);
        assert_eq!(hit(&view, 150.0, 25.0), None);
        assert_eq!(hit(&view, 50.0, 10.0), Some(Hit::Element(first)));
    }

    #[test]
    fn whoever_was_clicked_last_is_in_front() {
        let mut graph = graph();
        let nodes = [0.0, 10.0, 20.0].map(|x| node(&mut graph, "Add", x, 0.0));
        let note = graph.create_sticky_note(Vec2::new(0.0, 40.0));
        let mut view = view(&graph);
        let front = |view: &GraphView, graph: &GraphModel| {
            view.hit_test(graph, at(view, 50.0, 10.0))
                .unwrap()
                .element()
        };
        assert_eq!(front(&view, &graph), nodes[2]);
        click(&mut view, &mut graph, 2.0, 5.0, PLAIN);
        assert_eq!(front(&view, &graph), nodes[0]);
        assert_eq!(view.stacked(&graph), [nodes[1], nodes[2], nodes[0], note]);
    }
}

mod broken {
    use super::super::layout::GraphLayoutAlgorithm;
    use super::*;
    use crate::syncdata::PersistedSerializable;

    /// A file can say anything. Whatever that is, it can be looked at and the rest be worked with.
    #[test]
    fn a_node_at_infinity_does_not_take_the_others_along() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let third = node(&mut graph, "Add", 0.0, 200.0);
        graph.insert_reroute_point(wire, 0, Vec2::new(200.0, 50.0));
        graph.set_position(second, Vec2::new(f32::INFINITY, f32::NEG_INFINITY));
        let mut view = view(&graph);
        for style in WireRouteStyle::ALL {
            view.preferences = Preferences {
                wire_style: style,
                ..Preferences::default()
            };
            view.draw(&graph);
            view.hit_test(&graph, at(&view, 200.0, 50.0));
            view.preview(&graph, view.viewport.area);
            view.frame_all(&graph);
            assert!(view.viewport.offset().is_finite() && view.viewport.scale() > 0.0);
        }
        view.viewport.set_offset(Vec2::ZERO);
        view.viewport.set_scale(1.0);
        drag(&mut view, &mut graph, (10.0, 5.0), (42.0, 5.0), PLAIN).unwrap();
        assert_eq!(graph.position(first), Some(Vec2::new(32.0, 0.0)));
        for algorithm in GraphLayoutAlgorithm::ALL {
            let command = Command::AutoLayout {
                selection: Vec::new(),
                algorithm,
                grid: None,
            };
            view.dispatch(&mut graph, command).unwrap();
        }
        assert!(
            [first, third]
                .iter()
                .all(|uid| graph.position(*uid).unwrap().is_finite())
        );
        for command in [
            Command::CreateStickyNote(Vec2::NAN),
            Command::InsertReroutePoint {
                wire,
                index: 0,
                position: Vec2::INFINITY,
            },
        ] {
            let before = graph.to_value();
            assert_eq!(
                view.dispatch(&mut graph, command),
                Err(CommandError::Refused)
            );
            assert_eq!(graph.to_value(), before);
        }
    }
}

mod selecting {
    use super::*;

    #[test]
    fn a_box_selects_what_is_in_it() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let third = node(&mut graph, "Add", 0.0, 300.0);
        let mut view = view(&graph);
        // Panned and zoomed, so that the two spaces are not the same.
        view.viewport.set_offset(Vec2::new(-200.0, -100.0));
        view.viewport.set_scale(0.8);
        let (from, to) = (at(&view, 450.0, 100.0), at(&view, -50.0, -50.0));
        view.pointer_down(&graph, from, 0, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        let region = view.region().unwrap();
        assert!(
            region.min.distance(Vec2::splat(-50.0)) < 1e-3,
            "drawn backwards"
        );
        assert!(region.max.distance(Vec2::new(450.0, 100.0)) < 1e-3);
        assert!(
            view.is_selected(&graph, first) && view.selection().is_empty(),
            "not yet"
        );
        view.pointer_up(&mut graph, to, 0, PLAIN).unwrap();
        assert_eq!(view.selection(), [first, second, wire]);
        assert!(view.region().is_none());

        // Next to the nodes and through the wire.
        drag(&mut view, &mut graph, (150.0, 0.0), (250.0, 50.0), PLAIN).unwrap();
        assert_eq!(view.selection(), [wire]);
        click(&mut view, &mut graph, 600.0, 100.0, PLAIN);
        assert!(view.selection().is_empty());
        view.select_all(&graph);
        assert_eq!(view.selection(), [first, second, third, wire]);
    }

    #[test]
    fn a_click_selects_one_and_with_ctrl_adds_or_takes_away() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mut view = view(&graph);
        click(&mut view, &mut graph, 10.0, 10.0, PLAIN);
        assert_eq!(view.selection(), [first]);
        click(&mut view, &mut graph, 310.0, 10.0, CTRL);
        click(&mut view, &mut graph, 200.0, 25.0, CTRL);
        assert_eq!(view.selection(), [first, second, wire]);
        click(&mut view, &mut graph, 310.0, 10.0, CTRL);
        assert_eq!(view.selection(), [first, wire]);
        // One of several, without ctrl: the others go when it turns out not to be a drag.
        click(&mut view, &mut graph, 10.0, 10.0, PLAIN);
        assert_eq!(view.selection(), [first]);
        click(&mut view, &mut graph, 10.0, 10.0, CTRL);
        assert_eq!(view.selection(), [first], "the last one stays");
    }

    #[test]
    fn a_right_click_asks_for_a_menu_for_what_it_is_on() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.select(&graph, [first]);
        let mut right_click = |x: f32, y: f32| {
            let place = at(&view, x, y);
            view.pointer_down(&graph, place, 1, PLAIN);
            view.pointer_up(&mut graph, place, 1, PLAIN).unwrap();
            assert_eq!(view.take_requests(), [Request::Menu(place)]);
            view.selection().to_vec()
        };
        assert_eq!(right_click(600.0, 300.0), [first], "still");
        assert_eq!(right_click(310.0, 10.0), [second]);
    }

    #[test]
    fn what_cannot_be_selected_is_not() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let locked = Capabilities::NONE;
        graph.set_capabilities(first, locked);
        let mut view = view(&graph);
        click(&mut view, &mut graph, 10.0, 10.0, PLAIN);
        assert!(view.selection().is_empty());
        view.select_all(&graph);
        assert!(!view.selection().contains(&first) && view.selection().contains(&second));
    }
}

mod moving {
    use super::*;

    #[test]
    fn a_drag_moves_all_that_is_selected_and_can_be_undone() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let mut view = view(&graph);
        view.select(&graph, [first, second]);
        let (from, to) = (at(&view, 10.0, 10.0), at(&view, 30.0, 60.0));
        view.pointer_down(&graph, from, 0, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        // Seen, and not yet done. The wire is along.
        assert_eq!(graph.position(first), Some(Vec2::ZERO));
        let path = view.scene(&graph).wire_path(wire).unwrap();
        assert_eq!(
            path.points(),
            [Vec2::new(120.0, 75.0), Vec2::new(320.0, 75.0)]
        );
        view.pointer_up(&mut graph, to, 0, PLAIN).unwrap();
        let places = |graph: &GraphModel| [first, second].map(|uid| graph.position(uid).unwrap());
        assert_eq!(
            places(&graph),
            [Vec2::new(20.0, 50.0), Vec2::new(320.0, 50.0)]
        );
        assert_eq!(view.history().undo_name(), Some("graph.commands.move"));

        assert!(view.undo(&mut graph));
        assert_eq!(places(&graph), [Vec2::ZERO, Vec2::new(300.0, 0.0)]);
        assert_eq!(view.selection(), [first, second], "they are still there");
        assert!(!view.undo(&mut graph) && view.redo(&mut graph));
        assert_eq!(places(&graph)[0], Vec2::new(20.0, 50.0));
    }

    #[test]
    fn a_node_snaps_to_its_neighbour_and_shows_the_line() {
        let mut graph = graph();
        let [_, second, _] = pair(&mut graph);
        let third = node(&mut graph, "Add", 500.0, 200.0);
        let mut view = view(&graph);
        view.preferences = Preferences::default();
        let (from, to) = (at(&view, 510.0, 210.0), at(&view, 314.0, 217.0));
        view.pointer_down(&graph, from, 0, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        // 304 is 4 from the neighbour's edge. Below there is only the grid: 207 is 1 from 208.
        let [guide] = view.guides() else {
            panic!("{:?}", view.guides());
        };
        assert_eq!(
            (guide.vertical, guide.position, guide.anchor),
            (true, 300.0, SnapAnchor::Start)
        );
        assert_eq!((guide.start, guide.end), (0.0, 258.0));
        view.pointer_up(&mut graph, to, 0, PLAIN).unwrap();
        assert_eq!(graph.position(third), Some(Vec2::new(300.0, 208.0)));
        assert!(view.guides().is_empty());

        // With alt it is where the pointer has it.
        drag(&mut view, &mut graph, (310.0, 218.0), (313.0, 221.0), ALT).unwrap();
        assert_eq!(graph.position(third), Some(Vec2::new(303.0, 211.0)));
        assert_eq!(graph.position(second), Some(Vec2::new(300.0, 0.0)));
    }

    #[test]
    fn a_snap_reaches_as_far_on_screen_at_any_zoom() {
        let mut graph = graph();
        pair(&mut graph);
        let third = node(&mut graph, "Add", 500.0, 200.0);
        let mut view = view(&graph);
        view.preferences.snap_to_elements = true;
        let mut offset = |scale: f32| {
            view.viewport.set_scale(scale);
            let moved = Vec2::new(-190.0, 40.0);
            view.resolve_drag(&graph, &[third], moved, false).offset.x
        };
        assert_eq!(offset(1.0), -190.0, "10 is too far");
        assert_eq!(offset(0.5), -200.0, "that is 5 on screen");
    }

    #[test]
    fn several_that_are_snapped_stay_as_they_are_to_each_other() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        graph.set_position(second, Vec2::new(303.0, 5.0));
        let mut view = view(&graph);
        view.preferences.snap_to_grid = true;
        view.select(&graph, [first, second]);
        drag(&mut view, &mut graph, (10.0, 10.0), (17.0, 15.0), PLAIN).unwrap();
        let places = [first, second].map(|uid| graph.position(uid).unwrap());
        assert_eq!(places[1] - places[0], Vec2::new(303.0, 5.0));
        assert_ne!(places[0], Vec2::new(7.0, 5.0));
    }

    #[test]
    fn a_drag_goes_on_outside_of_the_canvas() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut view = view(&graph);
        drag(
            &mut view,
            &mut graph,
            (10.0, 10.0),
            (-4990.0, 3010.0),
            PLAIN,
        )
        .unwrap();
        assert_eq!(graph.position(first), Some(Vec2::new(-5000.0, 3000.0)));
        // A box that ends out there takes what is on the way.
        view.undo(&mut graph);
        drag(
            &mut view,
            &mut graph,
            (150.0, 100.0),
            (-9000.0, -9000.0),
            PLAIN,
        )
        .unwrap();
        assert_eq!(view.selection(), [first]);
        // But it cannot begin there.
        assert!(!view.pointer_down(&graph, Vec2::ZERO, 0, PLAIN));
        view.pointer_left();
        assert_eq!(view.hovered(&graph), None);
    }

    #[test]
    fn a_placemat_is_dragged_by_its_title_and_takes_its_nodes_along() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mat = graph.create_placemat("Mat", Vec2::new(-20.0, -40.0), Vec2::new(200.0, 200.0));
        let mut view = view(&graph);
        view.viewport.set_offset(Vec2::splat(-100.0));
        drag(&mut view, &mut graph, (0.0, -30.0), (0.0, 70.0), PLAIN).unwrap();
        let places = [mat, first, second].map(|uid| graph.position(uid).unwrap().y);
        assert_eq!(places, [60.0, 100.0, 0.0]);
        assert_eq!(
            view.selection(),
            [mat],
            "it is only the mat that is selected"
        );
        // On its body there is a box to draw.
        drag(&mut view, &mut graph, (-10.0, 200.0), (100.0, 120.0), PLAIN).unwrap();
        assert_eq!(view.selection(), [first]);
        assert_eq!(graph.position(mat).unwrap().y, 60.0);
    }

    #[test]
    fn what_is_deleted_in_the_middle_of_a_drag_is_let_go_of() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.select(&graph, [first, second]);
        let from = at(&view, 10.0, 10.0);
        view.pointer_down(&graph, from, 0, PLAIN);
        graph.delete_elements(&[second]);
        view.pointer_move(&graph, from + Vec2::splat(10.0), PLAIN);
        assert_eq!(view.selection(), [first]);
        graph.delete_elements(&[first]);
        view.pointer_move(&graph, from + Vec2::splat(20.0), PLAIN);
        assert_eq!(view.held_button(), None);
        view.pointer_up(&mut graph, from, 0, PLAIN).unwrap();
        assert_eq!(view.history().undo_name(), None);
    }
}

mod wiring {
    use super::*;

    /// Two `Add`s, a `Text`, and the view of them.
    fn three() -> (GraphModel, GraphView, [Uuid; 3]) {
        let mut graph = graph();
        let nodes = [
            node(&mut graph, "Add", 0.0, 0.0),
            node(&mut graph, "Add", 300.0, 0.0),
            node(&mut graph, "Text", 300.0, 200.0),
        ];
        let view = view(&graph);
        (graph, view, nodes)
    }

    #[test]
    fn a_wire_is_pulled_from_port_to_port_either_way() {
        for (from, to) in [
            ((100.0, 25.0), (300.0, 35.0)),
            ((300.0, 35.0), (100.0, 25.0)),
        ] {
            let (mut graph, mut view, [first, second, _]) = three();
            drag(&mut view, &mut graph, from, to, PLAIN).unwrap();
            assert!(
                graph
                    .wire_between(&output(first, "out"), &input(second, "b"))
                    .is_some()
            );
            assert!(view.undo(&mut graph));
            assert_eq!(graph.wires().count(), 0);
        }
    }

    #[test]
    fn a_wire_only_takes_to_a_port_that_fits() {
        let (mut graph, mut view, [first, second, text]) = three();
        let start = at(&view, 100.0, 25.0);
        view.pointer_down(&graph, start, 0, PLAIN);
        let mut target = |x, y| {
            view.pointer_move(&graph, at(&view, x, y), PLAIN);
            view.wire_drag().unwrap().0.target.clone()
        };
        assert_eq!(target(300.0, 225.0), None, "text");
        assert_eq!(target(400.0, 25.0), None, "another output");
        assert_eq!(target(0.0, 25.0), None, "its own node");
        assert_eq!(target(350.0, 10.0), None, "a node and no port");
        assert_eq!(
            target(300.0, 25.0),
            Some(WireTarget::Port(input(second, "a")))
        );
        // It snaps to the port, wherever on the connector the pointer is.
        view.pointer_move(&graph, at(&view, 303.0, 27.0), PLAIN);
        let end = at(&view, 300.0, 25.0);
        let lines = view.draw(&graph).into_iter().filter_map(|item| match item {
            DrawItem::Line { points, .. } => points.last().copied(),
            _ => None,
        });
        assert_eq!(lines.collect::<Vec<_>>(), [end]);

        // The node it leads to is deleted under it, and then the one it comes from.
        graph.delete_elements(&[second]);
        view.pointer_move(&graph, end, PLAIN);
        assert_eq!(view.wire_drag().unwrap().0.target, None);
        graph.delete_elements(&[first]);
        view.pointer_up(&mut graph, end, 0, PLAIN).unwrap();
        assert!(view.wire_drag().is_none() && view.take_requests().is_empty());
        assert!(graph.node(text).is_some() && graph.wires().count() == 0);
    }

    #[test]
    fn a_wire_that_ends_nowhere_asks_for_a_node() {
        let (mut graph, mut view, [first, ..]) = three();
        view.preferences.snap_to_grid = true;
        drag(&mut view, &mut graph, (100.0, 25.0), (203.0, 105.0), PLAIN).unwrap();
        let requests = view.take_requests();
        let [
            Request::Library {
                position,
                end: Some(end),
            },
        ] = &requests[..]
        else {
            panic!("{requests:?}");
        };
        assert_eq!(*position, Vec2::new(208.0, 112.0));
        let node = NewNode {
            source: NodeSource::Class("Add".into()),
            position: *position,
            connection: Connection::To {
                end: end.clone(),
                port: None,
            },
        };
        let made = view
            .dispatch(&mut graph, Command::CreateNodes(vec![node]))
            .unwrap();
        assert_eq!(view.selection(), made.created);
        assert!(
            graph
                .wire_between(&output(first, "out"), &input(made.created[0], "a"))
                .is_some()
        );

        // A twitch is a click, and outside of the canvas there is no place for a node.
        drag(&mut view, &mut graph, (100.0, 25.0), (108.0, 25.0), PLAIN).unwrap();
        drag(&mut view, &mut graph, (100.0, 25.0), (-500.0, 25.0), PLAIN).unwrap();
        assert!(view.take_requests().is_empty());
    }

    #[test]
    fn a_double_click_bends_a_wire_where_it_is() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        let mut view = view(&graph);
        let bend = |view: &mut GraphView, graph: &mut GraphModel, x: f32| {
            let place = at(view, x, 25.0);
            click(view, graph, x, 25.0, PLAIN);
            click(view, graph, x, 25.0, PLAIN);
            assert_eq!(view.double_click(graph, place, 0), Ok(true));
            view.selection()[0]
        };
        let last = bend(&mut view, &mut graph, 250.0);
        let first = bend(&mut view, &mut graph, 150.0);
        assert_eq!(graph.wire_reroute_points(wire), [first, last]);
        assert_eq!(
            graph.reroute_point(first).unwrap().center(),
            Vec2::new(150.0, 25.0)
        );
        let nowhere = at(&view, 200.0, 300.0);
        assert_eq!(view.double_click(&mut graph, nowhere, 0), Ok(false));
        assert_eq!(
            view.double_click(&mut graph, at(&view, 10.0, 10.0), 0),
            Ok(false)
        );
    }

    #[test]
    fn a_reroute_point_can_be_dragged_onto_its_own_wire() {
        for style in WireRouteStyle::ALL {
            let mut graph = graph();
            let [_, _, wire] = pair(&mut graph);
            let corner = WireReroutePointModel::center_to_position(Vec2::new(200.0, 200.0));
            let point = graph.insert_reroute_point(wire, 0, corner).unwrap();
            let mut view = view(&graph);
            view.preferences.wire_style = style;
            // Back into the line between its ports, onto a port, and past the one it leads to.
            for to in [(200.0, 25.0), (100.0, 25.0), (500.0, 25.0)] {
                let center = graph.reroute_point(point).unwrap().center();
                drag(&mut view, &mut graph, center.into(), to, PLAIN).unwrap();
                assert_eq!(graph.reroute_point(point).unwrap().center(), Vec2::from(to));
                let path = view.scene(&graph).wire_path(wire).unwrap();
                let [arrival, departure] = view.scene(&graph).dots(point).unwrap();
                assert!(
                    path.points().iter().all(|point| point.is_finite()),
                    "{style:?}"
                );
                assert!(
                    path.is_hit(arrival) && path.is_hit(departure),
                    "{style:?} at {to:?}"
                );
                assert_eq!(graph.wire_reroute_points(wire), [point]);
                // Off the port again, whose connector would be in the way.
                graph.set_position(point, corner);
            }
        }
    }

    #[test]
    fn a_wire_from_a_dot_dropped_on_its_own_point_changes_nothing() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        let corner = WireReroutePointModel::center_to_position(Vec2::new(200.0, 200.0));
        let point = graph.insert_reroute_point(wire, 0, corner).unwrap();
        let mut view = view(&graph);
        // From one of its dots to the other.
        for (from, to) in [(206.5, 193.5), (193.5, 206.5)] {
            drag(&mut view, &mut graph, (from, 200.0), (to, 200.0), PLAIN).unwrap();
            view.take_requests();
            assert_eq!(graph.wire_reroute_points(wire), [point]);
            assert_eq!(graph.wires().count(), 1);
            assert_eq!(view.history().undo_name(), None);
        }
    }

    #[test]
    fn a_point_takes_a_branch_and_another_source() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let corner = WireReroutePointModel::center_to_position(Vec2::new(200.0, 200.0));
        let point = graph.insert_reroute_point(wire, 0, corner).unwrap();
        let other = node(&mut graph, "Add", 0.0, 400.0);
        let mut view = view(&graph);
        // From the dot that wires leave, to `b`.
        drag(&mut view, &mut graph, (206.5, 200.0), (300.0, 35.0), PLAIN).unwrap();
        let branch = graph
            .wire_between(&output(first, "out"), &input(second, "b"))
            .unwrap();
        assert_eq!(graph.wire_reroute_points(branch), [point]);
        // From an output to the point: it is the source of both now.
        drag(&mut view, &mut graph, (100.0, 425.0), (193.5, 200.0), PLAIN).unwrap();
        assert_eq!(graph.reroute_source(point), Some(&output(other, "out")));
        assert_eq!(graph.wires_through(point).len(), 2);
        assert!(view.undo(&mut graph));
        assert_eq!(graph.reroute_source(point), Some(&output(first, "out")));
    }
}

mod changing {
    use super::*;

    #[test]
    fn a_command_can_be_refused_and_is_told_of_when_it_was_not() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut view = view(&graph);
        let told: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let listener = Rc::clone(&told);
        view.listeners.push(Rc::new(move |command, _| {
            listener.borrow_mut().push(command.name())
        }));
        view.interceptor = Some(Rc::new(|command, _| !matches!(command, Command::Delete(_))));
        view.select(&graph, [first]);
        assert_eq!(view.key_down(&mut graph, 261), Err(CommandError::Vetoed));
        assert!(graph.node(first).is_some());
        view.dispatch(&mut graph, Command::CreateStickyNote(Vec2::ZERO))
            .unwrap();
        assert_eq!(told.take(), ["graph.commands.create_sticky_note"]);
    }

    #[test]
    fn a_graph_that_is_only_shown_can_be_looked_at_and_copied() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut view = view(&graph);
        view.read_only = true;
        let before = graph.changes().clone();
        drag(&mut view, &mut graph, (10.0, 10.0), (200.0, 200.0), PLAIN).unwrap();
        assert_eq!(view.selection(), [first]);
        drag(&mut view, &mut graph, (100.0, 25.0), (300.0, 35.0), PLAIN).unwrap();
        let game = Clipboard::default();
        for (command, is_done) in [
            ("copy", true),
            ("select-all", true),
            ("cut", false),
            ("undo", false),
        ] {
            assert_eq!(
                view.execute(&mut graph, command, &game),
                Ok(is_done),
                "{command}"
            );
        }
        assert!(!game.clipboard().is_empty());
        assert_eq!(view.key_down(&mut graph, 261), Ok(false));
        let note = Command::CreateStickyNote(Vec2::ZERO);
        assert_eq!(view.dispatch(&mut graph, note), Err(CommandError::ReadOnly));
        let place = at(&view, 600.0, 300.0);
        view.pointer_down(&graph, place, 1, PLAIN);
        view.pointer_up(&mut graph, place, 1, PLAIN).unwrap();
        assert!(
            view.take_requests().is_empty(),
            "there would be nothing in the menu"
        );
        assert_eq!(graph.changes(), &before);
    }

    #[test]
    fn a_copy_lands_with_its_corner_at_the_pointer_in_any_graph() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let (mut view, game) = (view(&graph), Clipboard::default());
        view.preferences.snap_to_grid = true;
        view.select(&graph, [second, first]);
        view.execute(&mut graph, "cut", &game).unwrap();
        assert_eq!(graph.nodes().count(), 0);

        let mut other = super::graph();
        let mut there = super::view(&other);
        there.preferences.snap_to_grid = true;
        there.pointer_move(&other, at(&there, 101.0, 199.0), PLAIN);
        there.execute(&mut other, "paste", &game).unwrap();
        let mut places: Vec<_> = other.nodes().map(|node| node.settings.position).collect();
        places.sort_by(|a, b| a.x.total_cmp(&b.x));
        assert_eq!(places, [Vec2::new(96.0, 192.0), Vec2::new(396.0, 192.0)]);
        assert_eq!((there.selection().len(), other.wires().count()), (2, 1));
        assert!(there.undo(&mut other));
        assert_eq!(other.nodes().count(), 0);

        // Whatever else is on the clipboard means nothing here.
        for text in [
            "",
            "hello",
            "{}",
            r#"{"ldlib2:graph_elements": [1, {"nodes": 3}]}"#,
        ] {
            game.set_clipboard(text);
            let _ = there.execute(&mut other, "paste", &game);
            assert_eq!(other.nodes().count(), 0, "{text}");
        }
    }

    #[test]
    fn a_file_dropped_on_the_canvas_is_a_node_unless_it_is_this_one() {
        let mut graph = graph();
        let mut view = view(&graph);
        view.own_path = Some("graphs/own.graph.json".into());
        let place = at(&view, 100.0, 100.0);
        let own = view.drop_graph(&mut graph, "graphs/own.graph.json", place);
        assert_eq!(own, Err(CommandError::Refused));
        let beside = view.drop_graph(&mut graph, "graphs/other.graph.json", Vec2::ZERO);
        assert_eq!(beside, Err(CommandError::Refused));
        view.drop_graph(&mut graph, "graphs/other.graph.json", place)
            .unwrap();
        let node = graph.nodes().next().unwrap();
        assert_eq!(
            (node.settings.name.as_str(), node.settings.position),
            ("other", Vec2::splat(100.0))
        );
    }

    #[test]
    fn whoever_draws_the_nodes_is_told_what_to_draw_again() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        assert_eq!(
            view.take_refresh(&mut graph),
            Refresh::All,
            "all of it is new"
        );
        graph.move_by(first, Vec2::ONE);
        let passing = graph.create_sticky_note(Vec2::ZERO);
        graph.delete_elements(&[passing]);
        let note = graph.create_sticky_note(Vec2::ZERO);
        graph.edit_sticky_note(note, |note| note.content = "x".into());
        let Refresh::Changes(changes) = view.take_refresh(&mut graph) else {
            panic!("nothing was loaded");
        };
        assert_eq!(changes.hints(first), ChangeHints::LAYOUT);
        assert!(changes.deleted_models.is_empty(), "nobody ever saw it");
        assert_eq!(changes.new_models.len(), 1);
        assert!(
            !changes.changed_models.contains_key(&ElementId::Model(note)),
            "it is new"
        );

        // After a command that failed halfway every element is another, as after an undo.
        let missing = PortalCut {
            wire: Uuid::new_v4(),
            start: Vec2::ZERO,
            end: Vec2::ZERO,
        };
        view.dispatch(&mut graph, Command::WiresToPortals(vec![missing]))
            .unwrap_err();
        assert_eq!(view.take_refresh(&mut graph), Refresh::All);
        view.dispatch(&mut graph, Command::Delete(vec![second]))
            .unwrap();
        assert!(matches!(view.take_refresh(&mut graph), Refresh::Changes(_)));
        assert!(view.undo(&mut graph));
        assert_eq!(view.take_refresh(&mut graph), Refresh::All);
    }

    #[test]
    fn a_graph_inside_of_another_is_edited_in_place() {
        let mut outer = graph();
        let inner = outer.add_local_subgraph(outer.create_local_subgraph(None).unwrap());
        let mut view = outer
            .edit_local_subgraph(inner, |inner| view(inner))
            .unwrap();
        let place = at(&view, 50.0, 50.0);
        outer.edit_local_subgraph(inner, |inner| {
            let note = Command::CreateStickyNote(Vec2::splat(20.0));
            view.dispatch(inner, note).unwrap();
            assert!(view.hit_test(inner, place).is_some());
        });
        assert_eq!(
            outer.local_subgraph(inner).unwrap().sticky_notes().count(),
            1
        );
        assert_eq!(
            outer.edit_local_subgraph(inner, |inner| view.undo(inner)),
            Some(true)
        );
        assert_eq!(
            outer.local_subgraph(inner).unwrap().sticky_notes().count(),
            0
        );
    }
}

/// What a review of this package found.
mod reviewed {
    use super::*;
    use crate::syncdata::PersistedSerializable;

    #[test]
    fn another_source_has_to_fit_every_wire_through_the_point() {
        let mut graph = graph();
        let nodes = [("Place", 0.0), ("Place", 300.0), ("Text", 600.0)];
        let [source, whole, _] = nodes.map(|(class, x)| node(&mut graph, class, x, 0.0));
        let numbers = node(&mut graph, "Add", 300.0, 200.0);
        let wire = graph
            .create_wire(&output(source, "pos"), &input(whole, "pos"))
            .unwrap();
        let corner = WireReroutePointModel::center_to_position(Vec2::new(200.0, 200.0));
        let point = graph.insert_reroute_point(wire, 0, corner).unwrap();
        // A second branch, to something of another type.
        let branch = graph
            .create_wire(&output(source, "pos"), &input(numbers, "a"))
            .unwrap();
        graph.set_route(branch, Some(point));
        let other = node(&mut graph, "Place", 0.0, 400.0);
        let mut view = view(&graph);
        let fits = |port| graph.is_compatible_port(&output(other, "pos"), &port);
        assert!(fits(input(whole, "pos")) && !fits(input(numbers, "a")));
        drag(&mut view, &mut graph, (193.5, 200.0), (100.0, 425.0), PLAIN).unwrap();
        assert_eq!(graph.reroute_source(point), Some(&output(source, "pos")));
    }

    #[test]
    fn what_was_pasted_can_be_undone_done_again_and_saved() {
        let mut graph = graph();
        let mut view = view(&graph);
        let note = graph.create_sticky_note(Vec2::ZERO);
        view.select(&graph, [note]);
        let mut copied = view.copy(&graph).unwrap();
        // More than a float can hold. It would be saved as nothing, and not be read again.
        copied.elements["stickyNotes"][0]["position"][0] = serde_json::json!(1e39);
        let before = graph.to_value();
        let refused = view.paste(&mut graph, copied, None);
        assert_eq!(refused, Err(CommandError::Refused));
        assert_eq!(graph.to_value(), before);
    }

    #[test]
    fn what_cannot_be_copied_by_itself_is_not_cut() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        let context = node(&mut graph, "Pass", 500.0, 300.0);
        let block = graph.insert_block(context, "Blend", None).unwrap();
        let (mut view, game) = (view(&graph), Clipboard::default());
        game.set_clipboard("something else");
        for alone in [wire, block] {
            view.select(&graph, [alone]);
            for command in ["copy", "cut"] {
                view.execute(&mut graph, command, &game).unwrap();
                assert_eq!(game.clipboard(), "something else");
                assert!(graph.element(alone).is_some());
            }
        }
    }

    #[test]
    fn a_context_is_pasted_at_the_pointer_with_its_blocks_selected() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 500.0, 300.0);
        graph.insert_block(context, "Blend", None).unwrap();
        let mut view = view(&graph);
        view.select_all(&graph);
        assert_eq!(view.selection().len(), 2);
        let copied = view.copy(&graph).unwrap();
        view.paste(&mut graph, copied, Some(Vec2::new(40.0, 50.0)))
            .unwrap();
        assert_eq!(
            graph.position(view.selection()[0]),
            Some(Vec2::new(40.0, 50.0))
        );
    }

    #[test]
    fn zooming_in_the_middle_of_a_drag_moves_nothing() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut view = view(&graph);
        let (from, to) = (at(&view, 10.0, 10.0), at(&view, 110.0, 60.0));
        view.pointer_down(&graph, from, 0, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        assert!(view.wheel(to, 10.0));
        view.pointer_up(&mut graph, to, 0, PLAIN).unwrap();
        assert_eq!(graph.position(first), Some(Vec2::new(100.0, 50.0)));

        // The corner of a box stays where it was put, and so does what a pan has hold of.
        view.viewport.set_scale(1.0);
        view.viewport.set_offset(Vec2::ZERO);
        let (from, to) = (at(&view, 10.0, 300.0), at(&view, 410.0, 400.0));
        view.pointer_down(&graph, from, 0, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        view.wheel(to, -5.0);
        let region = view.region().unwrap();
        assert!(
            region.min.distance(Vec2::new(10.0, 300.0)) < 1e-3,
            "{region:?}"
        );
        view.cancel();
        let held = view.viewport.to_canvas(from);
        view.pointer_down(&graph, from, 2, PLAIN);
        view.pointer_move(&graph, to, PLAIN);
        view.wheel(to, 3.0);
        view.pointer_move(&graph, from, PLAIN);
        assert!(view.viewport.to_canvas(from).distance(held) < 1e-3);
    }

    #[test]
    fn a_note_alone_is_not_all_there_is_to_see() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        graph.create_sticky_note(Vec2::new(2000.0, 0.0));
        let mut view = GraphView::new(&graph, Preferences::default());
        let area = Area::new(Vec2::ZERO, Vec2::new(800.0, 400.0));
        view.set_area(&graph, area);
        view.measures = measure(&graph);
        view.set_area(&graph, area);
        let node = view.scene(&graph).area(first).unwrap();
        assert!(view.viewport.visible().covers(node));
    }

    #[test]
    fn a_wire_that_goes_another_way_leaves_no_points_behind() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let old = graph
            .insert_reroute_point(wire, 0, Vec2::new(188.0, 194.0))
            .unwrap();
        let branch = graph
            .create_wire(&output(first, "out"), &input(second, "b"))
            .unwrap();
        let new = graph
            .insert_reroute_point(branch, 0, Vec2::new(188.0, 294.0))
            .unwrap();
        let mut view = view(&graph);
        // From the dot of the new point to the port its wire is at already.
        drag(&mut view, &mut graph, (206.5, 300.0), (300.0, 25.0), PLAIN).unwrap();
        assert_eq!(graph.wire_reroute_points(wire), [new]);
        assert!(graph.reroute_point(old).is_none());
    }

    #[test]
    fn a_double_click_is_two_on_the_same_wire() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        let mut view = view(&graph);
        let place = at(&view, 200.0, 25.0);
        // The UI only knows that both were on the canvas.
        click(&mut view, &mut graph, 200.0, 300.0, PLAIN);
        click(&mut view, &mut graph, 200.0, 25.0, PLAIN);
        assert_eq!(view.double_click(&mut graph, place, 0), Ok(false));
        assert!(graph.wire_reroute_points(wire).is_empty());
        click(&mut view, &mut graph, 200.0, 25.0, PLAIN);
        assert_eq!(view.double_click(&mut graph, place, 0), Ok(true));
    }
}

mod menus {
    use super::super::menu::MenuChoice;
    use super::*;
    use crate::gui::ui::util::{ITreeNode, MenuBuilder, MenuKey, MenuNode};
    use crate::nodegraph::NodeKind;

    fn name(node: &MenuNode) -> String {
        match node.key() {
            MenuKey::Entry { name, .. } => name.clone(),
            MenuKey::CrossLine => "-".into(),
        }
    }

    /// The names in the menu that everything has, and those below the second line.
    fn entries(view: &GraphView, graph: &GraphModel, game: &dyn Game) -> Vec<String> {
        let menu = view.menu(graph, at(view, 200.0, 25.0), game, |_| {});
        menu.children().iter().map(name).collect()
    }

    /// Picks an entry by its name.
    fn pick(view: &mut GraphView, graph: &mut GraphModel, path: &[&str], game: &dyn Game) {
        let chosen: Rc<Cell<Option<MenuChoice>>> = Rc::default();
        let slot = Rc::clone(&chosen);
        let place = at(view, 200.0, 25.0);
        let mut entry = view.menu(graph, place, game, move |choice| slot.set(Some(choice)));
        for step in path {
            let inside = entry.children();
            let found = inside.iter().find(|child| name(child) == *step);
            entry = found.unwrap_or_else(|| panic!("no {step}")).clone();
        }
        assert!(MenuBuilder::handle(&entry));
        view.choose(graph, chosen.take().unwrap(), game).unwrap();
    }

    const ALWAYS: [&str; 6] = [
        "graph.commands.add_node",
        "graph.create_sticky_note",
        "graph.create_placemat",
        "-",
        "graph.auto_layout",
        "graph.wire_style",
    ];

    #[test]
    fn the_menu_has_what_everything_selected_can_do() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let game = Clipboard::default();
        let mut view = view(&graph);
        assert_eq!(entries(&view, &graph, &game), ALWAYS);
        let mut below = |selection: &[Uuid]| {
            view.select(&graph, selection.iter().copied());
            entries(&view, &graph, &game).split_off(ALWAYS.len())
        };
        let node = below(&[first]);
        for entry in [
            "graph.rename",
            "graph.color_picker",
            "graph.toggle_collapse",
            "graph.delete",
        ] {
            assert_eq!(
                node.iter().any(|other| other == entry),
                entry != "graph.rename",
                "{entry}"
            );
        }
        let both = below(&[first, second]);
        assert!(
            !both.contains(&"graph.color_picker".to_owned()),
            "that is for one"
        );
        let wires = below(&[wire]);
        let own = [
            "graph.commands.insert_reroute_point",
            "graph.commands.covert_wires_to_portals",
        ];
        assert_eq!(wires[wires.len() - 2..], own);
        view.read_only = true;
        assert!(entries(&view, &graph, &game).is_empty());
    }

    #[test]
    fn what_is_picked_is_done() {
        let mut graph = graph();
        let [first, second, wire] = pair(&mut graph);
        let game = Clipboard::default();
        let mut view = view(&graph);
        view.select(&graph, [wire]);
        pick(
            &mut view,
            &mut graph,
            &["graph.commands.insert_reroute_point"],
            &game,
        );
        assert_eq!(graph.wire_reroute_points(wire).len(), 1);
        view.select(&graph, [wire]);
        pick(
            &mut view,
            &mut graph,
            &["graph.commands.covert_wires_to_portals"],
            &game,
        );
        let is_entry =
            |uid: Uuid| matches!(graph.node(uid).unwrap().kind, NodeKind::PortalEntry(_));
        assert!(
            graph
                .connected_ports(&output(first, "out"))
                .iter()
                .all(|port| is_entry(port.node))
        );
        let entry = graph.connected_ports(&output(first, "out"))[0].node;
        assert_eq!(
            graph.position(entry),
            Some(Vec2::new(220.0, 25.0)),
            "120 from the port"
        );

        view.select(&graph, [first]);
        pick(&mut view, &mut graph, &["graph.toggle_collapse"], &game);
        assert!(graph.node(first).unwrap().settings.collapsed);
        pick(
            &mut view,
            &mut graph,
            &["graph.disconnect_all_wires"],
            &game,
        );
        assert!(!graph.is_connected(&output(first, "out")));
        pick(&mut view, &mut graph, &["graph.copy"], &game);
        pick(&mut view, &mut graph, &["graph.paste"], &game);
        assert_eq!(
            graph.position(view.selection()[0]),
            Some(Vec2::new(200.0, 25.0))
        );
        view.select(&graph, [first, second]);
        pick(&mut view, &mut graph, &["graph.create_placemat"], &game);
        let mat = graph.placemats().next().unwrap();
        assert_eq!(
            (mat.position, mat.size),
            (Vec2::new(-20.0, -49.0), Vec2::new(440.0, 119.0))
        );
        pick(&mut view, &mut graph, &["graph.color_picker"], &game);
        assert!(matches!(view.take_requests()[..], [Request::PickColor(_)]));

        let curved = WireRouteStyle::Curved;
        pick(
            &mut view,
            &mut graph,
            &["graph.wire_style", curved.translation_key()],
            &game,
        );
        assert_eq!(view.preferences.wire_style, curved);
        pick(
            &mut view,
            &mut graph,
            &["graph.auto_layout", "graph.layout.grid"],
            &game,
        );
    }

    #[test]
    fn a_context_and_its_blocks_have_entries_of_their_own() {
        let mut graph = graph();
        let context = node(&mut graph, "Pass", 0.0, 0.0);
        let blocks = [0, 1].map(|_| graph.insert_block(context, "Blend", None).unwrap());
        let game = Clipboard::default();
        let mut view = view(&graph);
        // Hit one above the other, and by itself.
        assert_eq!(
            view.hit_test(&graph, at(&view, 60.0, 90.0)),
            Some(Hit::Element(blocks[1]))
        );
        view.select(&graph, [context]);
        pick(&mut view, &mut graph, &["graph.add_block"], &game);
        assert_eq!(view.take_requests(), [Request::BlockLibrary(context)]);
        view.select(&graph, [blocks[1]]);
        let menu = entries(&view, &graph, &game);
        assert!(!menu.contains(&"graph.move_block_down".to_owned()));
        pick(&mut view, &mut graph, &["graph.move_block_up"], &game);
        let order = graph.node(context).unwrap().kind.blocks().to_vec();
        assert_eq!(order, [blocks[1], blocks[0]]);
        // A block cannot be dragged out by itself.
        drag(&mut view, &mut graph, (60.0, 40.0), (400.0, 400.0), PLAIN).unwrap();
        assert_eq!(graph.position(context), Some(Vec2::ZERO));
    }
}

mod drawing {
    use super::*;
    use crate::nodegraph::TypeHandle;

    /// Which kinds of item there are, in order, without the grid.
    fn kinds(view: &GraphView, graph: &GraphModel) -> Vec<&'static str> {
        let items = view
            .draw(graph)
            .into_iter()
            .skip(view.viewport.grid().len());
        let kind = |item| match item {
            DrawItem::Fill { .. } => "fill",
            DrawItem::Border { .. } => "border",
            DrawItem::Rounded { .. } => "rounded",
            DrawItem::Line { has_glow: true, .. } => "wire",
            DrawItem::Line { .. } => "line",
            DrawItem::Picture { .. } => "picture",
            DrawItem::Text { .. } => "text",
            DrawItem::Element { .. } => "element",
        };
        items.map(kind).collect()
    }

    #[test]
    fn less_is_drawn_the_farther_away_it_is() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        graph.insert_reroute_point(wire, 0, Vec2::new(188.0, 100.0));
        let mut view = view(&graph);
        let full = [
            "wire", "rounded", "line", "rounded", "rounded", "element", "element",
        ];
        assert_eq!(kinds(&view, &graph), full);
        view.viewport.set_scale(0.5);
        assert_eq!(
            kinds(&view, &graph),
            ["line", "rounded", "element", "element"]
        );
        view.viewport.set_scale(0.2);
        assert_eq!(kinds(&view, &graph), ["fill", "fill"]);
        // The same at a scale where that is as large as it was.
        view.viewport.gui_scale = 5.0;
        assert_eq!(kinds(&view, &graph), full);
    }

    #[test]
    fn what_is_out_of_view_is_not_drawn() {
        let mut graph = graph();
        let [_, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.viewport.set_offset(Vec2::new(150.0, 0.0));
        assert_eq!(kinds(&view, &graph), ["wire", "element"]);
        view.viewport.set_offset(Vec2::new(5000.0, 0.0));
        assert!(kinds(&view, &graph).is_empty());
        // Nor is a wire whose node is gone.
        view.viewport.set_offset(Vec2::ZERO);
        graph.delete_elements(&[second]);
        assert_eq!(kinds(&view, &graph), ["element"]);
    }

    #[test]
    fn items_are_where_they_are_on_screen() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut view = view(&graph);
        view.viewport.set_scale(2.0);
        view.select(&graph, [second]);
        view.pointer_move(&graph, at(&view, 20.0, 10.0), PLAIN);
        let items = view.draw(&graph);
        let [
            ..,
            DrawItem::Line { points, reach, .. },
            DrawItem::Element {
                uid,
                area,
                scale,
                lod,
                is_hovered,
                is_selected,
            },
            DrawItem::Element {
                is_selected: other, ..
            },
        ] = &items[..]
        else {
            panic!("{items:?}");
        };
        assert_eq!(
            points[..],
            [Vec2::new(300.0, 100.0), Vec2::new(700.0, 100.0)]
        );
        assert!((reach - 9.8).abs() < 1e-3);
        assert_eq!((*uid, *scale, *lod), (first, 2.0, GraphViewLod::Full));
        assert_eq!(
            *area,
            Area::new(Vec2::new(100.0, 50.0), Vec2::new(200.0, 100.0))
        );
        assert_eq!((*is_hovered, *is_selected, *other), (true, false, true));
    }

    #[test]
    fn a_wire_has_the_colours_of_its_ports() {
        let mut graph = graph();
        let [_, _, wire] = pair(&mut graph);
        let mut view = view(&graph);
        let colors = |view: &GraphView| {
            let mut items = view.draw(&graph).into_iter();
            items.find_map(|item| match item {
                DrawItem::Line { colors, .. } => Some(colors),
                _ => None,
            })
        };
        let float = view.type_color(&TypeHandle::FLOAT);
        assert_eq!(colors(&view), Some([float; 2]));
        assert_eq!(float, view.type_color(&TypeHandle::FLOAT));
        assert_ne!(float, view.type_color(&TypeHandle::STRING));
        assert_eq!(float as u32 >> 24, 0xFF);
        view.type_colors.insert(TypeHandle::FLOAT, 7);
        assert_eq!(colors(&view), Some([7; 2]));
        view.select(&graph, [wire]);
        assert_eq!(colors(&view), Some([0xFF48_52FF_u32 as i32; 2]));
    }

    #[test]
    fn guides_and_the_box_are_on_top_of_everything() {
        let mut graph = graph();
        pair(&mut graph);
        node(&mut graph, "Add", 500.0, 200.0);
        let mut view = view(&graph);
        view.preferences.snap_to_elements = true;
        view.pointer_down(&graph, at(&view, 510.0, 210.0), 0, PLAIN);
        view.pointer_move(&graph, at(&view, 314.0, 300.0), PLAIN);
        assert_eq!(kinds(&view, &graph)[4..], ["line"; 3]);
        view.cancel();
        view.pointer_down(&graph, at(&view, 200.0, 300.0), 0, PLAIN);
        view.pointer_move(&graph, at(&view, 250.0, 350.0), PLAIN);
        assert_eq!(kinds(&view, &graph).last(), Some(&"rounded"));
    }
}

mod in_a_ui {
    use super::super::element::{GraphCanvas, breadcrumb};
    use super::*;
    use crate::gui::ui::elements::controls::Button;
    use crate::gui::ui::elements::{Bindable, Toolkit};
    use crate::gui::ui::style::properties::PropertyRegistry;
    use crate::gui::ui::widget::{ModularUI, UI, UIElement};
    use crate::math::Size;

    /// A canvas of 400 by 300, and the graph on it.
    fn canvas(game: Clipboard) -> (Rc<RefCell<GraphModel>>, UIElement, ModularUI, [Uuid; 3]) {
        let mut model = graph();
        let elements = pair(&mut model);
        let view = view(&model);
        let model = Rc::new(RefCell::new(model));
        let kit = Toolkit::new(&Rc::new(PropertyRegistry::with_builtins()), game);
        let source = Rc::clone(&model);
        let canvas = GraphCanvas::new(&kit, view, move |run| run(&mut source.borrow_mut()));
        let element = kit.element(canvas);
        element.layout().width(400.0).height(300.0);
        let ui = ModularUI::new(UI::new(element.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(400, 300));
        ui.tick();
        let own = element.widget::<GraphCanvas>().unwrap();
        own.with(|view, _| {
            assert_eq!(view.viewport.area.size(), Vec2::new(400.0, 300.0));
            view.viewport.set_scale(1.0);
            view.viewport.set_offset(Vec2::ZERO);
        });
        (model, element, ui, elements)
    }

    fn pull(ui: &ModularUI, from: (f32, f32), to: (f32, f32)) {
        let (from, to) = (Vec2::from(from), Vec2::from(to));
        ui.mouse_moved(from);
        ui.mouse_pressed(from, 0);
        ui.mouse_moved(to);
        ui.mouse_released(to, 0, Instant::now());
        ui.settle();
    }

    #[test]
    fn the_pointer_and_the_keys_reach_the_graph() {
        let game = Clipboard::default();
        let (graph, element, ui, [first, second, _]) = canvas(game.clone());
        let own = element.widget::<GraphCanvas>().unwrap();
        let heard: Rc<RefCell<Vec<Vec<Uuid>>>> = Rc::default();
        let listener = Rc::clone(&heard);
        let _heard = own.on_change(move |selection| listener.borrow_mut().push(selection.clone()));

        // Far out of the window and back in: the canvas still hears of it.
        pull(&ui, (10.0, 10.0), (-90.0, 60.0));
        assert_eq!(
            graph.borrow().position(first),
            Some(Vec2::new(-100.0, 50.0))
        );
        assert_eq!(heard.take(), [vec![first]]);
        assert!(element.is_focused());
        assert!(ui.dispatch_command("undo"));
        assert_eq!(graph.borrow().position(first), Some(Vec2::ZERO));
        assert!(
            !ui.dispatch_command("save"),
            "that is for whoever has the file"
        );

        ui.mouse_scrolled(Vec2::ZERO, Vec2::new(0.0, 100.0));
        assert_eq!(
            own.with(|view, _| view.viewport.scale()),
            Some(2.0),
            "of the node graph's own"
        );
        ui.mouse_scrolled(Vec2::ZERO, Vec2::new(0.0, -10.0));

        own.set_value(vec![second], false);
        assert!(heard.take().is_empty() && own.value() == [second]);
        ui.key_pressed(261, 0, Modifiers::default());
        assert!(graph.borrow().node(second).is_none());
        assert_eq!(heard.take(), [Vec::<Uuid>::new()]);
        assert!(ui.dispatch_command("select-all") && ui.dispatch_command("copy"));
        assert!(!game.clipboard().is_empty());
    }

    #[test]
    fn what_the_canvas_wants_is_told_when_it_is_free_again() {
        let (graph, element, ui, _) = canvas(Clipboard::default());
        let own = element.widget::<GraphCanvas>().unwrap();
        let asked: Rc<RefCell<Vec<Request>>> = Rc::default();
        let (listener, canvas) = (Rc::clone(&asked), element.downgrade());
        own.on_request(move |request| {
            listener.borrow_mut().push(request.clone());
            // Right in here, as a library would that has only one node to offer.
            let element = canvas.upgrade().unwrap();
            let own = element.widget::<GraphCanvas>().unwrap();
            if let Request::Library { position, .. } = request {
                let note = Command::CreateStickyNote(*position);
                own.with(|view, graph| view.dispatch(graph, note).unwrap())
                    .unwrap();
            }
        });
        pull(&ui, (100.0, 25.0), (150.0, 200.0));
        assert!(matches!(
            asked.take()[..],
            [Request::Library { end: Some(_), .. }]
        ));
        assert_eq!(graph.borrow().sticky_notes().count(), 1);

        own.with(|view, _| view.interceptor = Some(Rc::new(|_, _| false)));
        pull(&ui, (10.0, 10.0), (50.0, 10.0));
        assert_eq!(asked.take(), [Request::Refused(CommandError::Vetoed)]);
    }

    #[test]
    fn a_listener_that_comes_back_in_the_middle_is_turned_away() {
        let (graph, element, ui, _) = canvas(Clipboard::default());
        let own = element.widget::<GraphCanvas>().unwrap();
        let canvas = element.downgrade();
        let answers: Rc<RefCell<Vec<bool>>> = Rc::default();
        let slot = Rc::clone(&answers);
        own.with(|view, _| {
            view.listeners.push(Rc::new(move |_, _| {
                let element = canvas.upgrade().unwrap();
                let own = element.widget::<GraphCanvas>().unwrap();
                let is_let_in = own.with(|_, _| ()).is_some();
                let is_run = element.ui().unwrap().dispatch_command("undo");
                slot.borrow_mut().extend([is_let_in, is_run]);
            }));
        });
        pull(&ui, (10.0, 10.0), (50.0, 10.0));
        assert_eq!(answers.take(), [false, false]);
        assert_eq!(
            graph.borrow().nodes().next().unwrap().settings.position.x,
            40.0
        );
    }

    #[test]
    fn the_way_up_is_a_row_of_buttons() {
        let kit = Toolkit::new(&Rc::new(PropertyRegistry::with_builtins()), ());
        let jumped = Rc::new(Cell::new(None));
        let slot = Rc::clone(&jumped);
        let path = ["Root", "Inner", "Innermost"].map(String::from);
        let row = breadcrumb(&kit, &path, move |level| slot.set(Some(level)));
        let segments = row.children();
        let active: Vec<_> = segments.iter().map(UIElement::is_active).collect();
        assert_eq!(active, [true, true, false]);
        assert!(
            segments
                .iter()
                .all(|segment| segment.widget::<Button>().is_some())
        );
        for segment in &segments {
            segment.layout().width(50.0).height(20.0).flex_shrink(0.0);
        }
        row.layout().width(200.0).height(20.0);
        let ui = ModularUI::new(UI::new(row, Vec::new()), Instant::now());
        ui.init(Size::of(200, 20));
        let press = |segment: &UIElement| {
            let middle = segment.position() + segment.size() / 2.0;
            ui.mouse_moved(middle);
            ui.mouse_pressed(middle, 0);
            ui.mouse_released(middle, 0, Instant::now());
            jumped.take()
        };
        assert_eq!(press(&segments[1]), Some(1));
        assert_eq!(press(&segments[2]), None, "one is there already");
    }
}
