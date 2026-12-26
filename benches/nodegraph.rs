//! `nodegraph` — making a graph, and following its wires.
//!
//! The model does not run a graph: what one means is for whoever makes it. The evaluator here is that of
//! `docs/nodegraph.md` without its guard against loops, so this measures the lookups that any evaluator makes.

mod harness;

use std::hint::black_box;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::nodegraph::{
    Graph, GraphModel, Node, NodeType, PortDefinitionContext, PortDirection, PortKey, TypeHandle, TypeHandles,
};
use serde_json::json;
use uuid::Uuid;

struct Add;

impl Node for Add {
    fn display_name(&self) -> String {
        "Add".into()
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        context.add_input_port("in1", TypeHandle::FLOAT);
        context.add_input_port("in2", TypeHandle::FLOAT);
        context.add_output_port("out", TypeHandle::FLOAT);
    }
}

struct MathGraph {
    types: TypeHandles,
    nodes: Vec<NodeType>,
}

impl Graph for MathGraph {
    fn name(&self) -> &str {
        "Math"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }
}

/// A tree of additions, every node with two below it but the last ones, whose ports have a 1 typed in. A tree
/// and not a chain, which would measure how deep the stack is.
fn build(kind: &Rc<MathGraph>, count: usize) -> (GraphModel, Uuid) {
    let mut graph = GraphModel::new(kind.clone());
    let mut nodes = Vec::with_capacity(count);
    for index in 0..count {
        let node = graph.create_node("Add", Vec2::ZERO).expect("the graph has it");
        nodes.push(node);
        if index > 0 {
            let input = PortKey::input(nodes[(index - 1) / 2], if index % 2 == 1 { "in1" } else { "in2" });
            graph.create_wire(&PortKey::output(node, "out"), &input).expect("both are floats");
        }
    }
    for node in &nodes[count / 2..] {
        for name in ["in1", "in2"] {
            assert!(graph.set_port_value(&PortKey::input(*node, name), &json!(1.0)));
        }
    }
    (graph, nodes[0])
}

fn output(graph: &GraphModel, node: Uuid) -> Option<f64> {
    let ports = graph.node(node)?.ports(PortDirection::Input).iter();
    ports.map(|port| input(graph, &port.key)).sum()
}

fn input(graph: &GraphModel, port: &PortKey) -> Option<f64> {
    match graph.connected_ports_through_portals(port).first() {
        Some(source) => output(graph, source.node),
        None => graph.port_value(port)?.as_f64(),
    }
}

fn main() {
    let kind = Rc::new(MathGraph {
        types: TypeHandles::with_builtins(),
        nodes: vec![NodeType::new("Add", Add)],
    });
    harness::header("nodegraph, per graph");
    for count in [15, 127, 1023] {
        let (graph, root) = build(&kind, count);
        // As many ones as there are ports without a wire.
        assert_eq!(output(&graph, root), Some((count + 1) as f64));
        harness::case(&format!("A graph of {count} nodes is evaluated"), 1, || output(black_box(&graph), root));
        harness::case(&format!("A graph of {count} nodes is built and wired"), 1, || build(&kind, count));
    }
}
