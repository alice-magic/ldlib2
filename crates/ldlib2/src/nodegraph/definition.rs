//! `node/definition/`, and `api/node/Node` — how a user's node says what it consists of.
//!
//! A [`Node`] is asked for its options and then for its ports, and answers into a context. Java's
//! contexts write straight to the model, one builder at a time, which takes a pool of builders, a
//! `finish()` for the ones nobody built, two `ThreadLocal`s, and a rule for when defining one node
//! defines another. Here a context is a list. The node fills it, and the graph puts the result in
//! place once the node has returned.
//!
//! - `NodeDefinitionScope` was the model to write to, and `SubPortDefinitionScope` the same for
//!   [`SubPort`]s. Both are return values now.
//! - `OptionBuilder` and `PortBuilder` were copies of one another, down to a comment saying so. An
//!   option *is* a port without a connector, and [`PortBuilder`] builds both.
//! - `withFieldContext` handed over a `Field` for its annotations. Those are a [`Configurable`],
//!   which [`PortBuilder::with_configurable`] takes.
//! - A `Node` object belonged to one model and pointed back to it. Nothing about it is saved but its
//!   class, so here one serves every node of its type.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use serde_json::Value;
use uuid::Uuid;

use super::port::{
    PortCapacity, PortConnectorUi, PortDirection, PortKey, PortModel, PortModelOptions,
    PortOrientation, PortType,
};
use super::types::{Constant, TypeHandle, TypeHandles, ValueCodec};
use crate::configurator::core::Configurable;

/// `NodeOption.PORT_ID_PREFIX` — what sets an option's port apart from the others.
pub const OPTION_PREFIX: &str = "option_";

/// `Node` — a kind of node, as whoever adds it to a graph describes it.
pub trait Node {
    /// `getDisplayName`.
    fn display_name(&self) -> String;

    /// `NodeAttribute.group` — the folder of the library it is in: `math/vector`. Java reads it off an
    /// annotation. Empty for none.
    fn group(&self) -> &str {
        ""
    }

    /// `getNodeWidth` — the least it can be made.
    fn node_width(&self) -> f32 {
        0.0
    }

    /// `onDefineOptions` — asked before [`define_ports`](Self::define_ports).
    fn define_options(&self, _context: &mut OptionDefinitionContext) {}

    /// `onDefinePorts`. Asked again whenever an option changes, whose values `context` knows.
    fn define_ports(&self, _context: &mut PortDefinitionContext<'_>) {}

    /// `hasNodePreview` — whether a preview is drawn under it.
    fn has_preview(&self) -> bool {
        false
    }

    /// `isNodePreviewExpandedByDefault`.
    fn is_preview_expanded_by_default(&self) -> bool {
        true
    }

    /// `ContextNode.acceptsBlock`, for a block that does not name this context itself.
    fn accepts_block(&self, _block: &NodeType) -> bool {
        false
    }
}

/// What a node class extends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeRole {
    /// `Node`.
    Plain,
    /// `ContextNode` — holds blocks.
    Context,
    /// `BlockNode` — lives in a context.
    Block,
}

/// `Class<? extends Node>` — an entry of a graph's node registry.
#[derive(Clone)]
pub struct NodeType {
    /// The class name, which a save refers to it by. Renaming it orphans saved nodes.
    pub name: String,
    /// What it extends.
    pub role: NodeRole,
    /// `@UseWithContext` — the contexts a block goes into, by name.
    pub contexts: Vec<String>,
    /// The node.
    pub node: Rc<dyn Node>,
}

impl NodeType {
    /// A plain node.
    pub fn new(name: impl Into<String>, node: impl Node + 'static) -> Self {
        Self {
            name: name.into(),
            role: NodeRole::Plain,
            contexts: Vec::new(),
            node: Rc::new(node),
        }
    }

    /// A context.
    pub fn context(name: impl Into<String>, node: impl Node + 'static) -> Self {
        Self {
            role: NodeRole::Context,
            ..Self::new(name, node)
        }
    }

