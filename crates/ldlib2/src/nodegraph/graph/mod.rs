//! `graph/` — the graph.
//!
//! [`GraphModel`] is the only thing here that changes. Everything else is a value it holds, and is
//! reached through it: elements are read with a borrow, and changed by a method that names them by
//! uid. That is what lets a change be noticed in one place. Java has some seventy setters that each
//! compare, assign, look for the graph and tell it; here [`edit_node`](GraphModel::edit_node) and its
//! like hand out the value, see what became of it, and work out the
//! [`ChangeHints`].
//!
//! # `GraphModel` and `CustomGraphModelImpl`
//!
//! Java's `GraphModel` is abstract over what a graph allows, `CustomGraphModelImpl` is the only class
//! under it, and forwards every question to a `Graph`. So the questions are the trait [`Graph`], and
//! the two models are one struct that has one.
//!
//! # What it is split into
//!
//! | File | What it does |
//! |---|---|
//! | here | holds the elements, and answers what they are |
//! | `define` | gives a node its ports and their values |
//! | `nodes` | adds, edits and deletes nodes, blocks, portals and widgets |
//! | `blackboard` | the same for variables and groups |
//! | `wires` | the same for wires and reroute points, and what is connected to what |
//! | `subgraph` | graphs in graphs, and making one out of a selection |
//! | `save` | [`PersistedSerializable`](crate::syncdata::PersistedSerializable) |
//! | `copy` | copy and paste |
//! | `configure` | the rows that edit the values in it |

mod blackboard;
mod change;
mod configure;
mod copy;
mod define;
mod nodes;
mod save;
mod store;
mod subgraph;
#[cfg(test)]
mod tests;
mod wires;

pub use change::{ElementsByType, GraphChangeDescription, GraphLogger, LogEntry, LogLevel};
pub use configure::ElementConfigurator;
pub(in crate::nodegraph) use configure::value_row;
pub use copy::PasteResult;

use std::fmt;
use std::rc::Rc;

use serde_json::Value;
use uuid::Uuid;

use super::definition::{NodeType, SubPort};
use super::element::{
    Capabilities, ChangeHints, ContextualMenuItem, DeclarationModel, ElementId, Placeholder,
};
use super::node::NodeModel;
use super::port::PortModel;
use super::types::{TypeHandle, TypeHandles};
use super::variable::{GroupModel, VariableDeclarationModel, VariableKind};
use super::widget::{PlacematModel, StickyNoteModel};
use super::wire::{PortWireIndex, WireModel, WireReroutePointModel};
use store::Store;

/// `api/graph/Graph` — a kind of graph: what may be in it, and by which rules.
///
/// Every method but the first three has the default Java's has.
pub trait Graph {
    /// The class name. A subgraph is saved with it.
    fn name(&self) -> &str;

    /// `getSupportNodes`.
    fn support_nodes(&self) -> &[NodeType];

    /// The types, which are global in Java.
    fn types(&self) -> &TypeHandles;

    /// `getSupportTypes`. `None` for whatever the ports of [`support_nodes`](Self::support_nodes)
    /// have, see [`GraphModel::support_types`].
    fn support_types(&self) -> Option<Vec<TypeHandle>> {
        None
    }

    /// `getLibrarySupportNodes` — the nodes on offer to the user.
    fn library_support_nodes(&self) -> &[NodeType] {
        self.support_nodes()
    }

    /// `getLibrarySupportTypes` — the types a constant node is on offer for. `None` for the supported
    /// ones that a value can be written of.
    fn library_support_types(&self) -> Option<Vec<TypeHandle>> {
        None
    }

    /// `getVariableSupportTypes`. `None` for the supported ones.
    fn variable_support_types(&self) -> Option<Vec<TypeHandle>> {
        None
    }

    /// `getSupportedSubgraphVariableKinds` — what a variable can be to a graph this one is in.
    fn subgraph_variable_kinds(&self) -> &[VariableKind] {
        &[VariableKind::Input, VariableKind::Output]
    }

    /// The other kinds of graph that may be a subgraph of this. It is `acceptsSubgraphGraph`, and
    /// `Class.forName` for the ones it accepts. A graph always accepts its own kind.
    fn subgraph_types(&self) -> Vec<Rc<dyn Graph>> {
        Vec::new()
    }

    /// `isStateMachineGraph`.
    fn is_state_machine_graph(&self) -> bool {
        false
    }

