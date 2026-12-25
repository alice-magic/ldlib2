//! The graphs and nodes the suites are about, and what every test does with them.

use std::rc::Rc;

use glam::{DVec3, Vec2, Vec3};
use ldlib2::nodegraph::*;
use ldlib2::syncdata::{PersistedSerializable, TypeDesc};
use serde_json::{Value, json};
use uuid::Uuid;

/// `CustomCodecTestNode.CodecValue` and `SchemaEvolutionTestNodes.EvCodecValueA`: a number `a` and a
/// text `b`, of a type nobody has an editor for.
pub const RECORD: TypeHandle = TypeHandle::of("CodecValue");
/// `TypeCodecTest.WIDE`: an `Integer` whose codec takes a text as well.
pub const WIDE: TypeHandle = TypeHandle::of("ldlib2_test:wide");
/// `Vector3f`.
pub const VEC3: TypeHandle = TypeHandle::of("Vector3f");
/// `Vector3d`.
pub const DVEC3: TypeHandle = TypeHandle::of("Vector3d");

/// A node that is what it says about its options and ports.
struct Declared {
    title: &'static str,
    options: fn(&mut OptionDefinitionContext),
    ports: fn(&mut PortDefinitionContext<'_>),
}

impl Node for Declared {
    fn display_name(&self) -> String {
        self.title.into()
    }

    fn define_options(&self, context: &mut OptionDefinitionContext) {
        (self.options)(context);
    }

