//! The graphs and nodes of the suites: `TestGraph`, `AnnotatedOtherGraph`, `ModFilteredTestGraph`,
//! `NarrowingTestGraph` and `RecommendationOrderGraph`, and what is in them.
//!
//! A class name in Java is what a save calls a node. Here a node is called what its `@NodeAttribute` said,
//! for that is what the tests look it up by.

use std::cell::Cell;
use std::rc::Rc;

use glam::Vec2;
use ldlib2::configurator::core::{ConfigSelector, Configurable};
use ldlib2::nodegraph::*;
use ldlib2::syncdata::{PersistedSerializable, TypeDesc};
use serde_json::{Value, json};
use uuid::Uuid;

/// `NarrowingPortTestNode.NUMBER` — any number. It is saved as `{"n": 1.5}`.
pub const NUMBER: TypeHandle = TypeHandle::of("ldlib2_test:number");
/// `RetypedPortTestNode.TAGGED` — a string by another name.
pub const TAGGED: TypeHandle = TypeHandle::of("ldlib2_test:tagged");
/// `Vector3f`.
pub const VECTOR3: TypeHandle = TypeHandle::of("Vector3f");

/// `TypeCodecTestNode.OWN_CODEC` — a string, saved as `{"own": "…"}`.
pub fn own_codec() -> ValueCodec {
    ValueCodec::new(
        |value| value.is_string().then(|| json!({ "own": value })),
        |saved| saved.get("own").filter(|own| own.is_string()).cloned(),
    )
}

fn up_to_three(value: &Value) -> Option<Value> {
    let text = value.as_str()?;
    (text.len() <= 3).then(|| value.clone())
}

