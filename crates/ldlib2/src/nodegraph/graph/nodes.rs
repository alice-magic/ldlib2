//! Adding, editing and deleting nodes, the blocks in them, the portals between them, and the widgets
//! behind them.
//!
//! **Deviations**, each where Java does something it does not mean to:
//!
//! - Whether subgraph nodes are allowed is asked of `allowSubgraphCreation`. `createNode` asks
//!   `allowPortalCreation`.
//! - `canRevertToWire` asks for the exit portals of either end. An exit is asked for its entries here.
//! - Deleting one of two nodes that show the same local subgraph leaves the graph to the other.
//! - A wire portal is named after the title of the node it is made for. Java takes the name, which a
//!   user's node does not have.

use std::collections::HashMap;

use glam::Vec2;
use serde_json::Value;
use uuid::Uuid;

use super::define::PORTAL_PORT;
use super::store::Store;
use super::{ElementRef, ElementsByType, GraphError, GraphModel};
use crate::nodegraph::element::{
    Capabilities, ChangeHints, DeclarationModel, Edited, ElementId, PlaceholderKind,
};
use crate::nodegraph::node::{NodeKind, NodeModel, NodeSettings, Portal, SubgraphTarget};
use crate::nodegraph::port::{PortDirection, PortKey};
use crate::nodegraph::types::{Constant, TypeHandle};
use crate::nodegraph::widget::{PlacematModel, StickyNoteModel};
use crate::nodegraph::wire::WireSide;

/// Creating nodes.
impl GraphModel {
    /// `createNode` and `createNodeWithType` — add a node and define it.
    ///
    /// The long parameter list of Java's is the [`NodeModel`] itself: `NodeModel::new(kind)
    /// .at(position).with_uid(uid)`, with the initialization callback being whatever else is done to it
    /// before it is given away.
    pub fn add_node(&mut self, mut node: NodeModel) -> Result<Uuid, GraphError> {
        self.check(&node)?;
        if node.capabilities.has(Capabilities::NEEDS_CONTAINER) {
            return Err(GraphError::NeedsContainer);
        }
        if let NodeKind::Context { blocks, .. } = &mut node.kind {
            blocks.clear();
        }
        open_preview(&mut node);
        Ok(self.place_node(node))
    }

    /// `createNodeModel` — add a user's node by its class. `None` when the graph does not have the
    /// class, or it is a block.
    pub fn create_node(&mut self, class: &str, position: Vec2) -> Option<Uuid> {
        let class = self.node_type(class)?.clone();
        let node = NodeModel::new(NodeKind::of(class)).at(position);
        self.add_node(node).ok()
    }

    /// `createConstantNode`. `None` for a type without values.
    pub fn create_constant_node(
        &mut self,
        data_type: TypeHandle,
        value: Value,
        position: Vec2,
    ) -> Option<Uuid> {
        if !data_type.has_values() {
            return None;
        }
        let constant = Constant::new(data_type, self.graph.types()).with_default(value);
        let node = NodeModel::new(NodeKind::Constant(constant)).at(position);
        self.add_node(node).ok()
    }

    /// `createVariableNode`. `None` when there is no such variable.
    pub fn create_variable_node(&mut self, variable: Uuid, position: Vec2) -> Option<Uuid> {
        self.variables.get(variable)?;
        let kind = NodeKind::Variable {
            declaration: variable,
        };
        self.add_node(NodeModel::new(kind).at(position)).ok()
    }

    /// A node that shows another graph. `None` when this graph does not allow one.
    pub fn create_subgraph_node(
        &mut self,
        target: SubgraphTarget,
        name: &str,
        position: Vec2,
    ) -> Option<Uuid> {
        let ports = Vec::new();
        let node = NodeModel::new(NodeKind::Subgraph { target, ports });
        self.add_node(node.named(name).at(position)).ok()
    }