    fn define_ports(&self, context: &mut PortDefinitionContext<'_>) {
        (self.ports)(context);
    }
}

/// `CodecValue.CODEC`. A value is saved as it is, and has to be one.
pub fn record_codec() -> ValueCodec {
    let check = |value: &Value| {
        let is_record = value.get("a")?.is_i64() && value.get("b")?.is_string();
        is_record.then(|| value.clone())
    };
    ValueCodec::new(check, check)
}

/// `EvCodecValueBNode.transcodingCodec`. Only the text is saved.
fn text_codec() -> ValueCodec {
    ValueCodec::new(
        |value| Some(json!(value.get("b")?.as_str()?)),
        |saved| Some(json!({"a": 0, "b": saved.as_str()?})),
    )
}

/// `Codec.FLOAT`.
fn float_codec() -> ValueCodec {
    let check = |value: &Value| value.is_number().then(|| value.clone());
    ValueCodec::new(check, check)
}

/// `TypeCodecTestNode.OWN_CODEC`.
fn own_codec() -> ValueCodec {
    ValueCodec::new(
        |value| Some(json!({"own": value.as_str().map_or(value.to_string(), str::to_string)})),
        |saved| saved.get("own").filter(|own| own.is_string()).cloned(),
    )
}

/// `TypeCodecTest.WIDE_CODEC`.
fn wide_codec() -> ValueCodec {
    let check = |value: &Value| (value.is_i64() || value.is_string()).then(|| value.clone());
    ValueCodec::new(check, check)
}

fn none(_: &mut OptionDefinitionContext) {}

fn float_out(context: &mut PortDefinitionContext<'_>) {
    context.add_output_port("out", TypeHandle::FLOAT);
}

fn node(
    name: &'static str,
    title: &'static str,
    options: fn(&mut OptionDefinitionContext),
    ports: fn(&mut PortDefinitionContext<'_>),
) -> NodeType {
    let node = Declared {
        title,
        options,
        ports,
    };
    NodeType::new(name, node)
}

fn node_types() -> Vec<NodeType> {
    vec![
        node(
            "TestAddNode",
            "Add",
            |context| {
                context
                    .add_option("inputs", TypeHandle::INT)
                    .with_default_value(2);
            },
            |context| {
                let inputs = context.option("inputs").and_then(Value::as_i64);
                for i in 1..=inputs.unwrap_or(0) {
                    context.add_input_port(&format!("in{i}"), TypeHandle::FLOAT);
                }
                float_out(context);
            },
        ),
        node("TestStringConcatNode", "Concat", none, |context| {
            context.add_input_port("a", TypeHandle::STRING);
            context.add_input_port("b", TypeHandle::STRING);
            context.add_output_port("out", TypeHandle::STRING);
        }),
        node(
            "CustomCodecTestNode",
            "Custom Codec Test",
            none,
            |context| {
                context
                    .add_input_port("codec_port", RECORD)
                    .with_codec(record_codec())
                    .with_default_value(json!({"a": 0, "b": "default"}));
                context
                    .add_input_port("no_serialize_port", TypeHandle::FLOAT)
                    .without_serialization()
                    .with_default_value(1.0);
                context
                    .add_input_port("no_config_port", TypeHandle::FLOAT)
                    .without_configurator()
                    .with_default_value(2.0);
                context.add_input_port("missing_port", RECORD);
                float_out(context);
            },
        ),
        node(
            "EvAccessorFloatNode",
            "Ev Accessor Float",
            none,
            |context| {
                context
                    .add_input_port("port", TypeHandle::FLOAT)
                    .with_default_value(7.0);
                float_out(context);
            },
        ),
        node("EvCodecFloatNode", "Ev Codec Float", none, |context| {
            context
                .add_input_port("port", TypeHandle::FLOAT)
                .with_codec(float_codec())
                .with_default_value(7.0);
            float_out(context);
        }),
        node("EvCodecValueANode", "Ev Codec Value A", none, |context| {
            context
                .add_input_port("port", RECORD)
                .with_codec(record_codec())
                .with_default_value(json!({"a": 99, "b": "default-A"}));
            float_out(context);
        }),
        node("EvCodecValueBNode", "Ev Codec Value B", none, |context| {
            context
                .add_input_port("port", RECORD)
                .with_codec(text_codec())
                .with_default_value(json!({"a": 123, "b": "default-B"}));
            float_out(context);
        }),
        node("EvNoCodecNode", "Ev No Codec", none, |context| {
            context
                .add_input_port("port", RECORD)
                .with_default_value(json!({"a": 55, "b": "no-codec-default"}));
            float_out(context);
        }),
        node("EvVector3fNode", "Ev Vector3f", none, |context| {
            context.add_input_port("port", VEC3);
            context.add_output_port("out", VEC3);
        }),
        node("EvVector3dNode", "Ev Vector3d", none, |context| {
            context.add_input_port("port", DVEC3);
            context.add_output_port("out", DVEC3);
        }),
        node(
            "EvWithoutSerializationNode",
            "Ev Without Serialization",
            none,
            |context| {
                context
                    .add_input_port("port", TypeHandle::FLOAT)
                    .without_serialization()
                    .with_default_value(42.0);
                float_out(context);
            },
        ),
        node(
            "TypeCodecTestNode",
            "Type Codec Test",
            |context| {
                context
                    .add_option("wide_option", WIDE)
                    .with_default_value(4);
            },
            |context| {
                context.add_input_port("plain", WIDE);
                context
                    .add_input_port("defaulted", WIDE)
                    .with_default_value(3);
                context
                    .add_input_port("own_codec", WIDE)
                    .with_codec(own_codec());
                float_out(context);
            },
        ),
    ]
}

fn types() -> TypeHandles {
    let mut types = TypeHandles::with_builtins();
    let wide = TypeInfo {
        codec: Some(wide_codec()),
        ..TypeInfo::new(TypeDesc::Named("Int"), "wide", json!(0))
    };
    let named = |name, default| TypeInfo::new(TypeDesc::Named(name), name, default);
    for (handle, info) in [
        (RECORD, named("CodecValue", Value::Null)),
        (WIDE, wide),
        (VEC3, named("Vec3", json!(Vec3::ZERO))),
        (DVEC3, named("DVec3", json!(DVec3::ZERO))),
    ] {
        assert!(types.register(handle, info));
    }
    types
}

/// `TestGraph`, and what its subclasses change about it.
pub struct TestGraph {
    name: &'static str,
    nodes: Vec<NodeType>,
    types: TypeHandles,
    /// `getSupportedSubgraphVariableKinds`.
    pub kinds: Vec<VariableKind>,
    /// Whether this is an `AdaptingTestGraph`, which makes a `Vector3d` of a `Vector3f`.
    pub adapts: bool,
}

impl TestGraph {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            nodes: node_types(),
            types: types(),
            kinds: vec![VariableKind::Input, VariableKind::Output],
            adapts: false,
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

    fn subgraph_variable_kinds(&self) -> &[VariableKind] {
        &self.kinds
    }

    /// `acceptsSubgraphGraph`: a `TestGraph` takes an `AnnotatedOtherGraph` and no `ModFilteredTestGraph`.
    fn subgraph_types(&self) -> Vec<Rc<dyn Graph>> {
        match self.name {
            "TestGraph" => vec![Rc::new(Self::new("AnnotatedOtherGraph"))],
            _ => Vec::new(),
        }
    }

    fn adapt_constant_value(&self, value: &Value, to: &TypeHandle) -> Option<Value> {
        let is_vector = value.as_array().is_some_and(|parts| parts.len() == 3);
        (self.adapts && is_vector && *to == DVEC3).then(|| value.clone())
    }
}

pub fn graph() -> GraphModel {
    TestGraph::new("TestGraph").model()
}

pub fn add(graph: &mut GraphModel, class: &str) -> Uuid {
    graph.create_node(class, Vec2::ZERO).unwrap()
}

/// Two `TestAddNode`s, and a wire from the first to `in1` of the second.
pub fn pair(graph: &mut GraphModel) -> (Uuid, Uuid, Uuid) {
    let (a, b) = (add(graph, "TestAddNode"), add(graph, "TestAddNode"));
    let wire = graph.create_wire(&PortKey::output(a, "out"), &PortKey::input(b, "in1"));
    (a, b, wire.unwrap())
}

pub fn set(graph: &mut GraphModel, node: Uuid, port: &str, value: Value) {
    let key = PortKey::input(node, port);
    assert!(graph.set_port_value(&key, &value), "{port} takes {value}");
}

/// `getInputConstantsById().get(port)`.
#[track_caller]
pub fn constant<'a>(graph: &'a GraphModel, node: Uuid, port: &str) -> &'a Constant {
    let constant = graph.node(node).and_then(|node| node.constant(port));
    constant.unwrap_or_else(|| panic!("{port} has no constant"))
}

/// A new graph that is loaded from this.
pub fn load(saved: &Value) -> GraphModel {
    let mut loaded = graph();
    loaded.load_value(saved);
    loaded
}

/// The graph after a save, which has to be saved the same way again.
#[track_caller]
pub fn reload(graph: &GraphModel) -> GraphModel {
    let saved = graph.to_value();
    let loaded = load(&saved);
    assert_eq!(loaded.to_value(), saved);
    loaded
}

pub fn count(graph: &GraphModel, node: Uuid, direction: PortDirection) -> usize {
    graph.node(node).unwrap().ports(direction).len()
}

/// `countMissingPorts`.
pub fn missing_ports(graph: &GraphModel, node: Uuid) -> usize {
    let ports = graph.node(node).unwrap().all_ports();
    ports.filter(|port| port.is_missing()).count()
}
