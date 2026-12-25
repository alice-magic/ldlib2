//! `node/` — the nodes.
//!
//! Java has a tower: `AbstractNodeModel`, `PortNodeModel`, `InputOutputPortsNodeModel`, `NodeModel`,
//! and nine classes on top of it. The three lower floors have one subclass each and collapse into
//! [`NodeModel`]. What the nine differ in is [`NodeKind`]: which ports they define, what they save,
//! and what may be done to them. `CustomNodeModelImpl`, `CustomContextNodeModelImpl` and
//! `CustomBlockNodeModelImpl` are the same code three times, for want of a second superclass.
//!
//! Defining a node, and everything about its wires, is [`GraphModel`](super::GraphModel)'s.
//!
//! **Deviation.** `initCustomNode` overwrites a node's title with its class's display name on every
//! load, so a title of its own does not survive one. Here the display name is what a node *without* a
//! title shows.

use std::collections::{HashMap, HashSet};

use glam::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::definition::{NodeRole, NodeType, OPTION_PREFIX, OptionVisibility};
use super::element::{Capabilities, ChangeHints, ModelState};
use super::port::{OrderedPorts, PortDirection, PortKey, PortModel};
use super::types::{Constant, TypeHandle};

/// The `@Persisted` fields of `AbstractNodeModel` — what a user can change about any node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NodeSettings {
    /// `position` — the top left corner.
    pub position: Vec2,
    /// `name`.
    pub name: String,
    /// `title`, when it is not the one [`GraphModel::title`](super::GraphModel::title) works out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `tooltip`. Not saved.
    #[serde(skip)]
    pub tooltip: Option<String>,
    /// `elementColor` with `userColor` set, or `None` without.
    #[serde(rename = "elementColor", skip_serializing_if = "Option::is_none")]
    pub color: Option<i32>,
    /// `state`.
    pub state: ModelState,
    /// `minWidth`.
    pub min_width: f32,
    /// `collapsed` — whether only the title is shown.
    pub collapsed: bool,
    /// `previewExpanded`.
    pub preview_expanded: bool,
}

impl Default for NodeSettings {
    fn default() -> Self {
        Self {
            position: Vec2::ZERO,
            name: String::new(),
            title: None,
            tooltip: None,
            color: None,
            state: ModelState::Enabled,
            min_width: 0.0,
            collapsed: false,
            preview_expanded: true,
        }
    }
}

impl NodeSettings {
    /// What an edit did to the node. The preview is an element of its own.
    pub(super) fn changes_since(&self, before: &Self) -> ChangeHints {
        let data = self.name != before.name || self.state != before.state;
        let style = self.title != before.title
            || self.tooltip != before.tooltip
            || self.color != before.color;
        let layout = self.position != before.position
            || self.min_width != before.min_width
            || self.collapsed != before.collapsed;
        ChangeHints::DATA
            .when(data)
            .union(ChangeHints::STYLE.when(style))
            .union(ChangeHints::LAYOUT.when(layout))
    }
}

/// Which node this is.
#[derive(Clone, Debug)]
pub enum NodeKind {
    /// `CustomNodeModelImpl` — a user's node.
    Custom(NodeType),
    /// `ContextNodeModel` — a user's node with blocks in it.
    Context {
        /// `getContextNode`.
        node: NodeType,
        /// `blocks`, in order.
        blocks: Vec<Uuid>,
    },
    /// `BlockNodeModel` — a user's node in a context.
    Block {
        /// `getBlockNode`.
        node: NodeType,
        /// `contextNodeModel`, or `None` until it is put in one.
        context: Option<Uuid>,
    },
    /// `ConstantNodeModel` — a value.
    Constant(Constant),
    /// `VariableNodeModel` — reads or writes a variable.
    Variable {
        /// `declarationModelUid`.
        declaration: Uuid,
    },
    /// `SubgraphNodeModel` — another graph, whose exposed variables are its ports.
    Subgraph {
        /// `getSubgraphModel`, by where it is.
        target: SubgraphTarget,
        /// `portCache` — the ports it last had, for while the graph cannot be found.
        ports: Vec<CachedPort>,
    },
    /// `WirePortalEntryModel` — where a wire goes in.
    PortalEntry(Portal),
    /// `WirePortalExitModel` — where it comes out again.
    PortalExit(Portal),
    /// `NodePlaceholder` — one whose class is not known, or that could not be read.
    Placeholder {
        /// The node as it was saved. It is written back that way.
        saved: Map<String, Value>,
        /// The context it is a block of.
        context: Option<Uuid>,
    },
}

