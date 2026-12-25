//! `GraphFuzzTest` — anything, in any order, saved and loaded after every step.
//!
//! `no_sequence_of_edits_breaks_the_graph`, in the graph's own tests, was made after it and does more kinds
//! of edits. What that does not do is load after every one and compare, and go back and forth like undo. The
//! numbers are Java's, 50 steps from 42 and 43, but its `Random` gives others, so a few more seeds follow. Java
//! also deletes a variable and leaves its nodes. Here they always go with it, see
//! [`GraphModel::delete_variables`].

use glam::Vec2;
use ldlib2::nodegraph::*;
use ldlib2::syncdata::PersistedSerializable;
use ldlib2::utils::Rng;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::nodes::*;

/// `ITERATIONS`.
const ITERATIONS: usize = 50;
/// `SEED`, and as many more as take no time.
const SEEDS: std::ops::Range<u64> = 42..74;

/// `NODE_TYPES`.
const CLASSES: [&str; 4] = [
    "test_add",
    "test_concat",
    "test_color_blend",
    "test_constant",
];
const TYPES: [TypeHandle; 4] = [
    TypeHandle::FLOAT,
    TypeHandle::INT,
    TypeHandle::BOOL,
    TypeHandle::STRING,
];
const KINDS: [VariableKind; 3] = [
    VariableKind::Local,
    VariableKind::Input,
    VariableKind::Output,
];

fn pick<T: Clone>(rng: &mut Rng, from: &[T]) -> Option<T> {
    (!from.is_empty()).then(|| from[rng.next_usize_below(from.len())].clone())
}

fn position(rng: &mut Rng) -> Vec2 {
    Vec2::new(rng.next_f32(), rng.next_f32()) * 1000.0
}

fn variables(graph: &GraphModel) -> Vec<Uuid> {
    graph.variables().map(|variable| variable.uid).collect()
}

fn create_node(graph: &mut GraphModel, rng: &mut Rng) {
    let at = position(rng);
    match rng.next_usize_below(CLASSES.len() + 2) {
        index if index < CLASSES.len() => {
            assert!(graph.create_node(CLASSES[index], at).is_some());
        }
        4 => {
            let value = json!(rng.next_f32() * 100.0);
            graph.create_constant_node(TypeHandle::FLOAT, value, at);
        }
        _ => {
            let infos = VariableCreationInfos::new("var", TypeHandle::FLOAT, VariableKind::Local);
            let variable = graph.create_variable(infos).unwrap();
            graph.create_variable_node(variable, at + Vec2::new(100.0, 0.0));
        }
    }
}

/// `createRandomWire`, and `wireVariableNode` when one end `must` be that of a variable. Not every two go
/// together.
fn create_wire(graph: &mut GraphModel, rng: &mut Rng, must: bool) {
    let nodes: Vec<_> = graph.nodes().collect();
    let ends = |direction, of_variables: bool| {
        let nodes = nodes.iter().filter(|node| {
            let is_one = matches!(node.kind, NodeKind::Variable { .. });
            !of_variables || is_one
        });
        let ports = nodes.flat_map(|node| node.ports(direction).iter());
        ports.map(|port| port.key.clone()).collect::<Vec<_>>()
    };
    let is_from = rng.next_i32_below(2) == 0;
    let from = pick(rng, &ends(PortDirection::Output, must && is_from));
    let to = pick(rng, &ends(PortDirection::Input, must && !is_from));
    if let (Some(from), Some(to)) = (from, to)
        && from.node != to.node
    {
        graph.create_wire(&to, &from);
    }
}

fn edit_variable(graph: &mut GraphModel, rng: &mut Rng) {
    let Some(variable) = pick(rng, &variables(graph)) else {
        return;
    };
    let flags = [
        ModifierFlags::None,
        ModifierFlags::Read,
        ModifierFlags::Write,
        ModifierFlags::ReadWrite,
    ];
    let modifiers = pick(rng, &flags).unwrap();
    let scope = pick(rng, &[VariableScope::Local, VariableScope::Exposed]).unwrap();
    let data_type = pick(rng, &TYPES).unwrap();
    let what = rng.next_i32_below(3);
    graph.edit_variable(variable, |variable| match what {
        0 => variable.modifiers = modifiers,
        1 => variable.scope = scope,
        _ => variable.data_type = data_type,
    });
}

/// `deleteRandomElements`, and the other three that delete.
fn delete(graph: &mut GraphModel, rng: &mut Rng, mut from: Vec<Uuid>, count: usize) {
    let mut chosen = Vec::new();
    while chosen.len() < count
        && let Some(uid) = pick(rng, &from)
    {
        from.retain(|other| *other != uid);
        chosen.push(uid);
    }
    graph.delete_elements(&chosen);
}