    /// `isContainerGraph`. Such a graph has no inputs or outputs, and is no subgraph.
    fn is_container_graph(&self) -> bool {
        false
    }

    /// `allowPortalCreation`.
    fn allow_portal_creation(&self) -> bool {
        true
    }

    /// `allowSubgraphCreation`.
    fn allow_subgraph_creation(&self) -> bool {
        !self.is_state_machine_graph()
    }

    /// `allowExposedVariableCreation`.
    fn allow_exposed_variable_creation(&self) -> bool {
        true
    }

    /// `hideConnectedPortsEditor` — whether an input's value is not edited while a wire brings one.
    fn hide_connected_ports_editor(&self) -> bool {
        true
    }

    /// `showVerticalPortConfigurator` — whether the value of a [vertical](super::PortOrientation)
    /// input can be edited.
    fn show_vertical_port_configurator(&self) -> bool {
        false
    }

    /// `canAssignTo` — whether what `source` gives may go into `destination`.
    fn can_assign_to(&self, destination: &PortModel, source: &PortModel) -> bool {
        self.types()
            .is_assignable(&destination.data_type, &source.data_type)
    }

    /// `adaptConstantValue` — `value` for a port that is of type `to` now, and was of another when it
    /// was written. `None` loses it.
    fn adapt_constant_value(&self, _value: &Value, _to: &TypeHandle) -> Option<Value> {
        None
    }

    /// `canExpandPort` — whether the parts of what `port` carries can be ports of their own.
    fn can_expand_port(&self, _port: &PortModel) -> bool {
        false
    }

    /// `onDefineSubPorts` — those parts. Unless it is `required`, nobody would see them, and the
    /// graph may save itself the trouble.
    fn define_sub_ports(&self, _port: &PortModel, _required: bool) -> Vec<SubPort> {
        Vec::new()
    }

    /// `variableDeclarationRequiresInitialization` — whether a new variable has a value to start with.
    fn variable_requires_initialization(&self, _variable: &VariableDeclarationModel) -> bool {
        true
    }

    /// `onElementsDeleting`.
    fn on_elements_deleting(&self, _elements: &ElementsByType) {}

    /// `onGraphChanged` — add to what [`GraphModel::diagnostics`] finds wrong.
    fn on_graph_changed(&self, _graph: &GraphModel, _logger: &mut GraphLogger) {}
}

/// `IGraphReferenceResolver` — loads the graph an
/// [`External`](super::SubgraphTarget::External) subgraph is at.
///
/// The path is whatever the node was made with. For a file among the assets that is a reference
/// [`AssetMounts::resolve`](crate::utils::assets::AssetMounts::resolve) finds.
///
/// It is asked each time a node that shows the graph is defined, so it should remember what it
/// loaded. A graph that is loading and refers to itself asks for itself; the resolver has to answer
/// `None` then, or it goes round for ever.
pub type GraphResolver = Rc<dyn Fn(&str) -> Option<Rc<GraphModel>>>;

/// Why something was not added. Java throws an `IllegalArgumentException`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphError {
    /// [`Graph::allow_portal_creation`] says no.
    PortalsDisabled,
    /// [`Graph::allow_subgraph_creation`] says no.
    SubgraphsDisabled,
    /// A block was added without a context.
    NeedsContainer,
    /// The node it was to go into is not in the graph, or takes no such block.
    BlockNotAccepted,
    /// Something in the graph has that uid.
    DuplicateUid,
    /// The variable or portal it refers to is not in the graph.
    UnknownDeclaration,
}

impl fmt::Display for GraphError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::PortalsDisabled => "wire portal creation is disabled",
            Self::SubgraphsDisabled => "subgraph node creation is disabled",
            Self::NeedsContainer => "the node needs a container",
            Self::BlockNotAccepted => "the block is not accepted by that context",
            Self::DuplicateUid => "an element with that uid exists",
            Self::UnknownDeclaration => "the node refers to a declaration the graph does not have",
        })
    }
}

impl std::error::Error for GraphError {}