    /// `ContextNodeModel.insertBlock` — put a block into a context, at the end without an `index`.
    pub fn insert_block(
        &mut self,
        context: Uuid,
        class: &str,
        index: Option<usize>,
    ) -> Result<Uuid, GraphError> {
        let block = self.node_type(class).cloned();
        let class = self.nodes.get(context).and_then(|n| n.kind.node_type());
        let (Some(block), Some(class)) = (block, class) else {
            return Err(GraphError::BlockNotAccepted);
        };
        if !class.accepts_block(&block) {
            return Err(GraphError::BlockNotAccepted);
        }
        let mut node = NodeModel::new(NodeKind::Block {
            node: block,
            context: Some(context),
        });
        open_preview(&mut node);
        let uid = node.uid;
        if let Some(blocks) = self.blocks_mut(context) {
            let index = index.unwrap_or(blocks.len()).min(blocks.len());
            blocks.insert(index, uid);
        }
        self.note_changed(ElementId::Model(context), ChangeHints::GRAPH_TOPOLOGY);
        Ok(self.place_node(node))
    }

    /// `ContextNodeModel.getSupportBlockClasses` — the names of the blocks a context takes.
    pub fn support_blocks(&self, context: Uuid) -> Vec<&str> {
        let class = self.nodes.get(context).and_then(|n| n.kind.node_type());
        let nodes = self.graph.support_nodes().iter();
        let blocks = nodes.filter(|n| class.is_some_and(|class| class.accepts_block(n)));
        blocks.map(|block| block.name.as_str()).collect()
    }

    /// `moveBlock` — to another place in its context. False when it is no block, or there is no such
    /// place.
    pub fn move_block(&mut self, block: Uuid, index: usize) -> bool {
        let context = self.nodes.get(block).and_then(|n| n.kind.context());
        let Some((context, blocks)) = context.and_then(|c| Some((c, self.blocks_mut(c)?))) else {
            return false;
        };
        let Some(from) = blocks.iter().position(|uid| *uid == block) else {
            return false;
        };
        if index >= blocks.len() || index == from {
            return false;
        }
        blocks.remove(from);
        blocks.insert(index, block);
        self.note_changed(ElementId::Model(context), ChangeHints::GRAPH_TOPOLOGY);
        true
    }

    fn blocks_mut(&mut self, context: Uuid) -> Option<&mut Vec<Uuid>> {
        match &mut self.nodes.get_mut(context)?.kind {
            NodeKind::Context { blocks, .. } => Some(blocks),
            _ => None,
        }
    }

    /// Whether the graph can have such a node.
    pub(super) fn check(&self, node: &NodeModel) -> Result<(), GraphError> {
        if node.kind.portal().is_some() && !self.graph.allow_portal_creation() {
            return Err(GraphError::PortalsDisabled);
        }
        let is_subgraph = matches!(node.kind, NodeKind::Subgraph { .. });
        if is_subgraph && !self.graph.allow_subgraph_creation() {
            return Err(GraphError::SubgraphsDisabled);
        }
        if self.element(node.uid).is_some() {
            return Err(GraphError::DuplicateUid);
        }
        if self.awaits_declaration(node) {
            return Err(GraphError::UnknownDeclaration);
        }
        Ok(())
    }

    /// `addNode`, and `registerBlockNode`: a block is the business of its context, and is not
    /// announced.
    pub(super) fn place_node(&mut self, node: NodeModel) -> Uuid {
        let uid = node.uid;
        if node.kind.context().is_none() {
            self.note_new(ElementId::Model(uid));
        }
        if node.kind.has_preview() {
            self.note_new(ElementId::Preview(uid));
        }
        self.nodes.insert(uid, node);
        self.define_node(uid);
        uid
    }
}

/// `onCreateNode` — a new node's preview is as open as its class wants it.
fn open_preview(node: &mut NodeModel) {
    if let Some(class) = node.kind.node_type().filter(|_| node.kind.has_preview()) {
        node.settings.preview_expanded = class.node.is_preview_expanded_by_default();
    }
}