/// The eight operations.
fn operate(graph: &mut GraphModel, rng: &mut Rng, operation: i32) {
    match operation {
        0 => create_node(graph, rng),
        1 => create_wire(graph, rng, false),
        2 => {
            let nodes = graph.nodes().map(|node| node.uid).collect();
            delete(graph, rng, nodes, 1);
        }
        3 => {
            let wires = graph.wires().map(|wire| wire.uid).collect();
            delete(graph, rng, wires, 1);
        }
        4 => {
            let data_type = pick(rng, &TYPES).unwrap();
            let kind = pick(rng, &KINDS).unwrap();
            let name = format!("fuzzVar_{}", rng.next_i32_below(200));
            graph.create_variable(VariableCreationInfos::new(name, data_type, kind));
        }
        5 => {
            let variables = variables(graph);
            delete(graph, rng, variables, 1);
        }
        6 => edit_variable(graph, rng),
        7 => create_wire(graph, rng, true),
        _ => {
            if let Some(variable) = pick(rng, &variables(graph)) {
                let at = position(rng);
                graph.create_variable_node(variable, at);
            }
        }
    }
}

/// `validateGraph`, and that the two graphs have as much in them.
#[track_caller]
fn validate(graph: &GraphModel) {
    let loaded = reload(graph);
    let count = |graph: &GraphModel| {
        let variables = graph.variables().count();
        (graph.nodes().count(), graph.wires().count(), variables)
    };
    assert_eq!(count(graph), count(&loaded));
    for graph in [graph, &loaded] {
        for wire in graph.wires() {
            for port in [&wire.from, &wire.to] {
                assert!(graph.port(port).is_some(), "{wire:?} ends nowhere");
                assert!(graph.wires_for_port(port).contains(&wire.uid));
            }
        }
        for node in graph.nodes() {
            assert!(graph.element(node.uid).is_some());
            if let Some(variable) = node.kind.declaration() {
                assert!(graph.variable(variable).is_some(), "{node:?}");
            }
        }
        for variable in graph.variables() {
            assert!(graph.element(variable.uid).is_some());
        }
    }
    assert_eq!(loaded.to_value(), graph.to_value());
}

/// `graphFuzzCreateDeleteSerialize`.
#[test]
fn any_edits_in_any_order_are_saved_and_loaded() {
    for seed in SEEDS {
        let mut rng = Rng::from_seed(seed);
        let mut graph = graph();
        let mut snapshots: Vec<Value> = Vec::new();
        for _ in 0..ITERATIONS {
            match rng.next_i32_below(12) {
                0 | 1 => create_node(&mut graph, &mut rng),
                2 => snapshots.push(graph.to_value()),
                3 => {
                    if let Some(snapshot) = pick(&mut rng, &snapshots) {
                        graph.load_value(&snapshot);
                    }
                }
                operation => operate(&mut graph, &mut rng, operation - 3),
            }
            validate(&graph);
        }
    }
}

/// `graphFuzzUndoRedoIntegrity`.
#[test]
fn going_back_and_forth_leads_to_where_it_was() {
    for seed in SEEDS {
        let mut rng = Rng::from_seed(seed + 1);
        let mut graph = graph();
        for (operation, count) in [(0, 8), (4, 4), (1, 6), (8, 3)] {
            for _ in 0..count {
                operate(&mut graph, &mut rng, operation);
            }
        }
        let (mut undo, mut redo) = (Vec::new(), Vec::new());
        for _ in 0..ITERATIONS {
            match rng.next_i32_below(5) {
                0 => {
                    undo.push(graph.to_value());
                    redo.clear();
                    let operation = rng.next_i32_below(8);
                    operate(&mut graph, &mut rng, operation);
                }
                step @ 1..=3 => {
                    let (from, to) = match step {
                        3 => (&mut redo, &mut undo),
                        _ => (&mut undo, &mut redo),
                    };
                    if let Some(snapshot) = from.pop() {
                        to.push(graph.to_value());
                        graph.load_value(&snapshot);
                        assert_eq!(graph.to_value(), snapshot);
                    }
                }
                _ => {
                    let nodes = graph.nodes().map(|node| node.uid);
                    let wires = graph.wires().map(|wire| wire.uid);
                    let all = nodes.chain(wires).chain(variables(&graph)).collect();
                    let count = 1 + rng.next_usize_below(3);
                    delete(&mut graph, &mut rng, all, count);
                }
            }
            validate(&graph);
        }
    }
}