/// What the two `WirePortalModel`s have.
///
/// `evaluationOrder` is dropped. Java saves it, and nothing sets or reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct Portal {
    /// `modelUid` — the [`DeclarationModel`](super::DeclarationModel) both ends share.
    pub declaration: Uuid,
    /// `typeHandle` — what passes through.
    pub data_type: TypeHandle,
}

/// `SubgraphNodeModel.Kind`, and the field that goes with each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubgraphTarget {
    /// `LOCAL` — a graph saved inside this one, by its uid.
    Local(Uuid),
    /// `EXTERNAL` — a file. The path is what [`GraphResolver`](super::GraphResolver) is asked for.
    External(String),
}

/// `SubgraphNodeModel.CachedPort`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CachedPort {
    /// `portId`.
    pub port_id: String,
    /// `varUid` — the variable it stands for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub var_uid: Option<Uuid>,
    /// `typeId`.
    #[serde(rename = "typeId")]
    pub data_type: TypeHandle,
    /// `direction`.
    #[serde(rename = "dir")]
    pub direction: PortDirection,
}

impl NodeKind {
    /// The kind a user's node has when it is added to a graph.
    pub fn of(node: NodeType) -> Self {
        match node.role {
            NodeRole::Plain => Self::Custom(node),
            NodeRole::Context => Self::Context {
                node,
                blocks: Vec::new(),
            },
            NodeRole::Block => Self::Block {
                node,
                context: None,
            },
        }
    }

    /// `ICustomNodeModel.getNode`.
    pub fn node_type(&self) -> Option<&NodeType> {
        match self {
            Self::Custom(node) | Self::Context { node, .. } | Self::Block { node, .. } => {
                Some(node)
            }
            _ => None,
        }
    }

    /// `IHasDeclarationModel.getDeclarationModel` — the variable or portal it refers to.
    pub fn declaration(&self) -> Option<Uuid> {
        match self {
            Self::Variable { declaration } => Some(*declaration),
            Self::PortalEntry(portal) | Self::PortalExit(portal) => Some(portal.declaration),
            _ => None,
        }
    }

    /// `instanceof WirePortalModel`.
    pub fn portal(&self) -> Option<&Portal> {
        match self {
            Self::PortalEntry(portal) | Self::PortalExit(portal) => Some(portal),
            _ => None,
        }
    }

    /// `ContextNodeModel.getBlocks`, empty for a node that is no context.
    pub fn blocks(&self) -> &[Uuid] {
        match self {
            Self::Context { blocks, .. } => blocks,
            _ => &[],
        }
    }

    /// `BlockNodeModel.getContextNodeModel`.
    pub fn context(&self) -> Option<Uuid> {
        match self {
            Self::Block { context, .. } | Self::Placeholder { context, .. } => *context,
            _ => None,
        }
    }

    /// `hasNodePreview`. A context has none, whatever its class says.
    pub fn has_preview(&self) -> bool {
        !matches!(self, Self::Context { .. })
            && self.node_type().is_some_and(|node| node.node.has_preview())
    }

    /// What each constructor in Java puts in `capabilities`.
    pub fn capabilities(&self) -> Capabilities {
        type C = Capabilities;
        let node = C::PLACEHOLDER
            .with(C::DROPPABLE)
            .with(C::COPIABLE)
            .with(C::MOVABLE)
            .with(C::COLLAPSIBLE)
            .with(C::COLORABLE)
            .with(C::ASCENDABLE)
            .with(C::DISABLEABLE)
            .with(C::RESIZABLE);
        match self {
            Self::Custom(_) => node,
            Self::Context { .. } => node.without(C::COLLAPSIBLE),
            Self::Block { .. } => node
                .without(C::MOVABLE.with(C::ASCENDABLE).with(C::RESIZABLE))
                .with(C::NEEDS_CONTAINER),
            Self::Constant(_) | Self::Variable { .. } => node.without(C::COLORABLE),
            Self::Subgraph { .. } => node.with(C::RENAMABLE),
            Self::PortalEntry(_) | Self::PortalExit(_) => node
                .without(C::COLLAPSIBLE.with(C::COLORABLE).with(C::RESIZABLE))
                .with(C::RENAMABLE),
            Self::Placeholder { .. } => C::PLACEHOLDER,
        }
    }
}