/// Changing elements.
impl GraphModel {
    /// The setters of `AbstractNodeModel` — hand out the node's settings, and see what is different.
    ///
    /// What the node's capabilities do not allow is put back. False when nothing changed, and for a
    /// placeholder, which is kept as it was found.
    pub fn edit_node(&mut self, uid: Uuid, edit: impl FnOnce(&mut NodeSettings)) -> bool {
        let capabilities = self.capabilities(uid);
        let node = self.nodes.get_mut(uid);
        let is_known = |node: &&mut NodeModel| !matches!(node.kind, NodeKind::Placeholder { .. });
        let Some(node) = node.filter(is_known) else {
            return false;
        };
        let mut after = node.settings.clone();
        edit(&mut after);
        node.restrain(capabilities, &mut after);
        if after == node.settings {
            return false;
        }
        let hints = after.changes_since(&node.settings);
        let folded = after.preview_expanded != node.settings.preview_expanded;
        let has_preview = node.kind.has_preview();
        node.settings = after;
        self.note_changed(ElementId::Model(uid), hints);
        if folded {
            let hints = ChangeHints::DATA.when(has_preview);
            self.note_changed(ElementId::Preview(uid), hints);
            // It is saved with the node even if there is no preview now.
            self.is_dirty = true;
        }
        true
    }

    /// The setters of `PlacematModel`. False when nothing changed.
    pub fn edit_placemat(&mut self, uid: Uuid, edit: impl FnOnce(&mut PlacematModel)) -> bool {
        let hints = edited(&mut self.placemats, uid, edit);
        self.note_edit(uid, hints)
    }

    /// The setters of `StickyNoteModel`. False when nothing changed.
    pub fn edit_sticky_note(&mut self, uid: Uuid, edit: impl FnOnce(&mut StickyNoteModel)) -> bool {
        let hints = edited(&mut self.sticky_notes, uid, edit);
        self.note_edit(uid, hints)
    }

    fn note_edit(&mut self, uid: Uuid, hints: ChangeHints) -> bool {
        self.note_changed(ElementId::Model(uid), hints);
        !hints.is_empty()
    }

    /// `IMovable.getPosition`. `None` for an element that is not somewhere.
    pub fn position(&self, uid: Uuid) -> Option<Vec2> {
        match self.element(uid)? {
            ElementRef::Node(node) => Some(node.settings.position),
            ElementRef::Placemat(placemat) => Some(placemat.position),
            ElementRef::StickyNote(note) => Some(note.position),
            ElementRef::ReroutePoint(point) => Some(point.position),
            _ => None,
        }
    }

    /// `IMovable.setPosition`. False when it did not move: it is there, cannot be moved, or is nowhere.
    pub fn set_position(&mut self, uid: Uuid, position: Vec2) -> bool {
        match self.element(uid) {
            Some(ElementRef::Node(_)) => self.edit_node(uid, |node| node.position = position),
            Some(ElementRef::Placemat(_)) => self.edit_placemat(uid, |mat| mat.position = position),
            Some(ElementRef::StickyNote(_)) => {
                self.edit_sticky_note(uid, |note| note.position = position)
            }
            Some(ElementRef::ReroutePoint(_)) if self.can(uid, Capabilities::MOVABLE) => {
                let point = self.reroute_points.get_mut(uid);
                let Some(point) = point.filter(|point| point.position != position) else {
                    return false;
                };
                point.position = position;
                self.note_edit(uid, ChangeHints::LAYOUT)
            }
            _ => false,
        }
    }

    /// `IMovable.move`.
    pub fn move_by(&mut self, uid: Uuid, delta: Vec2) -> bool {
        let position = self.position(uid);
        position.is_some_and(|position| self.set_position(uid, position + delta))
    }

