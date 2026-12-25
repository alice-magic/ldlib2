//! A small kind of graph to try the canvas on, for the tests of this package.

use std::rc::Rc;

use glam::Vec2;
use uuid::Uuid;

use super::scene::{Measures, NodeBox};
use crate::nodegraph::{
    Graph, GraphModel, Node, NodeType, PortBuilder, PortDefinitionContext, PortDirection, PortKey,
    PortModel, PortOrientation, SubPort, SubPortLens, TypeHandle, TypeHandles,
};

type Define = fn(&mut PortDefinitionContext<'_>);

struct Ports(Define);

impl Node for Ports {
    fn display_name(&self) -> String {
        "Ports".into()
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        (self.0)(context);
    }
}

pub struct TestGraph {
    types: TypeHandles,
    nodes: Vec<NodeType>,
    portals: bool,
}

/// How large every node is here, but for a context.
pub const NODE_SIZE: Vec2 = Vec2::new(100.0, 50.0);
/// How far down the first port of a node is, and each below the one before.
pub const PORT_TOP: f32 = 25.0;
pub const PORT_HEIGHT: f32 = 10.0;

fn add(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("a", TypeHandle::FLOAT);
    context.add_input_port("b", TypeHandle::FLOAT);
    context.add_output_port("out", TypeHandle::FLOAT);
}

fn text(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("in", TypeHandle::STRING);
    context.add_output_port("out", TypeHandle::STRING);
}

fn step(context: &mut PortDefinitionContext<'_>) {
    let down = |port: &mut PortBuilder| {
        port.with_orientation(PortOrientation::Vertical);
    };
    down(context.add_input_port("in", TypeHandle::EXECUTION_FLOW));
    down(context.add_output_port("then", TypeHandle::EXECUTION_FLOW));
}

/// Ports with parts. A colour is a number, and each part of it another.
fn place(context: &mut PortDefinitionContext<'_>) {
    context.add_input_port("pos", TypeHandle::COLOR);
    context.add_output_port("pos", TypeHandle::COLOR);
}

impl Default for TestGraph {
    fn default() -> Self {
        Self {
            types: TypeHandles::with_builtins(),
            nodes: vec![
                NodeType::new("Add", Ports(add)),
                NodeType::new("Text", Ports(text)),
                NodeType::new("Step", Ports(step)),
                NodeType::new("Place", Ports(place)),
                NodeType::context("Pass", Ports(|_| {})),
                NodeType::block("Blend", Ports(add), &["Pass"]),
            ],
            portals: true,
        }
    }
}

impl TestGraph {
    pub fn without_portals(self) -> Self {
        Self {
            portals: false,
            ..self
        }
    }

    pub fn model(self) -> GraphModel {
        GraphModel::new(Rc::new(self))
    }
}

impl Graph for TestGraph {
    fn name(&self) -> &str {
        "Test"
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }

    fn allow_portal_creation(&self) -> bool {
        self.portals
    }

    fn can_expand_port(&self, port: &PortModel) -> bool {
        port.data_type == TypeHandle::COLOR
    }

    fn define_sub_ports(&self, _port: &PortModel, _required: bool) -> Vec<SubPort> {
        let part = |id: &str| SubPort {
            id: id.into(),
            data_type: TypeHandle::FLOAT,
            lens: Some(SubPortLens::new(
                |whole| whole.clone(),
                |_, part| part.clone(),
            )),
        };
        vec![part("x"), part("y")]
    }
}

pub fn graph() -> GraphModel {
    TestGraph::default().model()
}

pub fn node(graph: &mut GraphModel, class: &str, x: f32, y: f32) -> Uuid {
    graph.create_node(class, Vec2::new(x, y)).unwrap()
}

pub fn input(node: Uuid, name: &str) -> PortKey {
    PortKey::input(node, name)
}

pub fn output(node: Uuid, name: &str) -> PortKey {
    PortKey::output(node, name)
}

/// Two `Add`s 300 apart, and a wire from the first to the second's `a`.
pub fn pair(graph: &mut GraphModel) -> [Uuid; 3] {
    let (first, second) = (node(graph, "Add", 0.0, 0.0), node(graph, "Add", 300.0, 0.0));
    let wire = graph.create_wire(&output(first, "out"), &input(second, "a"));
    [first, second, wire.unwrap()]
}

/// What the widgets would say: ports at the sides, from the top, and blocks in a row below the title.
pub fn measure(graph: &GraphModel) -> Measures {
    let mut measures = Measures::default();
    let mut add = |uid: Uuid, offset: Vec2, size: Vec2| {
        let title_height = 20.0;
        measures.set_node(
            uid,
            NodeBox {
                offset,
                size,
                title_height,
            },
        );
        let Some(node) = graph.node(uid) else {
            return;
        };
        for direction in [PortDirection::Input, PortDirection::Output] {
            for (row, port) in node.ports(direction).iter().enumerate() {
                let is_right = direction == PortDirection::Output;
                let x = if is_right { size.x } else { 0.0 };
                let at = Vec2::new(x, PORT_TOP + row as f32 * PORT_HEIGHT);
                measures.set_port(port.key.clone(), at);
            }
        }
    };
    for node in graph.nodes() {
        let blocks = node.kind.blocks();
        let height = 20.0 + blocks.len() as f32 * 60.0;
        let is_plain = blocks.is_empty();
        let size = if is_plain {
            NODE_SIZE
        } else {
            Vec2::new(120.0, height)
        };
        add(node.uid, Vec2::ZERO, size);
        for (row, block) in blocks.iter().enumerate() {
            add(*block, Vec2::new(10.0, 20.0 + row as f32 * 60.0), NODE_SIZE);
        }
    }
    measures
}
