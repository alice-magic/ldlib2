//! `GraphAnnotationRegistrationTest` and `GraphCommandPolicyTest` — what a graph has, and what it lets
//! happen.
//!
//! A `NodeAttribute` and a `GraphNodeRegistry` find the nodes of a graph by reflection. Here a graph lists
//! them, and what is left to test is that it goes by that list. `modID`, which leaves out a node when a mod
//! is missing, has no successor: whoever makes the list knows what is installed.
//!
//! `canExecuteCommand` and `onCommandExecuted` were methods of a graph, which the model passed on to it. They
//! are [`GraphView::interceptor`] and [`GraphView::listeners`] now, since the model does not know what a
//! command is, see `nodegraph`. Java only tests that they are passed on, with `null` for a command. Here a
//! command is really refused.

use std::cell::Cell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::gui::{
    Command, CommandError, Connection, GraphView, NewNode, NodeSource, Preferences,
};
use ldlib2::nodegraph::*;

use crate::nodes::*;

/// `nodeTypesAreRegistered` and `unboundNodeIsInOtherGraphRegistry`.
#[test]
fn a_graph_has_the_nodes_it_lists_and_no_others() {
    let (mut graph, mut other) = (graph(), TestGraph::other().model());
    for class in [
        "test_add",
        "test_constant",
        "test_concat",
        "test_color_blend",
    ] {
        assert!(graph.create_node(class, Vec2::ZERO).is_some(), "{class}");
        assert!(other.create_node(class, Vec2::ZERO).is_none(), "{class}");
    }
    let unbound = "unbound_test_node";
    assert!(graph.create_node(unbound, Vec2::ZERO).is_none());
    assert!(other.create_node(unbound, Vec2::ZERO).is_some());
    assert_eq!((graph.nodes().count(), other.nodes().count()), (4, 1));
}

/// `portOrientationFollowsBuilder`.
#[test]
fn a_port_is_turned_the_way_its_definition_says() {
    let mut graph = graph();
    let vertical = node(&mut graph, "test_vertical", 0.0, 0.0);
    for (key, orientation) in [
        (PortKey::input(vertical, "v_in1"), PortOrientation::Vertical),
        (
            PortKey::input(vertical, "h_in"),
            PortOrientation::Horizontal,
        ),
        (
            PortKey::output(vertical, "v_out1"),
            PortOrientation::Vertical,
        ),
        (
            PortKey::output(vertical, "h_out"),
            PortOrientation::Horizontal,
        ),
    ] {
        assert_eq!(
            graph.port(&key).unwrap().orientation,
            orientation,
            "{key:?}"
        );
    }
}

fn add() -> Command {
    Command::CreateNodes(vec![NewNode {
        source: NodeSource::Class("test_add".into()),
        position: Vec2::ZERO,
        connection: Connection::None,
    }])
}

/// `canExecuteCommandDelegatesToGraph` and `onCommandExecutedDelegatesToGraph`.
#[test]
fn a_command_is_asked_for_before_and_told_of_after() {
    let mut graph = graph();
    let mut view = GraphView::new(&graph, Preferences::default());
    let (allows, executed) = (Rc::new(Cell::new(true)), Rc::new(Cell::new(0)));
    let (asked, told) = (Rc::clone(&allows), Rc::clone(&executed));
    view.interceptor = Some(Rc::new(move |_, _| asked.get()));
    view.listeners
        .push(Rc::new(move |_, _| told.set(told.get() + 1)));

    view.dispatch(&mut graph, add()).unwrap();
    view.dispatch(&mut graph, add()).unwrap();
    assert_eq!((executed.get(), graph.nodes().count()), (2, 2));
    allows.set(false);
    let refused = view.dispatch(&mut graph, add());
    assert!(matches!(refused, Err(CommandError::Vetoed)));
    assert_eq!((executed.get(), graph.nodes().count()), (2, 2));
}

/// `defaultsArePermissive`.
#[test]
fn a_command_is_done_when_nobody_minds() {
    let mut graph = graph();
    let mut view = GraphView::new(&graph, Preferences::default());
    view.dispatch(&mut graph, add()).unwrap();
    assert_eq!(graph.nodes().count(), 1);
}