    /// `IHasName.setName`. The name of a portal is what its ends share, so naming one names all. False
    /// when nothing changed.
    pub fn rename(&mut self, uid: Uuid, name: &str) -> bool {
        match self.element(uid) {
            Some(ElementRef::Node(node)) => match node.kind.portal() {
                Some(portal) => self.rename(portal.declaration, name),
                None => self.edit_node(uid, |node| node.name = name.into()),
            },
            Some(ElementRef::Variable(_)) => self.edit_variable(uid, |v| v.name = name.into()),
            Some(ElementRef::Placemat(_)) => self.edit_placemat(uid, |mat| mat.name = name.into()),
            Some(ElementRef::Portal(_)) => {
                let portal = self.portals.get_mut(uid).filter(|p| p.name != name);
                let Some(portal) = portal else {
                    return false;
                };
                portal.name = name.into();
                for node in self.references(uid) {
                    self.note_changed(ElementId::Model(node), ChangeHints::DATA);
                }
                self.note_edit(uid, ChangeHints::DATA)
            }
            Some(ElementRef::Group(_)) => {
                let group = self.groups.get_mut(uid).filter(|g| g.name != name);
                let Some(group) = group else {
                    return false;
                };
                group.name = name.into();
                self.note_edit(uid, ChangeHints::DATA)
            }
            _ => false,
        }
    }

    /// `IHasElementColor.setColor`, and with `None`, `resetColor`. False when nothing changed.
    pub fn set_color(&mut self, uid: Uuid, color: Option<i32>) -> bool {
        match self.element(uid) {
            Some(ElementRef::Node(_)) => self.edit_node(uid, |node| node.color = color),
            Some(ElementRef::Placemat(_)) => self.edit_placemat(uid, |mat| mat.color = color),
            Some(ElementRef::StickyNote(_)) => {
                self.edit_sticky_note(uid, |note| note.color = color)
            }
            _ => false,
        }
    }

    /// `setCapability`, for all of them at once. They are not saved. False when there is no such
    /// element, or it is a placeholder.
    pub fn set_capabilities(&mut self, uid: Uuid, capabilities: Capabilities) -> bool {
        let slot = if let Some(node) = self.nodes.get_mut(uid) {
            &mut node.capabilities
        } else if let Some(wire) = self.wires.get_mut(uid) {
            &mut wire.capabilities
        } else if let Some(point) = self.reroute_points.get_mut(uid) {
            &mut point.capabilities
        } else if let Some(variable) = self.variables.get_mut(uid) {
            &mut variable.capabilities
        } else if let Some(portal) = self.portals.get_mut(uid) {
            &mut portal.capabilities
        } else if let Some(group) = self.groups.get_mut(uid) {
            &mut group.capabilities
        } else if let Some(placemat) = self.placemats.get_mut(uid) {
            &mut placemat.capabilities
        } else if let Some(note) = self.sticky_notes.get_mut(uid) {
            &mut note.capabilities
        } else {
            return false;
        };
        *slot = capabilities;
        true
    }

    /// `ConstantNodeModel.setConstantValue`. False when it is no constant, or its type cannot hold
    /// `value`.
    pub fn set_constant_value(&mut self, node: Uuid, value: &Value) -> bool {
        let graph = self.graph.clone();
        let Some(NodeKind::Constant(constant)) = self.nodes.get_mut(node).map(|n| &mut n.kind)
        else {
            return false;
        };
        let before = constant.value.clone();
        let is_held = constant.try_set(value, graph.types());
        let hints = ChangeHints::DATA.when(constant.value != before);
        self.note_changed(ElementId::Model(node), hints);
        is_held
    }

    /// `createPlacemat`.
    pub fn create_placemat(&mut self, name: &str, position: Vec2, size: Vec2) -> Uuid {
        self.add_placemat(PlacematModel {
            name: name.into(),
            position,
            size,
            ..PlacematModel::default()
        })
    }

    pub(super) fn add_placemat(&mut self, placemat: PlacematModel) -> Uuid {
        let uid = placemat.uid;
        self.placemats.insert(uid, placemat);
        self.note_new(ElementId::Model(uid));
        uid
    }

    /// `createStickyNote`.
    pub fn create_sticky_note(&mut self, position: Vec2) -> Uuid {
        self.add_sticky_note(StickyNoteModel {
            position,
            ..StickyNoteModel::default()
        })
    }