/// `NodeOption` — a setting of a node, shown under its title or in the inspector.
#[derive(Clone, Debug)]
pub struct NodeOption {
    /// `id`.
    pub id: String,
    /// `portModel` — what holds the value, see
    /// [`PortModelOptions::NodeOption`](super::PortModelOptions::NodeOption).
    pub port: PortModel,
    /// `visibility`. The deprecated `showInInspectorOnly` is not ported.
    pub visibility: OptionVisibility,
}

/// `AbstractNodeModel` down to `NodeModel`.
///
/// One that is not in a graph is what Java calls an orphan, see
/// [`GraphModel::instantiate`](super::GraphModel::instantiate).
#[derive(Clone, Debug)]
pub struct NodeModel {
    /// `uid`.
    pub uid: Uuid,
    /// What a user can change.
    pub settings: NodeSettings,
    /// `capabilities`.
    pub capabilities: Capabilities,
    /// Which node it is.
    pub kind: NodeKind,
    pub(super) inputs: OrderedPorts,
    pub(super) outputs: OrderedPorts,
    pub(super) options: Vec<NodeOption>,
    /// `inputConstantsById`.
    pub(super) constants: HashMap<String, Constant>,
    /// `pendingConstantTags` — the constants of a node that was read and not defined yet.
    pub(super) saved_constants: Map<String, Value>,
    /// `expandedPortsById`.
    pub(super) expanded: HashSet<(PortDirection, String)>,
}

impl NodeModel {
    /// A node of this kind, without ports until a graph defines it.
    pub fn new(kind: NodeKind) -> Self {
        Self {
            uid: Uuid::new_v4(),
            settings: NodeSettings::default(),
            capabilities: kind.capabilities(),
            kind,
            inputs: OrderedPorts::default(),
            outputs: OrderedPorts::default(),
            options: Vec::new(),
            constants: HashMap::new(),
            saved_constants: Map::new(),
            expanded: HashSet::new(),
        }
    }

    /// The same node, somewhere else.
    pub fn at(mut self, position: Vec2) -> Self {
        self.settings.position = position;
        self
    }

    /// The same node with this uid.
    pub fn with_uid(mut self, uid: Uuid) -> Self {
        self.uid = uid;
        self
    }

    /// The same node with this name.
    pub fn named(mut self, name: impl Into<String>) -> Self {
        self.settings.name = name.into();
        self
    }

    /// `getInputsByDisplayOrder` and `getOutputsByDisplayOrder`.
    pub fn ports(&self, direction: PortDirection) -> &OrderedPorts {
        match direction {
            PortDirection::Input => &self.inputs,
            PortDirection::Output => &self.outputs,
        }
    }

    pub(super) fn ports_mut(&mut self, direction: PortDirection) -> &mut OrderedPorts {
        match direction {
            PortDirection::Input => &mut self.inputs,
            PortDirection::Output => &mut self.outputs,
        }
    }

    /// `getPorts` — the inputs, then the outputs.
    pub fn all_ports(&self) -> impl Iterator<Item = &PortModel> {
        self.inputs.iter().chain(&self.outputs)
    }

    /// `findPortByUniqueName`, for one side, and among the options as well.
    pub fn port(&self, direction: PortDirection, name: &str) -> Option<&PortModel> {
        let option = || {
            let mut ports = self.options.iter().map(|option| &option.port);
            ports.find(|port| direction == PortDirection::Input && port.key.name == name)
        };
        self.ports(direction).get(name).or_else(option)
    }

    /// `getNodeOptions`.
    pub fn options(&self) -> &[NodeOption] {
        &self.options
    }