    /// A block that goes into `contexts`.
    pub fn block(name: impl Into<String>, node: impl Node + 'static, contexts: &[&str]) -> Self {
        Self {
            role: NodeRole::Block,
            contexts: contexts.iter().map(|name| name.to_string()).collect(),
            ..Self::new(name, node)
        }
    }

    /// `acceptsBlock` — whether `block` may go into this context.
    pub fn accepts_block(&self, block: &NodeType) -> bool {
        self.role == NodeRole::Context
            && block.role == NodeRole::Block
            && (block.contexts.contains(&self.name) || self.node.accepts_block(block))
    }
}

impl fmt::Debug for NodeType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({})", self.role, self.name)
    }
}

/// `OptionVisibility` — where an option's editor is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionVisibility {
    /// `NODE_AND_INSPECTOR`.
    #[default]
    NodeAndInspector,
    /// `INSPECTOR_ONLY`.
    InspectorOnly,
    /// `NODE_ONLY`.
    NodeOnly,
}

impl OptionVisibility {
    /// `showInNode`.
    pub fn show_in_node(self) -> bool {
        self != Self::InspectorOnly
    }

    /// `showInInspector`.
    pub fn show_in_inspector(self) -> bool {
        self != Self::NodeOnly
    }
}

/// `OptionDefinitionContext`.
#[derive(Default)]
pub struct OptionDefinitionContext {
    pub(super) options: Vec<PortBuilder>,
}

impl OptionDefinitionContext {
    /// `addOption`. `name` must be unique among the node's options, and is what
    /// [`PortDefinitionContext::option`] finds it by.
    pub fn add_option(&mut self, name: &str, data_type: TypeHandle) -> &mut PortBuilder {
        let mut option = PortBuilder::new(PortDirection::Input, name, data_type);
        option.options = PortModelOptions::NodeOption;
        added(&mut self.options, option)
    }
}

/// `PortDefinitionContext`.
pub struct PortDefinitionContext<'a> {
    pub(super) ports: Vec<PortBuilder>,
    options: &'a HashMap<String, Value>,
}

impl<'a> PortDefinitionContext<'a> {
    pub(super) fn new(options: &'a HashMap<String, Value>) -> Self {
        Self {
            ports: Vec::new(),
            options,
        }
    }

    /// `addInputPort`. The id must be unique among the inputs, cannot start with
    /// [`OPTION_PREFIX`], and has no `.` in it: a sub port's name is put together with one.
    pub fn add_input_port(&mut self, id: &str, data_type: TypeHandle) -> &mut PortBuilder {
        added(
            &mut self.ports,
            PortBuilder::new(PortDirection::Input, id, data_type),
        )
    }

    /// `addOutputPort`, with the same rules for the id.
    pub fn add_output_port(&mut self, id: &str, data_type: TypeHandle) -> &mut PortBuilder {
        added(
            &mut self.ports,
            PortBuilder::new(PortDirection::Output, id, data_type),
        )
    }

    /// `getNodeOptionById(name).tryGetValue(…)` — the value one of the node's options has now.
    pub fn option(&self, name: &str) -> Option<&'a Value> {
        self.options.get(name)
    }
}

fn added(list: &mut Vec<PortBuilder>, builder: PortBuilder) -> &mut PortBuilder {
    let index = list.len();
    list.push(builder);
    &mut list[index]
}

/// `PortBuilder` and `OptionBuilder`.
pub struct PortBuilder {
    pub(super) direction: PortDirection,
    pub(super) id: String,
    pub(super) data_type: TypeHandle,
    pub(super) options: PortModelOptions,
    pub(super) visibility: OptionVisibility,
    title: Option<String>,
    tooltips: Vec<String>,
    orientation: PortOrientation,
    connector: PortConnectorUi,
    default: Value,
    codec: Option<ValueCodec>,
    serialized: bool,
    configurable: Option<Configurable>,
    editable: bool,
}