type Options = fn(&mut OptionDefinitionContext);
type Ports = fn(&mut PortDefinitionContext<'_>);

/// Any node of the suites, which differ in no more than this.
#[derive(Clone)]
pub struct Plain {
    pub title: &'static str,
    pub group: &'static str,
    pub options: Options,
    pub ports: Ports,
    /// `hasNodePreview`, and whether it starts out open.
    pub preview: Option<bool>,
    pub width: f32,
}

impl Plain {
    fn new(title: &'static str, ports: Ports) -> Self {
        Self {
            title,
            group: "test",
            options: |_| {},
            ports,
            preview: None,
            width: 0.0,
        }
    }

    fn with_options(self, options: Options) -> Self {
        Self { options, ..self }
    }
}

impl Node for Plain {
    fn display_name(&self) -> String {
        self.title.into()
    }

    fn group(&self) -> &str {
        self.group
    }

    fn node_width(&self) -> f32 {
        self.width
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        (self.options)(context);
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        (self.ports)(context);
    }

    fn has_preview(&self) -> bool {
        self.preview.is_some()
    }

    fn is_preview_expanded_by_default(&self) -> bool {
        self.preview.unwrap_or(true)
    }
}

fn is_on(context: &PortDefinitionContext<'_>, option: &str) -> bool {
    context.option(option) == Some(&json!(true))
}

fn inputs(context: &mut PortDefinitionContext<'_>, data_type: TypeHandle) {
    let count = context.option("inputs").and_then(Value::as_i64);
    for index in 1..=count.unwrap_or_default() {
        context.add_input_port(&format!("in{index}"), data_type.clone());
    }
    context.add_output_port("out", TypeHandle::FLOAT);
}

/// `TestAddNode`, and most of what is under `TestBlockA`: as many inputs as its option says, two at first.
fn add() -> Plain {
    Plain::new("Add", |context| inputs(context, TypeHandle::FLOAT)).with_options(|context| {
        let count = context.add_option("inputs", TypeHandle::INT);
        count.with_default_value(2);
    })
}

/// `TestPreviewNode`, and `TestCollapsedPreviewNode` when it is not `open`.
fn preview(title: &'static str, open: bool) -> Plain {
    let ports: Ports = |context| {
        let input = context.add_input_port("in", TypeHandle::FLOAT);
        input.with_default_value(0.0);
        context.add_output_port("out", TypeHandle::FLOAT);
    };
    Plain {
        preview: Some(open),
        width: 100.0,
        ..Plain::new(title, ports)
    }
}

/// `TestVerticalNode`.
fn vertical(context: &mut PortDefinitionContext<'_>) {
    for name in ["v_in1", "v_in2"] {
        let port = context.add_input_port(name, TypeHandle::FLOAT);
        port.with_orientation(PortOrientation::Vertical);
    }
    for name in ["v_out1", "v_out2"] {
        let port = context.add_output_port(name, TypeHandle::FLOAT);
        port.with_orientation(PortOrientation::Vertical);
    }
    context.add_input_port("h_in", TypeHandle::FLOAT);
    context.add_output_port("h_out", TypeHandle::FLOAT);
}

/// `RetypedPortTestNode` — an option that gives all its ports another type, of the same values.
fn retyped() -> Plain {
    let ports: Ports = |context| {
        let is_tagged = is_on(context, "tagged");
        let data_type = if is_tagged {
            TAGGED
        } else {
            TypeHandle::STRING
        };
        let coded = context.add_input_port("coded", data_type.clone());
        coded.with_default_value("d").with_codec(own_codec());
        let not_saved = context.add_input_port("not_saved", data_type.clone());
        not_saved.without_serialization();
        let gains_codec = context.add_input_port("gains_codec", data_type);
        gains_codec.with_default_value("g");
        if is_tagged {
            gains_codec.with_codec(own_codec());
        }
    };
    Plain::new("Retyped Port", ports).with_options(|context| {
        context.add_option("tagged", TypeHandle::BOOL);
    })
}

/// `OptionSettingsTestNode` — options that change everything about a port but its type.
fn option_settings() -> Plain {
    let ports: Ports = |context| {
        let switches = ["coded", "not_saved", "defaulted", "limited", "read_limited"];
        let [coded, not_saved, defaulted, limited, read_limited] =
            switches.map(|option| is_on(context, option));
        let port = context.add_input_port("p", TypeHandle::STRING);
        if coded {
            port.with_codec(own_codec());
        }
        if not_saved {
            port.without_serialization();
        }
        if defaulted {
            port.with_default_value("dflt");
        }
        if limited {
            port.with_codec(ValueCodec::new(up_to_three, up_to_three));
        }
        if read_limited {
            port.with_codec(ValueCodec::new(|value| Some(value.clone()), up_to_three));
        }
    };
    Plain::new("Option Settings", ports).with_options(|context| {
        for option in ["coded", "not_saved", "defaulted", "limited", "read_limited"] {
            context.add_option(option, TypeHandle::BOOL);
        }
    })
}

/// `NarrowingPortTestNode` — its option makes a port of any number one of floats. What
/// `narrows_amount` says does that to the option `amount`, as if the node's code had changed.
#[derive(Default)]
pub struct Narrowing {
    pub narrows_amount: Cell<bool>,
    /// How often it was asked for its ports.
    pub definitions: Cell<usize>,
}

/// Of the graph's own, which the test has another hand on.
struct Shared(Rc<Narrowing>);

impl Node for Shared {
    fn display_name(&self) -> String {
        "Narrowing Port".into()
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        context.add_option("narrow", TypeHandle::BOOL);
        let is_narrow = self.0.narrows_amount.get();
        let amount = if is_narrow { TypeHandle::FLOAT } else { NUMBER };
        context.add_option("amount", amount).with_default_value(2.0);
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        self.0.definitions.set(self.0.definitions.get() + 1);
        let is_narrow = is_on(context, "narrow");
        let data_type = if is_narrow { TypeHandle::FLOAT } else { NUMBER };
        context
            .add_input_port("n", data_type)
            .with_default_value(2.0);
    }
}

fn types() -> TypeHandles {
    let mut types = TypeHandles::with_builtins();
    let zero = json!([0.0, 0.0, 0.0]);
    let named =
        |name, friendly: &str, default| TypeInfo::new(TypeDesc::Named(name), friendly, default);
    let number = TypeInfo {
        codec: Some(ValueCodec::new(
            |value| value.is_number().then(|| json!({ "n": value })),
            |saved| saved.get("n").filter(|n| n.is_number()).cloned(),
        )),
        ..named("Number", "number", json!(0.0))
    };
    assert!(types.register(NUMBER, number));
    assert!(types.register(TAGGED, named("String", "tagged", json!(""))));
    assert!(types.register(VECTOR3, named("Vec3", "Vector3f", zero)));
    let numbers = ["Int", "Long", "Float", "Double"].map(TypeDesc::Named);
    types.set_subtypes(move |target, source| {
        *target == TypeDesc::Named("Number") && numbers.contains(source)
    });
    types
}

/// Any graph of the suites.
pub struct TestGraph {
    pub name: &'static str,
    pub types: TypeHandles,
    pub nodes: Vec<NodeType>,
    /// `acceptsSubgraphGraph`.
    pub accepts: Vec<Rc<dyn Graph>>,
    /// `NarrowingTestGraph` — `adaptConstantValue` hands any number on.
    pub adapts_numbers: bool,
    /// `getSupportTypes`.
    pub support_types: Option<Vec<TypeHandle>>,
}

impl TestGraph {
    /// `TestGraph`, less the nodes that need Minecraft.
    pub fn new() -> Self {
        let context = "test_context";
        let plain = [
            ("test_add", add()),
            (
                "test_constant",
                Plain::new("Constant", |context| {
                    context.add_output_port("out", TypeHandle::FLOAT);
                })
                .with_options(|context| {
                    context.add_option("value", TypeHandle::FLOAT);
                }),
            ),
            (
                "test_concat",
                Plain::new("Concat", |context| {
                    context.add_input_port("a", TypeHandle::STRING);
                    context.add_input_port("b", TypeHandle::STRING);
                    context.add_output_port("out", TypeHandle::STRING);
                }),
            ),
            (
                "test_color_blend",
                Plain::new("Color Blend", |context| {
                    context.add_input_port("a", TypeHandle::COLOR);
                    context.add_input_port("b", TypeHandle::HDR_COLOR);
                    context.add_output_port("out", TypeHandle::COLOR);
                }),
            ),
            ("test_vertical", Plain::new("Vertical Ports", vertical)),
            ("test_preview", preview("Preview", true)),
            ("test_collapsed_preview", preview("CollapsedPreview", false)),
            (
                "test_description",
                Plain::new("Description Test", |context| {
                    for name in ["alpha", "beta", "gamma"] {
                        context.add_input_port(name, TypeHandle::FLOAT);
                    }
                    context.add_output_port("out", TypeHandle::FLOAT);
                }),
            ),
            (
                "ev_accessor_float",
                Plain::new("Float", |context| {
                    context.add_output_port("out", TypeHandle::FLOAT);
                }),
            ),
            (
                "option_test_node",
                Plain::new("Option Test", |_| {}).with_options(|context| {
                    let directions = ["down", "up", "north", "south", "west", "east"];
                    let one_of = ConfigSelector {
                        candidates: directions.map(Value::from).to_vec(),
                        ..ConfigSelector::default()
                    };
                    let direction = context.add_option("enum", TypeHandle::STRING);
                    direction.with_default_value("west");
                    direction.with_configurable(Configurable {
                        selector: Some(one_of),
                        ..Configurable::default()
                    });
                    let color = context.add_option("color", TypeHandle::COLOR);
                    color.with_tooltips(&["First tooltip line", "Second tooltip line"]);
                    context
                        .add_option("inspector_only", TypeHandle::STRING)
                        .with_default_value("only in the inspector")
                        .show_in_inspector_only();
                    context
                        .add_option("node_only", TypeHandle::STRING)
                        .with_default_value("only in the node")
                        .show_in_node_only();
                }),
            ),
            (
                "toggle_port_test",
                Plain::new("Toggle Port", |context| {
                    if is_on(context, "with_vector") {
                        let vector = context.add_input_port("vector", VECTOR3);
                        vector.with_default_value(json!([1.0, 2.0, 3.0]));
                    }
                })
                .with_options(|context| {
                    let option = context.add_option("with_vector", TypeHandle::BOOL);
                    option.with_default_value(true);
                }),
            ),
            ("retyped_port_test", retyped()),
            ("option_settings_test", option_settings()),
        ];
        let mut nodes: Vec<_> = plain
            .into_iter()
            .map(|(name, node)| NodeType::new(name, node))
            .collect();
        let block_a = Plain::new("BlockA", |context| inputs(context, TypeHandle::STRING));
        let block_a = block_a.with_options(add().options);
        let block_b = Plain::new("BlockB", |context| {
            context.add_input_port("inA", TypeHandle::FLOAT);
            context.add_input_port("inB", TypeHandle::FLOAT);
            context.add_output_port("out", TypeHandle::FLOAT);
        });
        let unrelated = Plain::new("UnrelatedBlock", |context| {
            context.add_input_port("in", TypeHandle::FLOAT);
        });
        let holder = Plain::new("TestContext", |context| {
            context.add_output_port("out", TypeHandle::FLOAT);
        });
        nodes.extend([
            NodeType::context(context, holder),
            NodeType::block("test_block_a", block_a, &[context]),
            NodeType::block("test_block_b", block_b, &[context]),
            NodeType::block("test_unrelated_block", unrelated, &[]),
            NodeType::new("narrowing_port_test", Shared(Rc::default())),
        ]);
        Self {
            name: "TestGraph",
            types: types(),
            nodes,
            accepts: vec![Rc::new(Self::other())],
            adapts_numbers: false,
            support_types: Some(vec![
                TypeHandle::DOUBLE,
                TypeHandle::INT,
                TypeHandle::STRING,
                TypeHandle::BOOL,
                TypeHandle::FLOAT,
                TypeHandle::LONG,
                TypeHandle::COLOR,
                TypeHandle::HDR_COLOR,
                VECTOR3,
                NUMBER,
            ]),
        }
    }

    /// `AnnotatedOtherGraph` — with one node, that has nothing but an integer.
    pub fn other() -> Self {
        let unbound = Plain::new("Unbound", |context| {
            context.add_output_port("out", TypeHandle::INT);
        });
        Self {
            name: "AnnotatedOtherGraph",
            types: types(),
            nodes: vec![NodeType::new("unbound_test_node", unbound)],
            accepts: Vec::new(),
            adapts_numbers: false,
            support_types: None,
        }
    }

    /// `ModFilteredTestGraph` — with nothing in it, and it takes no graph but its own kind.
    pub fn mod_filtered() -> Self {
        Self {
            name: "ModFilteredTestGraph",
            nodes: Vec::new(),
            ..Self::other()
        }
    }

    /// `NarrowingTestGraph`.
    pub fn narrowing() -> Self {
        Self {
            adapts_numbers: true,
            ..Self::new()
        }
    }

    /// With this `NarrowingPortTestNode`, for a test to look into it.
    pub fn with_narrowing(mut self, node: &Rc<Narrowing>) -> Self {
        self.nodes
            .retain(|class| class.name != "narrowing_port_test");
        let node = Shared(Rc::clone(node));
        self.nodes.push(NodeType::new("narrowing_port_test", node));
        self
    }

    /// `RecommendationOrderGraph` — a node for each tier of a recommendation, the best of them last.
    pub fn recommendations() -> Self {
        let node = |name: &'static str, group, ports: Ports| {
            let node = Plain {
                group,
                ..Plain::new(name, ports)
            };
            NodeType::new(name, node)
        };
        let float: Ports = |context| {
            context.add_input_port("in", TypeHandle::FLOAT);
        };
        let object: Ports = |context| {
            context.add_input_port("in", TypeHandle::OBJECT);
        };
        Self {
            name: "RecommendationOrderGraph",
            nodes: vec![
                node("rec_order_other_group_object", "rec/b", object),
                node("rec_order_same_group_object", "rec/a", object),
                node("rec_order_other_group_float", "rec/b", float),
                node("rec_order_same_group_float", "rec/a", float),
                node("rec_order_source", "rec/a", |context| {
                    context.add_output_port("out", TypeHandle::FLOAT);
                }),
            ],
            ..Self::other()
        }
    }

    pub fn model(self) -> GraphModel {
        GraphModel::new(Rc::new(self))
    }
}