    pub(super) fn add_sticky_note(&mut self, note: StickyNoteModel) -> Uuid {
        let uid = note.uid;
        self.sticky_notes.insert(uid, note);
        self.note_new(ElementId::Model(uid));
        uid
    }

    /// `PlacematModel.getContainedNodes`. `size` is how large a node was drawn; one it does not know is
    /// on the mat when its corner is.
    pub fn contained_nodes(
        &self,
        placemat: Uuid,
        size: &dyn Fn(Uuid) -> Option<Vec2>,
    ) -> Vec<Uuid> {
        let Some(mat) = self.placemats.get(placemat) else {
            return Vec::new();
        };
        let on_it = |node: &&NodeModel| mat.contains(node.settings.position, size(node.uid));
        self.nodes().filter(on_it).map(|node| node.uid).collect()
    }
}

/// Edit one item of `store`, and say what that did.
pub(super) fn edited<T: Edited>(
    store: &mut Store<T>,
    uid: Uuid,
    edit: impl FnOnce(&mut T),
) -> ChangeHints {
    let Some(item) = store.get_mut(uid) else {
        return ChangeHints::NONE;
    };
    let before = item.clone();
    edit(item);
    item.restrain(&before);
    item.changes_since(&before)
}

/// `region Portal Declaration` — a wire cut in two, with a portal at each end of the gap.
impl GraphModel {
    /// `findReferencesInGraph` — the nodes that stand for a variable or a portal.
    pub fn references(&self, declaration: Uuid) -> Vec<Uuid> {
        let refers = |node: &&NodeModel| node.kind.declaration() == Some(declaration);
        let nodes = self.nodes.iter().filter(refers);
        nodes.map(|node| node.uid).collect()
    }

    /// `getEntryPortals`.
    pub fn entry_portals(&self, declaration: Uuid) -> Vec<Uuid> {
        self.portal_nodes(declaration, PortDirection::Input)
    }

    /// `getExitPortals`.
    pub fn exit_portals(&self, declaration: Uuid) -> Vec<Uuid> {
        self.portal_nodes(declaration, PortDirection::Output)
    }

    fn portal_nodes(&self, declaration: Uuid, side: PortDirection) -> Vec<Uuid> {
        let nodes = self.nodes.iter().filter(|node| match &node.kind {
            NodeKind::PortalEntry(portal) => {
                side == PortDirection::Input && portal.declaration == declaration
            }
            NodeKind::PortalExit(portal) => {
                side == PortDirection::Output && portal.declaration == declaration
            }
            _ => false,
        });
        nodes.map(|node| node.uid).collect()
    }

    /// `canCreateOppositePortal` — an entry can have any number of exits, but an exit only one entry.
    pub fn can_create_opposite_portal(&self, portal: Uuid) -> bool {
        match self.nodes.get(portal).map(|node| &node.kind) {
            Some(NodeKind::PortalEntry(_)) => true,
            Some(NodeKind::PortalExit(portal)) => self.entry_portals(portal.declaration).is_empty(),
            _ => false,
        }
    }

    /// `canHaveAnotherPortalWithSameDirectionAndDeclaration`.
    pub fn can_have_another_portal(&self, portal: Uuid) -> bool {
        let node = self.nodes.get(portal);
        node.is_some_and(|node| matches!(node.kind, NodeKind::PortalExit(_)))
    }

    /// `canRevertToWire` — whether both sides of the gap are connected to something.
    pub fn can_revert_to_wire(&self, portal: Uuid) -> bool {
        let far_side = match self.nodes.get(portal).map(|node| &node.kind) {
            Some(NodeKind::PortalEntry(portal)) => self.exit_portals(portal.declaration),
            Some(NodeKind::PortalExit(portal)) => self.entry_portals(portal.declaration),
            _ => return false,
        };
        let has_wires = |uid: Uuid| !self.connected_wires(uid).is_empty();
        has_wires(portal) && far_side.into_iter().any(has_wires)
    }