impl PortBuilder {
    pub(super) fn new(direction: PortDirection, id: &str, data_type: TypeHandle) -> Self {
        Self {
            direction,
            id: id.to_string(),
            data_type,
            options: PortModelOptions::None,
            visibility: OptionVisibility::NodeAndInspector,
            title: None,
            tooltips: Vec::new(),
            orientation: PortOrientation::Horizontal,
            connector: PortConnectorUi::DEFAULT,
            default: Value::Null,
            codec: None,
            serialized: true,
            configurable: None,
            editable: true,
        }
    }

    /// `withDisplayName`.
    pub fn with_display_name(&mut self, name: impl Into<String>) -> &mut Self {
        self.title = Some(name.into());
        self
    }

    /// `withTooltips`.
    pub fn with_tooltips(&mut self, lines: &[&str]) -> &mut Self {
        self.tooltips = lines.iter().map(|line| line.to_string()).collect();
        self
    }

    /// `withDefaultValue`, over the type's own.
    pub fn with_default_value(&mut self, value: impl Into<Value>) -> &mut Self {
        self.default = value.into();
        self
    }

    /// `withOrientation`.
    pub fn with_orientation(&mut self, orientation: PortOrientation) -> &mut Self {
        self.orientation = orientation;
        self
    }

    /// `withConnectorUI`.
    pub fn with_connector_ui(&mut self, connector: PortConnectorUi) -> &mut Self {
        self.connector = connector;
        self
    }

    /// `withConfigurable` and `withFieldContext` — how the value is edited, over the type's own way.
    pub fn with_configurable(&mut self, configurable: Configurable) -> &mut Self {
        self.configurable = Some(configurable);
        self
    }

    /// `withCodec`, over the type's own.
    pub fn with_codec(&mut self, codec: ValueCodec) -> &mut Self {
        self.codec = Some(codec);
        self
    }

    /// `withoutSerialization` — a graph that is loaded has the default again.
    pub fn without_serialization(&mut self) -> &mut Self {
        self.serialized = false;
        self
    }

    /// `withoutConfigurator` — the value has no editor.
    pub fn without_configurator(&mut self) -> &mut Self {
        self.editable = false;
        self
    }

    /// `showInInspectorOnly`, for an option.
    pub fn show_in_inspector_only(&mut self) -> &mut Self {
        self.visibility = OptionVisibility::InspectorOnly;
        self
    }

    /// `showInNodeOnly`, for an option.
    pub fn show_in_node_only(&mut self) -> &mut Self {
        self.visibility = OptionVisibility::NodeOnly;
        self
    }

    /// `build`.
    pub(super) fn port(&self, node: Uuid, types: &TypeHandles) -> PortModel {
        let is_option = self.options == PortModelOptions::NodeOption;
        let name = if is_option {
            format!("{OPTION_PREFIX}{}", self.id)
        } else {
            self.id.clone()
        };
        let from_type = || types.get(&self.data_type).map(|i| i.configurable.clone());
        let configurable = self.configurable.clone().or_else(from_type);
        PortModel {
            id: name.clone(),
            key: PortKey::new(node, self.direction, name),
            parent: None,
            title: self
                .title
                .clone()
                .or_else(|| is_option.then(|| self.id.clone())),
            tooltips: self.tooltips.clone(),
            data_type: self.data_type.clone(),
            port_type: PortType::Default,
            orientation: self.orientation,
            options: self.options,
            fixed_capacity: is_option.then_some(PortCapacity::None),
            connector: self.connector,
            expandable: false,
            configurable: self.editable.then(|| configurable.unwrap_or_default()),
            lens: None,
        }
    }

    /// The value an input starts out with. `None` for a port that has none.
    pub(super) fn constant(&self, types: &TypeHandles) -> Option<Constant> {
        let holds_one = self.direction == PortDirection::Input
            && self.options != PortModelOptions::NoEmbeddedConstant
            && self.data_type.has_values();
        if !holds_one {
            return None;
        }
        let base = Constant::new(self.data_type.clone(), types);
        Some(Constant {
            codec: self.codec.clone().or_else(|| base.codec.clone()),
            serialized: self.serialized,
            ..base.with_default(self.default.clone())
        })
    }
}

