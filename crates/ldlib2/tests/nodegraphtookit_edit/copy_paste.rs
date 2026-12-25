//! `GraphCopyPasteTest` — a selection goes into the clipboard, and into this graph or another.

use std::collections::HashSet;

use glam::Vec2;
use ldlib2::nodegraph::*;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::nodes::*;

fn paste(graph: &mut GraphModel, copied: &Value, offset: Vec2) -> PasteResult {
    graph.paste_elements(copied, offset, &|_| true)
}

/// How many wires run between these nodes.
fn wires_among(graph: &GraphModel, nodes: &[Uuid]) -> usize {
    let is_inside =
        |wire: &&WireModel| nodes.contains(&wire.from.node) && nodes.contains(&wire.to.node);
    graph.wires().filter(is_inside).count()
}

/// `createVariable`, with an initial value.
#[track_caller]
fn variable(graph: &mut GraphModel, name: &str, data_type: TypeHandle, value: Value) -> Uuid {
    let types = graph.graph().types();
    let initialization = Constant::new(data_type.clone(), types).with_default(value);
    let infos = VariableCreationInfos {
        initialization: Some(initialization),
        ..VariableCreationInfos::new(name, data_type, VariableKind::Local)
    };
    graph.create_variable(infos).unwrap()
}

/// A variable, and what a node that stands for it is when it is copied.
#[track_caller]
fn copied_variable(name: &str, data_type: TypeHandle, value: Value) -> Value {
    let mut source = graph();
    let variable = variable(&mut source, name, data_type, value);
    let node = source.create_variable_node(variable, Vec2::ZERO).unwrap();
    source.copy_elements(&[node])
}

/// The variable that the only node of a paste stands for.
#[track_caller]
fn pasted_variable<'a>(
    graph: &'a GraphModel,
    pasted: &PasteResult,
) -> &'a VariableDeclarationModel {
    let [node] = pasted.elements[..] else {
        panic!("{pasted:?}");
    };
    let declaration = graph.node(node).unwrap().kind.declaration();
    graph.variable(declaration.unwrap()).unwrap()
}

/// `copyPasteBasicNodes`.
#[test]
fn two_nodes_are_pasted_with_the_wire_between_them() {
    let mut graph = graph();
    let first = node(&mut graph, "test_add", 100.0, 100.0);
    let second = node(&mut graph, "test_add", 300.0, 100.0);
    wire(&mut graph, first, second, "in1");
    let copied = graph.copy_elements(&[first, second]);
    let pasted = paste(&mut graph, &copied, Vec2::new(50.0, 50.0)).elements;

    assert_eq!(pasted.len(), 2);
    assert_eq!((graph.nodes().count(), graph.wires().count()), (4, 2));
    assert!(!pasted.contains(&first) && !pasted.contains(&second));
    assert_eq!(wires_among(&graph, &pasted), 1);
}

/// `copyPastePartialSelection` — of three in a row, the two at the ends are not connected.
#[test]
fn a_wire_to_a_node_that_was_not_copied_is_not_pasted() {
    let mut graph = graph();
    let nodes = [0.0, 200.0, 400.0].map(|x| node(&mut graph, "test_add", x, 0.0));
    wire(&mut graph, nodes[0], nodes[1], "in1");
    wire(&mut graph, nodes[1], nodes[2], "in1");
    let copied = graph.copy_elements(&[nodes[0], nodes[2]]);
    let pasted = paste(&mut graph, &copied, Vec2::new(0.0, 200.0));
    assert_eq!(pasted.elements.len(), 2);
    assert_eq!(graph.wires().count(), 2);
}

/// `copyPasteWithVariable`.
#[test]
fn a_variable_is_the_same_in_its_own_graph() {
    let mut graph = graph();
    let variable = variable(&mut graph, "testVar", TypeHandle::FLOAT, json!(7.5));
    let position = Vec2::new(50.0, 200.0);
    let node = graph.create_variable_node(variable, position).unwrap();
    let copied = graph.copy_elements(&[node]);
    let pasted = paste(&mut graph, &copied, Vec2::new(100.0, 0.0));
    assert_eq!(graph.variables().count(), 1);
    assert_eq!(pasted_variable(&graph, &pasted).uid, variable);
}

/// `copyPastePositionOffset`.
#[test]
fn what_is_pasted_is_moved_by_the_offset() {
    let mut graph = graph();
    let original = node(&mut graph, "test_add", 100.0, 200.0);
    let copied = graph.copy_elements(&[original]);
    let pasted = paste(&mut graph, &copied, Vec2::new(50.0, -30.0)).elements;
    assert_eq!(pasted.len(), 1);
    assert_eq!(graph.position(pasted[0]), Some(Vec2::new(150.0, 170.0)));
}

/// `duplicatePreservesConnections`.
#[test]
fn a_triangle_is_pasted_as_a_triangle() {
    let mut graph = graph();
    let [a, b, c] = [0.0, 200.0, 400.0].map(|x| node(&mut graph, "test_add", x, 0.0));
    wire(&mut graph, a, b, "in1");
    wire(&mut graph, a, c, "in1");
    wire(&mut graph, b, c, "in2");
    let copied = graph.copy_elements(&[a, b, c]);
    let pasted = paste(&mut graph, &copied, Vec2::new(0.0, 300.0)).elements;
    assert_eq!((pasted.len(), graph.wires().count()), (3, 6));
    assert_eq!(wires_among(&graph, &pasted), 3);
}