    /// `createGraphPortalDeclaration`. `None` when the graph has no portals.
    pub fn create_portal_declaration(&mut self, name: &str) -> Option<Uuid> {
        let allowed = self.graph.allow_portal_creation();
        allowed.then(|| self.add_portal_declaration(DeclarationModel::new(name)))
    }

    /// `addPortal`. Nodes that were waiting for it get their ports back.
    pub(super) fn add_portal_declaration(&mut self, portal: DeclarationModel) -> Uuid {
        let uid = portal.uid;
        self.portals.insert(uid, portal);
        self.note_new(ElementId::Model(uid));
        if self.placeholders.remove(uid).is_some() {
            for node in self.references(uid) {
                self.define_node(node);
            }
        }
        uid
    }

    /// `createWirePortalNode`. `side` is the side its port is on: an input for an entry.
    pub fn create_portal_node(
        &mut self,
        side: PortDirection,
        declaration: Uuid,
        data_type: TypeHandle,
        position: Vec2,
    ) -> Option<Uuid> {
        let portal = Portal {
            declaration,
            data_type,
        };
        let kind = match side {
            PortDirection::Input => NodeKind::PortalEntry(portal),
            PortDirection::Output => NodeKind::PortalExit(portal),
        };
        self.add_node(NodeModel::new(kind).at(position)).ok()
    }

    /// `createEntryPortalFromPort` and `createExitPortalToPort` — the portal that takes the place of
    /// what `port` is connected to. It is as far below `position` as the port is down its node.
    fn create_portal_for(
        &mut self,
        port: &PortKey,
        position: Vec2,
        port_height: f32,
        declaration: Uuid,
    ) -> Option<Uuid> {
        let model = self.nodes.get(port.node)?.ports(port.direction);
        let index = model.index_of(&port.name).unwrap_or_default();
        let data_type = model.get(&port.name)?.data_type.clone();
        let position = position + Vec2::new(0.0, index as f32 * port_height);
        self.create_portal_node(port.direction.opposite(), declaration, data_type, position)
    }

    /// `createPortalsFromWire` — cut a wire. Returns the entry and the exit.
    ///
    /// `entries` remembers the entry made for each output, so that cutting several wires from one makes
    /// one entry. Java has a second map for the exits, which it fills under the wrong port and never
    /// reads.
    ///
    /// `None`, with nothing changed, when the graph has no portals, there is no such wire, or it ends at
    /// a missing port.
    pub fn create_portals_from_wire(
        &mut self,
        wire: Uuid,
        entry_position: Vec2,
        exit_position: Vec2,
        port_height: f32,
        entries: &mut HashMap<PortKey, Uuid>,
    ) -> Option<(Uuid, Uuid)> {
        let model = self.wires.get(wire)?.clone();
        // Before anything is cut: there has to be something to say about what passes through.
        let real = |key| self.port(key).is_some_and(|port| !port.is_missing());
        if !self.graph.allow_portal_creation() || !real(&model.from) || !real(&model.to) {
            return None;
        }
        let is_there = |entry: &&Uuid| {
            let node = self.nodes.get(**entry);
            node.is_some_and(|node| matches!(node.kind, NodeKind::PortalEntry(_)))
        };
        let entry = match entries.get(&model.from).filter(is_there).copied() {
            Some(entry) => {
                self.drop_wires(&[wire]);
                entry
            }
            None => {
                let node = self.title(model.from.node).unwrap_or_default();
                let name = format!("{node} - {}", model.from.name);
                let declaration = self.create_portal_declaration(&name)?;
                let from = &model.from;
                let entry =
                    self.create_portal_for(from, entry_position, port_height, declaration)?;
                let input = PortKey::input(entry, PORTAL_PORT);
                self.set_wire_port(wire, WireSide::To, &input);
                entries.insert(model.from.clone(), entry);
                entry
            }
        };
        let declaration = self.nodes.get(entry)?.kind.declaration()?;
        let exit = self.create_portal_for(&model.to, exit_position, port_height, declaration)?;
        self.create_wire(&PortKey::output(exit, PORTAL_PORT), &model.to)?;
        Some((entry, exit))
    }
}