impl Graph for TestGraph {
    fn name(&self) -> &str {
        self.name
    }

    fn support_nodes(&self) -> &[NodeType] {
        &self.nodes
    }

    fn types(&self) -> &TypeHandles {
        &self.types
    }

    fn support_types(&self) -> Option<Vec<TypeHandle>> {
        self.support_types.clone()
    }

    fn subgraph_types(&self) -> Vec<Rc<dyn Graph>> {
        self.accepts.clone()
    }

    fn adapt_constant_value(&self, value: &Value, to: &TypeHandle) -> Option<Value> {
        let is_number = [TypeHandle::FLOAT, NUMBER].contains(to) && value.is_number();
        (self.adapts_numbers && is_number).then(|| value.clone())
    }
}

/// `new TestGraph().graphModel`.
pub fn graph() -> GraphModel {
    TestGraph::new().model()
}

/// `createNodeModel`.
#[track_caller]
pub fn node(graph: &mut GraphModel, class: &str, x: f32, y: f32) -> Uuid {
    graph.create_node(class, Vec2::new(x, y)).unwrap()
}

/// `createWire`, which takes the input first in Java.
#[track_caller]
pub fn wire(graph: &mut GraphModel, from: Uuid, to: Uuid, input: &str) -> Uuid {
    let ends = (PortKey::output(from, "out"), PortKey::input(to, input));
    graph.create_wire(&ends.0, &ends.1).unwrap()
}

/// `setOption` — the option of a node, as its editor sets it.
#[track_caller]
pub fn set_option(graph: &mut GraphModel, node: Uuid, option: &str, value: impl Into<Value>) {
    let key = graph.node(node).unwrap().option_key(option);
    assert!(graph.set_port_value(&key, &value.into()), "{option}");
}

/// Writes a value into an input.
#[track_caller]
pub fn set_input(graph: &mut GraphModel, node: Uuid, input: &str, value: impl Into<Value>) {
    let key = PortKey::input(node, input);
    assert!(graph.set_port_value(&key, &value.into()), "{input}");
}

/// What an input holds.
#[track_caller]
pub fn constant<'a>(graph: &'a GraphModel, node: Uuid, input: &str) -> &'a Constant {
    graph.node(node).unwrap().constant(input).unwrap()
}

/// What `saved` makes of a graph of `kind`.
pub fn load(kind: TestGraph, saved: &Value) -> GraphModel {
    let mut graph = kind.model();
    graph.load_value(saved);
    graph
}

/// Saves it, and loads that into a new `TestGraph`.
pub fn reload(graph: &GraphModel) -> GraphModel {
    load(TestGraph::new(), &graph.to_value())
}
