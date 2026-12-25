//! A small kind of graph to try the canvas on, for the tests of this package.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

use glam::Vec2;
use uuid::Uuid;

use super::canvas::GraphView;
use super::draw::DrawItem;
use super::element::GraphCanvas;
use super::preferences::Preferences;
use super::scene::{Measures, NodeBox};
use super::wire::WireRouteStyle;
use crate::gui::ui::elements::{Game, Toolkit};
use crate::gui::ui::style::properties::PropertyRegistry;
use crate::gui::ui::widget::{Modifiers, ModularUI, Plain, UI, UIElement};
use crate::math::Size;
use crate::nodegraph::{
    Graph, GraphModel, Node, NodeType, OptionDefinitionContext, PortBuilder, PortDefinitionContext,
    PortDirection, PortKey, PortModel, PortOrientation, SubPort, SubPortLens, TypeHandle,
    TypeHandles,
};
use crate::utils::xml::TextStyle;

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
    /// The same, with these as well.
    pub fn and(self, more: impl IntoIterator<Item = NodeType>) -> Self {
        Self {
            nodes: self.nodes.into_iter().chain(more).collect(),
            ..self
        }
    }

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

/// A game whose letters are six wide and nine high.
struct Letters;

impl Game for Letters {
    fn text_width(&self, text: &str, _style: &TextStyle) -> f32 {
        text.chars().count() as f32 * 6.0
    }
}

pub fn kit() -> Toolkit {
    Toolkit::new(&Rc::new(PropertyRegistry::with_builtins()), Letters)
}

/// What is written there, in the order it is drawn.
pub fn texts(items: &[DrawItem]) -> Vec<&str> {
    let texts = items.iter().filter_map(|item| match item {
        DrawItem::Text { text, .. } => Some(text.as_str()),
        _ => None,
    });
    texts.collect()
}

/// A node with options, a preview and a folder: `flag` is on it and in the inspector, `speed` in the
/// inspector alone, and `note` on the node alone. There is a port `more` while `flag` is on.
pub struct Rich;

impl Node for Rich {
    fn display_name(&self) -> String {
        "Rich".into()
    }

    fn group(&self) -> &str {
        " math //vector/"
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        context.add_option("flag", TypeHandle::BOOL);
        context
            .add_option("speed", TypeHandle::FLOAT)
            .show_in_inspector_only();
        context
            .add_option("note", TypeHandle::STRING)
            .show_in_node_only();
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        context.add_input_port("in", TypeHandle::FLOAT);
        if context.option("flag") == Some(&true.into()) {
            context.add_input_port("more", TypeHandle::STRING);
        }
    }

    fn has_preview(&self) -> bool {
        true
    }
}

/// A node without anything, called nothing.
pub struct Bare;

impl Node for Bare {
    fn display_name(&self) -> String {
        String::new()
    }
}

/// The graph of [`graph`], with `Rich` and `Bare`.
pub fn rich_graph() -> GraphModel {
    let more = [NodeType::new("Rich", Rich), NodeType::new("Bare", Bare)];
    TestGraph::default().and(more).model()
}

/// A view of 1000 by 600 in the corner of the screen, that does not snap and has straight wires.
pub fn plain_view(graph: &GraphModel) -> GraphView {
    let preferences = Preferences {
        snap_to_grid: false,
        snap_to_elements: false,
        wire_style: WireRouteStyle::Straight,
        ..Preferences::default()
    };
    let mut view = GraphView::new(graph, preferences);
    view.viewport.area = super::area::Area::new(Vec2::ZERO, Vec2::new(1000.0, 600.0));
    view
}

/// A canvas of 600 by 400 that has its own nodes, in the corner of a screen of 900 by 400.
pub struct Desk {
    pub kit: Toolkit,
    pub canvas: UIElement,
    pub root: UIElement,
    pub ui: ModularUI,
}

impl Desk {
    pub fn new(graph: GraphModel) -> Self {
        let kit = kit();
        let view = plain_view(&graph);
        let source = RefCell::new(graph);
        let canvas = GraphCanvas::new(&kit, view, move |run| run(&mut source.borrow_mut()));
        let canvas = kit.element(canvas.with_nodes());
        canvas.layout().width(600.0).height(400.0);
        let root = kit.element(Plain);
        root.layout().width(900.0).height(400.0);
        root.add_child(&canvas);
        let ui = ModularUI::new(UI::new(root.clone(), Vec::new()), Instant::now());
        ui.init(Size::of(900, 400));
        ui.tick();
        let desk = Self {
            kit,
            canvas,
            root,
            ui,
        };
        desk.with(|view, _| {
            view.viewport.set_scale(1.0);
            view.viewport.set_offset(Vec2::ZERO);
        });
        desk
    }

    #[track_caller]
    pub fn with<R>(&self, run: impl FnOnce(&mut GraphView, &mut GraphModel) -> R) -> R {
        let canvas = self.canvas.widget::<GraphCanvas>().unwrap();
        canvas.with(run).unwrap()
    }

    /// Lets some time go by.
    pub fn tick(&self) {
        for _ in 0..2 {
            self.ui.tick();
            self.ui.settle();
        }
    }

    pub fn click(&self, at: Vec2) {
        self.drag(at, at);
    }

    pub fn drag(&self, from: Vec2, to: Vec2) {
        self.ui.mouse_moved(from);
        self.ui.mouse_pressed(from, 0);
        self.ui.mouse_moved(from.midpoint(to));
        self.ui.mouse_moved(to);
        self.ui.mouse_released(to, 0, Instant::now());
        self.tick();
    }

    pub fn key(&self, key: i32) {
        self.ui.key_pressed(key, 0, Modifiers::default());
        self.tick();
    }

    pub fn write(&self, text: &str) {
        text.chars().for_each(|c| {
            self.ui.char_typed(c);
        });
        self.tick();
    }
}

/// The middle of an element.
pub fn middle(element: &UIElement) -> Vec2 {
    element.position() + element.size() / 2.0
}