/// Deleting.
impl GraphModel {
    /// `deleteElements` — whatever is among `uids`, what is in it, and what cannot be without it. What
    /// is not [deletable](Capabilities::DELETABLE) stays.
    pub fn delete_elements(&mut self, uids: &[Uuid]) {
        let mut elements = ElementsByType::of(self, uids);
        // What stays keeps what it needs.
        let goes = |uid: &Uuid| self.can(*uid, Capabilities::DELETABLE);
        for variable in elements.variables.iter().filter(|uid| goes(uid)) {
            elements.nodes.extend(self.references(*variable));
        }
        for node in elements.nodes.iter().filter(|uid| goes(uid)) {
            elements.wires.extend(self.connected_wires(*node));
        }
        for list in [&mut elements.nodes, &mut elements.wires] {
            let mut seen = std::collections::HashSet::new();
            list.retain(|uid| seen.insert(*uid));
        }
        self.graph.clone().on_elements_deleting(&elements);

        self.delete_variables(&elements.variables);
        self.delete_groups(&elements.groups);
        for uid in elements.sticky_notes {
            if self.can(uid, Capabilities::DELETABLE) {
                self.sticky_notes.remove(uid);
                self.note_deleted(ElementId::Model(uid));
            }
        }
        for uid in elements.placemats {
            if self.can(uid, Capabilities::DELETABLE) {
                self.placemats.remove(uid);
                self.note_deleted(ElementId::Model(uid));
            }
        }
        for uid in elements.placeholders {
            self.delete_placeholder(uid);
        }
        // A point goes before the wires, which would take it along.
        self.delete_reroute_points(&elements.reroute_points);
        self.delete_wires(&elements.wires);
        self.delete_nodes(&elements.nodes);
    }

    /// `removePlaceholder` — give up on what is missing, and with it on the nodes that need it.
    fn delete_placeholder(&mut self, uid: Uuid) {
        let Some(placeholder) = self.placeholders.remove(uid) else {
            return;
        };
        self.note_deleted(ElementId::Model(uid));
        if placeholder.kind == PlaceholderKind::Variable {
            self.take_out_of_group(uid);
        }
        let nodes = self.references(uid);
        self.delete_nodes(&nodes);
    }

    /// `deleteNodes`, always with their wires, and with the portal declarations nobody refers to any
    /// more: Java can leave either, and has no caller that does.
    pub fn delete_nodes(&mut self, nodes: &[Uuid]) {
        for uid in nodes {
            if self.can(*uid, Capabilities::DELETABLE) {
                self.delete_node(*uid);
            }
        }
    }

    fn delete_node(&mut self, uid: Uuid) {
        let Some(node) = self.nodes.get(uid) else {
            return;
        };
        for block in node.kind.blocks().to_vec() {
            self.delete_node(block);
        }
        let wires = self.connected_wires(uid);
        self.drop_wires(&wires);
        let Some(node) = self.nodes.remove(uid) else {
            return;
        };
        if node.kind.has_preview() {
            self.note_deleted(ElementId::Preview(uid));
        }
        match node.kind.context() {
            Some(context) => {
                if let Some(blocks) = self.blocks_mut(context) {
                    blocks.retain(|block| *block != uid);
                }
                self.note_changed(ElementId::Model(context), ChangeHints::GRAPH_TOPOLOGY);
            }
            None => self.note_deleted(ElementId::Model(uid)),
        }
        if let Some(portal) = node.kind.portal() {
            self.release_portal(portal.declaration);
        }
        if let NodeKind::Subgraph {
            target: SubgraphTarget::Local(subgraph),
            ..
        } = node.kind
        {
            self.release_subgraph(subgraph);
        }
    }

    /// Delete a portal declaration that has no nodes left.
    fn release_portal(&mut self, declaration: Uuid) {
        if self.references(declaration).is_empty()
            && (self.portals.remove(declaration).is_some()
                || self.placeholders.remove(declaration).is_some())
        {
            self.note_deleted(ElementId::Model(declaration));
        }
    }
}