/// `crossGraphPasteSameType`.
#[test]
fn a_graph_takes_what_was_copied_from_another_of_its_kind() {
    let mut source = graph();
    let first = node(&mut source, "test_add", 0.0, 0.0);
    let second = node(&mut source, "test_add", 200.0, 0.0);
    wire(&mut source, first, second, "in1");
    let copied = source.copy_elements(&[first, second]);

    let mut target = graph();
    assert!(target.can_paste(&copied));
    let pasted = paste(&mut target, &copied, Vec2::ZERO);
    assert_eq!((pasted.elements.len(), pasted.skipped.len()), (2, 0));
    assert_eq!(target.wires().count(), 1);
}

/// `crossGraphPasteSkipsUnsupportedNodes`.
#[test]
fn a_node_the_graph_does_not_have_is_skipped() {
    let mut source = graph();
    let add = node(&mut source, "test_add", 0.0, 0.0);
    let note = source.create_sticky_note(Vec2::new(0.0, 200.0));

    let mut target = TestGraph::other().model();
    assert!(!target.can_paste(&source.copy_elements(&[add])));
    let copied = source.copy_elements(&[add, note]);
    let pasted = paste(&mut target, &copied, Vec2::ZERO);
    assert_eq!((pasted.elements.len(), pasted.skipped.len()), (1, 1));
    assert_eq!(
        (target.nodes().count(), target.sticky_notes().count()),
        (0, 1)
    );
}

/// `crossGraphPasteMapsVariables`.
#[test]
fn a_variable_of_another_graph_is_one_like_it_or_a_new_one() {
    let copied = copied_variable("speed", TypeHandle::FLOAT, json!(1.0));

    // The same name and type is the same variable.
    let mut matching = graph();
    let existing = variable(&mut matching, "speed", TypeHandle::FLOAT, json!(0.0));
    let pasted = paste(&mut matching, &copied, Vec2::ZERO);
    assert_eq!(matching.variables().count(), 1);
    assert_eq!(pasted_variable(&matching, &pasted).uid, existing);

    // The same name and another type is not. The new one is called something else, and is on the blackboard.
    let mut clashing = graph();
    variable(&mut clashing, "speed", TypeHandle::INT, json!(0));
    let pasted = paste(&mut clashing, &copied, Vec2::ZERO);
    let created = pasted_variable(&clashing, &pasted);
    assert_ne!(created.name, "speed");
    assert!(clashing.parent_group(created.uid).is_some());
    assert_eq!(clashing.variables().count(), 2);
    // Another paste finds that one.
    paste(&mut clashing, &copied, Vec2::ZERO);
    assert_eq!(clashing.variables().count(), 2);
}

/// `crossGraphPasteSkipsUnsupportedVariableTypes` — the other graph has integers, and no strings.
#[test]
fn a_variable_of_a_type_the_graph_does_not_have_is_skipped() {
    let mut source = graph();
    let label = variable(&mut source, "label", TypeHandle::STRING, json!(""));
    let count = variable(&mut source, "count", TypeHandle::INT, json!(0));
    let nodes = [label, count].map(|v| source.create_variable_node(v, Vec2::ZERO).unwrap());
    let mut target = TestGraph::other().model();
    let pasted = paste(&mut target, &source.copy_elements(&nodes), Vec2::ZERO);
    assert_eq!(pasted.elements.len(), 1);
    assert_eq!(target.variables().count(), 1);
    assert_eq!(pasted.skipped, ["label"]);
}

/// `crossGraphPasteNamesFollowRenames`.
#[test]
fn names_are_taken_by_who_has_them_now() {
    let copied = copied_variable("speed", TypeHandle::FLOAT, json!(1.0));

    let mut renamed_to = graph();
    let count = variable(&mut renamed_to, "count", TypeHandle::INT, json!(0));
    assert!(renamed_to.rename(count, "speed"));
    let pasted = paste(&mut renamed_to, &copied, Vec2::ZERO);
    pasted_variable(&renamed_to, &pasted);
    let names: Vec<_> = renamed_to.variables().map(|v| &v.name).collect();
    assert_eq!(names.iter().filter(|name| **name == "speed").count(), 1);
    assert_eq!(names.iter().collect::<HashSet<_>>().len(), 2);

    let mut renamed_from = graph();
    let speed = variable(&mut renamed_from, "speed", TypeHandle::INT, json!(0));
    assert!(renamed_from.rename(speed, "count"));
    let pasted = paste(&mut renamed_from, &copied, Vec2::ZERO);
    assert_eq!(pasted_variable(&renamed_from, &pasted).name, "speed");
}

/// `pasteForeignLocalSubgraphKeepsItsType`.
#[test]
fn a_subgraph_of_another_kind_stays_of_that_kind_or_is_skipped() {
    let mut source = graph();
    let inner = source.create_local_subgraph(Some("AnnotatedOtherGraph"));
    let inner = source.add_local_subgraph(inner.unwrap());
    let target = SubgraphTarget::Local(inner);
    let shown = source.create_subgraph_node(target, "sub", Vec2::ZERO);
    let copied = source.copy_elements(&[shown.unwrap()]);

    let mut accepting = graph();
    let pasted = paste(&mut accepting, &copied, Vec2::ZERO).elements;
    assert_eq!(pasted.len(), 1);
    let NodeKind::Subgraph { target, .. } = &accepting.node(pasted[0]).unwrap().kind else {
        panic!("not a subgraph");
    };
    let kind = accepting.with_subgraph(target, |inner| inner.graph().name().to_string());
    assert_eq!(kind.as_deref(), Some("AnnotatedOtherGraph"));

    let mut refusing = TestGraph::mod_filtered().model();
    let pasted = paste(&mut refusing, &copied, Vec2::ZERO);
    assert_eq!((pasted.elements.len(), pasted.skipped.len()), (0, 1));
    assert!(refusing.local_subgraphs().is_empty());
}