/// Any element of a graph that has a uid of its own.
#[derive(Clone, Copy, Debug)]
pub enum ElementRef<'a> {
    /// A node, blocks included.
    Node(&'a NodeModel),
    /// A wire.
    Wire(&'a WireModel),
    /// A reroute point.
    ReroutePoint(&'a WireReroutePointModel),
    /// A variable.
    Variable(&'a VariableDeclarationModel),
    /// What the ends of a portal share.
    Portal(&'a DeclarationModel),
    /// A group or a section.
    Group(&'a GroupModel),
    /// A placemat.
    Placemat(&'a PlacematModel),
    /// A sticky note.
    StickyNote(&'a StickyNoteModel),
    /// Something that is not there.
    Placeholder(&'a Placeholder),
}

/// `GraphModel` and `CustomGraphModelImpl`. See [the module](self).
pub struct GraphModel {
    uid: Uuid,
    graph: Rc<dyn Graph>,
    nodes: Store<NodeModel>,
    wires: Store<WireModel>,
    reroute_points: Store<WireReroutePointModel>,
    variables: Store<VariableDeclarationModel>,
    portals: Store<DeclarationModel>,
    groups: Store<GroupModel>,
    placemats: Store<PlacematModel>,
    sticky_notes: Store<StickyNoteModel>,
    placeholders: Store<Placeholder>,
    local_subgraphs: Vec<GraphModel>,
    /// The saved form of local subgraphs of a kind that is not known.
    unread_subgraphs: Vec<Value>,
    resolver: Option<GraphResolver>,
    index: PortWireIndex,
    changes: GraphChangeDescription,
    log: GraphLogger,
    is_dirty: bool,
    /// Whether it was loaded since the graph around it last looked.
    was_loaded: bool,
}

impl fmt::Debug for GraphModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphModel")
            .field("uid", &self.uid)
            .field("graph", &self.graph.name())
            .field("nodes", &self.nodes.uids().len())
            .field("wires", &self.wires.uids().len())
            .finish_non_exhaustive()
    }
}

impl GraphModel {
    /// A graph of this kind, empty but for its section.
    pub fn new(graph: Rc<dyn Graph>) -> Self {
        let mut model = Self::empty(graph, Uuid::new_v4());
        model.default_section();
        model.settle();
        model
    }

    fn empty(graph: Rc<dyn Graph>, uid: Uuid) -> Self {
        Self {
            uid,
            graph,
            nodes: Store::default(),
            wires: Store::default(),
            reroute_points: Store::default(),
            variables: Store::default(),
            portals: Store::default(),
            groups: Store::default(),
            placemats: Store::default(),
            sticky_notes: Store::default(),
            placeholders: Store::default(),
            local_subgraphs: Vec::new(),
            unread_subgraphs: Vec::new(),
            resolver: None,
            index: PortWireIndex::default(),
            changes: GraphChangeDescription::default(),
            log: GraphLogger::default(),
            is_dirty: false,
            was_loaded: false,
        }
    }

    /// Forget what happened so far: the graph as it is now is the one to start from.
    fn settle(&mut self) {
        self.changes = GraphChangeDescription::default();
        self.is_dirty = false;
    }

    /// `getUid`.
    pub fn uid(&self) -> Uuid {
        self.uid
    }

    /// `getGraph`.
    pub fn graph(&self) -> &Rc<dyn Graph> {
        &self.graph
    }

    /// `getModel`, and with `is_some`, `hasModel`.
    pub fn element(&self, uid: Uuid) -> Option<ElementRef<'_>> {
        type E<'a> = ElementRef<'a>;
        let node = self.nodes.get(uid).map(E::Node);
        node.or_else(|| self.wires.get(uid).map(E::Wire))
            .or_else(|| self.variables.get(uid).map(E::Variable))
            .or_else(|| self.reroute_points.get(uid).map(E::ReroutePoint))
            .or_else(|| self.portals.get(uid).map(E::Portal))
            .or_else(|| self.groups.get(uid).map(E::Group))
            .or_else(|| self.placemats.get(uid).map(E::Placemat))
            .or_else(|| self.sticky_notes.get(uid).map(E::StickyNote))
            .or_else(|| self.placeholders.get(uid).map(E::Placeholder))
    }

    /// `getNodeModels` — the nodes on the canvas. A block is in its context instead.
    pub fn nodes(&self) -> impl Iterator<Item = &NodeModel> {
        let nodes = self.nodes.iter();
        nodes.filter(|node| node.kind.context().is_none())
    }

    /// A node or a block.
    pub fn node(&self, uid: Uuid) -> Option<&NodeModel> {
        self.nodes.get(uid)
    }

    /// `getWireModels`.
    pub fn wires(&self) -> impl Iterator<Item = &WireModel> {
        self.wires.iter()
    }

    /// One wire.
    pub fn wire(&self, uid: Uuid) -> Option<&WireModel> {
        self.wires.get(uid)
    }

    /// `getWireReroutePointModels`.
    pub fn reroute_points(&self) -> impl Iterator<Item = &WireReroutePointModel> {
        self.reroute_points.iter()
    }

    /// One reroute point.
    pub fn reroute_point(&self, uid: Uuid) -> Option<&WireReroutePointModel> {
        self.reroute_points.get(uid)
    }

    /// `getGraphVariableModels`.
    pub fn variables(&self) -> impl Iterator<Item = &VariableDeclarationModel> {
        self.variables.iter()
    }

    /// One variable.
    pub fn variable(&self, uid: Uuid) -> Option<&VariableDeclarationModel> {
        self.variables.get(uid)
    }

    /// `getPortalModels`.
    pub fn portals(&self) -> impl Iterator<Item = &DeclarationModel> {
        self.portals.iter()
    }

    /// `getSectionModels`.
    pub fn sections(&self) -> impl Iterator<Item = &GroupModel> {
        self.groups.iter().filter(|group| group.is_section)
    }

    /// One group or section.
    pub fn group(&self, uid: Uuid) -> Option<&GroupModel> {
        self.groups.get(uid)
    }

    /// `getPlacematModels`.
    pub fn placemats(&self) -> impl Iterator<Item = &PlacematModel> {
        self.placemats.iter()
    }

    /// `getStickyNoteModels`.
    pub fn sticky_notes(&self) -> impl Iterator<Item = &StickyNoteModel> {
        self.sticky_notes.iter()
    }

    /// `getPlaceholders`, less the nodes among them, which are in [`nodes`](Self::nodes).
    pub fn placeholders(&self) -> impl Iterator<Item = &Placeholder> {
        self.placeholders.iter()
    }

    /// `getCapabilities`. A node that refers to a declaration which is missing is as good as missing.
    pub fn capabilities(&self, uid: Uuid) -> Capabilities {
        match self.element(uid) {
            Some(ElementRef::Node(node)) if self.awaits_declaration(node) => {
                Capabilities::PLACEHOLDER
            }
            Some(ElementRef::Node(node)) => node.capabilities,
            Some(ElementRef::Wire(wire)) => wire.capabilities,
            Some(ElementRef::ReroutePoint(point)) => point.capabilities,
            Some(ElementRef::Variable(variable)) => variable.capabilities,
            Some(ElementRef::Portal(portal)) => portal.capabilities,
            Some(ElementRef::Group(group)) => group.capabilities,
            Some(ElementRef::Placemat(placemat)) => placemat.capabilities,
            Some(ElementRef::StickyNote(note)) => note.capabilities,
            Some(ElementRef::Placeholder(_)) => Capabilities::PLACEHOLDER,
            None => Capabilities::NONE,
        }
    }

    fn can(&self, uid: Uuid, capability: Capabilities) -> bool {
        self.capabilities(uid).has(capability)
    }

    fn awaits_declaration(&self, node: &NodeModel) -> bool {
        let missing = |uid| !self.variables.contains(uid) && !self.portals.contains(uid);
        node.kind.declaration().is_some_and(missing)
    }

    /// `getTitle` — what a node is called: the variable or portal it stands for, the title it was
    /// given, what its class is called, or else its name.
    pub fn title(&self, node: Uuid) -> Option<String> {
        let node = self.nodes.get(node)?;
        if let Some(uid) = node.kind.declaration() {
            let variable = self.variables.get(uid).map(|v| &v.name);
            let name = variable.or_else(|| self.portals.get(uid).map(|p| &p.name));
            return Some(name.cloned().unwrap_or_default());
        }
        let class = || node.kind.node_type().map(|n| n.node.display_name());
        let title = node.settings.title.clone().or_else(class);
        Some(title.unwrap_or_else(|| node.settings.name.clone()))
    }

    /// `getTitleTooltips` — what is shown over a node's title. For a variable, what that is for.
    pub fn title_tooltips(&self, node: Uuid) -> Vec<String> {
        let Some(model) = self.nodes.get(node) else {
            return Vec::new();
        };
        let first = model.settings.tooltip.clone().or_else(|| self.title(node));
        let variable = model.kind.declaration().and_then(|v| self.variables.get(v));
        let rest = variable.map(|v| v.custom_tooltips()).unwrap_or_default();
        first.into_iter().chain(rest).collect()
    }

    /// `getTooltips` of a port — its own, or else its title and type.
    pub fn port_tooltips(&self, port: &PortModel) -> Vec<String> {
        if !port.tooltips.is_empty() {
            return port.tooltips.clone();
        }
        let kind = self.graph.types().friendly_name(&port.data_type);
        vec![format!("{} ({kind})", port.title())]
    }

    /// `getContextualMenuItems`.
    pub fn contextual_menu_items(&self, uid: Uuid) -> Vec<ContextualMenuItem> {
        type Item = ContextualMenuItem;
        match self.element(uid) {
            Some(ElementRef::Node(_)) => [&Item::COMMON[..], &Item::NODE].concat(),
            Some(ElementRef::ReroutePoint(_)) => Item::REROUTE_POINT.to_vec(),
            Some(_) => Item::COMMON.to_vec(),
            None => Vec::new(),
        }
    }

    /// `getCurrentGraphChangeDescription`.
    pub fn changes(&self) -> &GraphChangeDescription {
        &self.changes
    }

    /// `flushChanges` — what happened since the last call.
    pub fn take_changes(&mut self) -> GraphChangeDescription {
        std::mem::take(&mut self.changes)
    }

    /// Whether the graph differs from how it was loaded or last [marked saved](Self::mark_saved). An undo
    /// has to go through a [`SavePoint`](crate::syncdata::SavePoint) for this to be so, as that of
    /// [`History`](crate::nodegraph::gui::history::History) does. `setGraphObjectDirty` is an empty
    /// `todo` in Java.
    pub fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Say that the graph was saved, and the graphs in it with it.
    pub fn mark_saved(&mut self) {
        for graph in &mut self.local_subgraphs {
            graph.mark_saved();
        }
        self.is_dirty = false;
    }

    /// `onGraphChanged` — everything that is wrong with the graph: what went wrong while loading and
    /// defining it, the ports it is missing, and what [`Graph::on_graph_changed`] has to say.
    pub fn diagnostics(&self) -> GraphLogger {
        let mut logger = self.log.clone();
        for node in self.nodes.iter() {
            for port in node.all_ports().filter(|port| port.is_missing()) {
                let title = self.title(node.uid).unwrap_or_default();
                let message = format!("Missing port {} on node {title}", port.title());
                let element = ElementId::Port(port.key.clone());
                logger.log(LogLevel::Error, message, Some(element));
            }
        }
        self.graph.on_graph_changed(self, &mut logger);
        logger
    }

    /// `getSupportTypes` — the types the graph has a use for.
    pub fn support_types(&self) -> Vec<TypeHandle> {
        let declared = self.graph.support_types();
        declared.unwrap_or_else(|| self.detect_supported_types())
    }

    /// `getLibrarySupportTypes`.
    pub fn library_support_types(&self) -> Vec<TypeHandle> {
        self.graph.library_support_types().unwrap_or_else(|| {
            let mut types = self.support_types();
            types.retain(|handle| self.graph.types().can_author_literal(handle));
            types
        })
    }

    /// `getVariableSupportTypes`.
    pub fn variable_support_types(&self) -> Vec<TypeHandle> {
        let declared = self.graph.variable_support_types();
        declared.unwrap_or_else(|| self.support_types())
    }

    /// `findNodeByClassName`.
    fn node_type(&self, name: &str) -> Option<&NodeType> {
        self.graph.support_nodes().iter().find(|n| n.name == name)
    }

    fn note_new(&mut self, id: ElementId) {
        self.touch(&id);
        self.changes.add_new(id);
    }

    fn note_deleted(&mut self, id: ElementId) {
        self.touch(&id);
        self.changes.add_deleted(id);
    }

    fn note_changed(&mut self, id: ElementId, hints: ChangeHints) {
        if !hints.is_empty() {
            self.touch(&id);
            self.changes.add_changed(id, hints);
        }
    }

    /// Ports are not saved, so one changing by itself makes no difference to the file.
    fn touch(&mut self, id: &ElementId) {
        self.is_dirty |= !matches!(id, ElementId::Port(_));
    }

    fn report(&mut self, level: LogLevel, message: impl Into<String>, uid: Uuid) {
        self.log.log(level, message, Some(ElementId::Model(uid)));
    }
}