/// One part of a port's value as a port of its own: `x` of a vector.
#[derive(Clone)]
pub struct SubPort {
    /// The id, unique among its siblings and without a `.`.
    pub id: String,
    /// The part's type.
    pub data_type: TypeHandle,
    /// How an input's part is read and written while nothing is connected. Without one it has no
    /// value.
    pub lens: Option<SubPortLens>,
}

/// Puts a part, the second, into a whole.
type PutPart = Rc<dyn Fn(&Value, &Value) -> Value>;

/// `SubPortCustomConstant`'s getter and setter.
#[derive(Clone)]
pub struct SubPortLens {
    /// The part, from the whole.
    pub get: Rc<dyn Fn(&Value) -> Value>,
    /// The whole with another part in it, from the whole and the part.
    pub set: PutPart,
}

impl SubPortLens {
    /// From the two.
    pub fn new(
        get: impl Fn(&Value) -> Value + 'static,
        set: impl Fn(&Value, &Value) -> Value + 'static,
    ) -> Self {
        Self {
            get: Rc::new(get),
            set: Rc::new(set),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Plain;

    impl Node for Plain {
        fn display_name(&self) -> String {
            "Plain".into()
        }
    }

    struct TakesAll;

    impl Node for TakesAll {
        fn display_name(&self) -> String {
            "Takes all".into()
        }

        fn accepts_block(&self, _block: &NodeType) -> bool {
            true
        }
    }

    #[test]
    fn a_builder_makes_the_port_and_its_value() {
        let types = TypeHandles::with_builtins();
        let mut builder = PortBuilder::new(PortDirection::Input, "speed", TypeHandle::FLOAT);
        builder
            .with_display_name("Speed")
            .with_default_value(2.5)
            .without_configurator();
        let port = builder.port(Uuid::nil(), &types);
        assert_eq!((port.id.as_str(), port.title()), ("speed", "Speed"));
        assert!(port.configurable.is_none());
        let constant = builder.constant(&types).unwrap();
        assert_eq!(constant.value, json!(2.5));

        let output = PortBuilder::new(PortDirection::Output, "out", TypeHandle::FLOAT);
        assert!(output.constant(&types).is_none(), "an output holds nothing");
        let flow = PortBuilder::new(PortDirection::Input, "in", TypeHandle::EXECUTION_FLOW);
        assert!(flow.constant(&types).is_none(), "nor does the flow");
    }

    #[test]
    fn an_option_is_a_port_nothing_connects_to() {
        let types = TypeHandles::with_builtins();
        let mut context = OptionDefinitionContext::default();
        context
            .add_option("mode", TypeHandle::INT)
            .show_in_inspector_only();
        let port = context.options[0].port(Uuid::nil(), &types);
        assert_eq!((port.id.as_str(), port.title()), ("option_mode", "mode"));
        assert_eq!(port.capacity(), PortCapacity::None);
        let visibility = context.options[0].visibility;
        assert!(visibility.show_in_inspector() && !visibility.show_in_node());
    }

    #[test]
    fn a_context_takes_the_blocks_that_name_it() {
        let context = NodeType::context("Pass", Plain);
        let block = NodeType::block("Blend", Plain, &["Pass"]);
        let other = NodeType::block("Other", Plain, &["Elsewhere"]);
        let plain = NodeType::new("Plain", Plain);
        assert!(context.accepts_block(&block));
        assert!(!context.accepts_block(&other));
        assert!(!context.accepts_block(&plain) && !plain.accepts_block(&block));

        let open = NodeType::context("Open", TakesAll);
        assert!(open.accepts_block(&other), "or that it takes itself");
        assert!(!open.accepts_block(&plain), "but only blocks");
    }
}