    /// `getNodeOptionById`.
    pub fn option(&self, id: &str) -> Option<&NodeOption> {
        self.options.iter().find(|option| option.id == id)
    }

    /// Which port holds the value of the option `id`.
    pub fn option_key(&self, id: &str) -> PortKey {
        PortKey::input(self.uid, format!("{OPTION_PREFIX}{id}"))
    }

    /// `getInputConstantsById().get(name)`.
    pub fn constant(&self, name: &str) -> Option<&Constant> {
        self.constants.get(name)
    }

    /// `getNodeWidth`.
    pub fn node_width(&self) -> f32 {
        self.kind.node_type().map_or(0.0, |n| n.node.node_width())
    }

    /// `getMinWidth` — the width it cannot be narrower than, by its class or by the user's wish.
    pub fn min_width(&self) -> f32 {
        self.settings.min_width.max(self.node_width())
    }

    /// `PortModel.isExpanded`.
    pub fn is_expanded(&self, direction: PortDirection, name: &str) -> bool {
        self.expanded.contains(&(direction, name.to_string()))
    }

    /// `areAncestorsExpanded` — whether nothing `port` is a part of is folded.
    pub fn are_ancestors_expanded(&self, port: &PortModel) -> bool {
        let ports = self.ports(port.key.direction);
        let mut parent = port.parent.as_deref();
        while let Some(port) = parent.and_then(|name| ports.get(name)) {
            if !self.is_expanded(port.key.direction, &port.key.name) {
                return false;
            }
            parent = port.parent.as_deref();
        }
        true
    }

    /// Put back what a node with these capabilities cannot have changed.
    pub(super) fn restrain(&self, capabilities: Capabilities, settings: &mut NodeSettings) {
        let before = &self.settings;
        if !capabilities.has(Capabilities::MOVABLE) {
            settings.position = before.position;
        }
        if !capabilities.has(Capabilities::COLLAPSIBLE) {
            settings.collapsed = before.collapsed;
        }
        if !capabilities.has(Capabilities::DISABLEABLE) {
            settings.state = before.state;
        }
        if !capabilities.has(Capabilities::RESIZABLE) {
            settings.min_width = before.min_width;
        } else if settings.min_width != before.min_width {
            settings.min_width = settings.min_width.max(self.node_width()).max(0.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant() -> NodeModel {
        let types = super::super::TypeHandles::with_builtins();
        NodeModel::new(NodeKind::Constant(Constant::new(TypeHandle::INT, &types)))
    }

    #[test]
    fn what_may_be_done_follows_the_kind() {
        type C = Capabilities;
        let portal = NodeKind::PortalEntry(Portal {
            declaration: Uuid::nil(),
            data_type: TypeHandle::FLOAT,
        });
        assert!(portal.capabilities().has(C::RENAMABLE.with(C::MOVABLE)));
        assert!(!portal.capabilities().has(C::RESIZABLE));
        assert!(!constant().capabilities.has(C::COLORABLE));
        let lost = NodeKind::Placeholder {
            saved: Map::new(),
            context: None,
        };
        assert_eq!(lost.capabilities(), C::PLACEHOLDER);
    }

    #[test]
    fn an_edit_is_held_to_the_capabilities() {
        let node = constant();
        let mut wish = NodeSettings {
            position: Vec2::ONE,
            min_width: -5.0,
            collapsed: true,
            ..node.settings.clone()
        };
        node.restrain(node.capabilities.without(Capabilities::MOVABLE), &mut wish);
        assert_eq!(wish.position, Vec2::ZERO, "it cannot be moved");
        assert!(wish.collapsed, "but it can be collapsed");
        assert_eq!(wish.min_width, 0.0);
        assert_eq!(wish.changes_since(&node.settings), ChangeHints::LAYOUT);
    }

    #[test]
    fn settings_load_with_what_they_lack() {
        let settings: NodeSettings = serde_json::from_value(serde_json::json!({
            "position": [3.0, 4.0], "elementColor": 7
        }))
        .unwrap();
        assert_eq!(settings.position, Vec2::new(3.0, 4.0));
        assert_eq!(settings.color, Some(7));
        assert!(settings.preview_expanded, "as a new node has it");
    }
}
