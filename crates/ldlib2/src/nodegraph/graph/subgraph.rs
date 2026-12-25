//! `region subgraph` — graphs inside graphs.
//!
//! A local subgraph belongs to the graph it is in, and does not know that graph. In Java it does, and
//! when one of its variables changes it reaches up and redefines the nodes that show it. Here
//! [`GraphModel::edit_local_subgraph`], which is the way in, compares what it shows and does that on
//! the way out.
//!
//! **Deviations.** Extracting a selection either takes all of it or does nothing. Java deletes what it
//! took out even if the subgraph refused some of it, and drops the wires it can make no variable for.
//! A local subgraph in the selection is copied, where Java moves it, so it has another uid afterwards.
//!
//! Extracting a selection with a context in it, Java does not count its blocks as
//! selected. A wire from one of them to another selected node gets a variable as well as being copied,
//! and one to a node outside is lost. Here a block is where its context is.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glam::Vec2;
use uuid::Uuid;

use super::{ElementRef, Graph, GraphModel, GraphResolver};
use crate::nodegraph::element::{Capabilities, ChangeHints, ElementId};
use crate::nodegraph::node::{NodeKind, SubgraphTarget};
use crate::nodegraph::port::{PortDirection, PortKey};
use crate::nodegraph::types::TypeHandle;
use crate::nodegraph::variable::{VariableCreationInfos, VariableKind, VariableScope};

/// How far the variables of an extracted graph are from the nodes they connect to.
const VARIABLE_DISTANCE: f32 = 80.0;

/// `CrossingWire` — a wire that a selection is cut off from the rest at.
struct Bridge {
    inside: PortKey,
    outside: PortKey,
    data_type: TypeHandle,
}

impl GraphModel {
    /// `getLocalSubGraphs`.
    pub fn local_subgraphs(&self) -> &[GraphModel] {
        &self.local_subgraphs
    }

    /// `findLocalSubgraphByUid`.
    pub fn local_subgraph(&self, uid: Uuid) -> Option<&GraphModel> {
        self.local_subgraphs.iter().find(|graph| graph.uid == uid)
    }

    /// `createLocalSubgraphInstance` — an empty graph to put into this one, of the same kind or of one
    /// it accepts. `None` for any other.
    pub fn create_local_subgraph(&self, class: Option<&str>) -> Option<GraphModel> {
        let class = class.unwrap_or_else(|| self.graph.name());
        self.subgraph_kind(class).map(GraphModel::new)
    }

    pub(super) fn subgraph_kind(&self, class: &str) -> Option<Rc<dyn Graph>> {
        if class == self.graph.name() {
            return Some(self.graph.clone());
        }
        let mut accepted = self.graph.subgraph_types().into_iter();
        accepted.find(|graph| graph.name() == class)
    }

    /// `addLocalSubgraph`. Returns its uid, a new one if another graph has it.
    pub fn add_local_subgraph(&mut self, mut subgraph: GraphModel) -> Uuid {
        if self.local_subgraph(subgraph.uid).is_some() {
            subgraph.uid = Uuid::new_v4();
        }
        subgraph.set_resolver(self.resolver.clone());
        let uid = subgraph.uid;
        self.local_subgraphs.push(subgraph);
        self.is_dirty = true;
        uid
    }

    /// Change a local subgraph. The nodes that show it follow, when `edit` changed the variables they
    /// have ports for.
    ///
    /// `None` when there is no such graph. One further in is reached by calling this again inside.
    pub fn edit_local_subgraph<R>(
        &mut self,
        uid: Uuid,
        edit: impl FnOnce(&mut GraphModel) -> R,
    ) -> Option<R> {
        let mut graphs = self.local_subgraphs.iter_mut();
        let subgraph = graphs.find(|graph| graph.uid == uid)?;
        let before = subgraph.exposed_variables();
        subgraph.was_loaded = false;
        let result = edit(subgraph);
        // Loading over it is an edit too. It takes the uid of the save, and thinks itself unchanged.
        subgraph.uid = uid;
        let shows_otherwise = subgraph.exposed_variables() != before;
        self.is_dirty |= subgraph.is_dirty || subgraph.was_loaded;
        if shows_otherwise {
            self.redefine_subgraph_nodes(|target| *target == SubgraphTarget::Local(uid));
        }
        Some(result)
    }

    /// `removeLocalSubgraph`, once no node shows it.
    pub(super) fn release_subgraph(&mut self, uid: Uuid) {
        let target = SubgraphTarget::Local(uid);
        if self.subgraph_nodes(|other| *other == target).is_empty() {
            self.local_subgraphs.retain(|graph| graph.uid != uid);
            let saved_uid = uid.to_string();
            self.unread_subgraphs
                .retain(|saved| saved.get("uid").and_then(|uid| uid.as_str()) != Some(&saved_uid));
        }
    }

    /// `SubgraphNodeModel.getSubgraphModel`, for either kind.
    pub fn with_subgraph<R>(
        &self,
        target: &SubgraphTarget,
        look: impl FnOnce(&GraphModel) -> R,
    ) -> Option<R> {
        match target {
            SubgraphTarget::Local(uid) => self.local_subgraph(*uid).map(look),
            SubgraphTarget::External(path) => {
                let graph = self.resolver.as_ref()?(path)?;
                Some(look(&graph))
            }
        }
    }

    /// `setReferenceResolver`, for the graphs in this one too. Nodes are not defined again, see
    /// [`update_subgraphs`](Self::update_subgraphs).
    pub fn set_resolver(&mut self, resolver: Option<GraphResolver>) {
        for graph in &mut self.local_subgraphs {
            graph.set_resolver(resolver.clone());
        }
        self.resolver = resolver;
    }

    /// `redefineSubgraphNodeModelsByPath` — the graph at `path` was saved. Whoever shows it follows,
    /// in the graphs in this one too.
    pub fn redefine_subgraph_nodes_at(&mut self, path: &str) {
        self.redefine_subgraph_nodes(
            |target| matches!(target, SubgraphTarget::External(other) if other == path),
        );
        for graph in &mut self.local_subgraphs {
            graph.redefine_subgraph_nodes_at(path);
        }
    }

    /// `updateSubGraphs` — look at every subgraph again.
    pub fn update_subgraphs(&mut self) {
        for graph in &mut self.local_subgraphs {
            graph.update_subgraphs();
        }
        self.redefine_subgraph_nodes(|_| true);
    }

    fn subgraph_nodes(&self, shows: impl Fn(&SubgraphTarget) -> bool) -> Vec<Uuid> {
        let nodes = self.nodes.iter().filter(|node| match &node.kind {
            NodeKind::Subgraph { target, .. } => shows(target),
            _ => false,
        });
        nodes.map(|node| node.uid).collect()
    }

    fn redefine_subgraph_nodes(&mut self, shows: impl Fn(&SubgraphTarget) -> bool) {
        for node in self.subgraph_nodes(shows) {
            self.define_node(node);
            self.note_changed(ElementId::Model(node), ChangeHints::GRAPH_TOPOLOGY);
        }
    }

    /// `extractSelectionToLocalSubgraph` — put nodes, placemats and notes into a subgraph, and a node
    /// for it in their place. Every wire that led out of the selection goes through a variable.
    ///
    /// Returns the new node. `None`, with nothing changed, when something would be lost or left behind:
    ///
    /// - the graph has no subgraphs, or there is nothing to extract;
    /// - an element cannot be copied or cannot be deleted, or a subgraph does not take it;
    /// - a placemat has a node on it that is not selected;
    /// - a wire leads out, and the graph has no variables for that direction, or both of its ports are
    ///   missing, and with them what type it is.
    pub fn extract_to_local_subgraph(&mut self, selection: &[Uuid]) -> Option<Uuid> {
        let is_movable = |uid: &Uuid| match self.element(*uid) {
            Some(ElementRef::Node(node)) => node.kind.context().is_none(),
            Some(ElementRef::Placemat(_) | ElementRef::StickyNote(_)) => true,
            _ => false,
        };
        let chosen: Vec<_> = selection.iter().copied().filter(is_movable).collect();
        let is_node = |uid: &&Uuid| self.nodes.contains(**uid);
        let nodes: Vec<_> = chosen.iter().filter(is_node).copied().collect();
        let needed = Capabilities::COPIABLE.with(Capabilities::DELETABLE);
        let mut on_mats = chosen
            .iter()
            .flat_map(|uid| self.contained_nodes(*uid, &|_| None));
        if chosen.is_empty()
            || !self.graph.allow_subgraph_creation()
            || !chosen.iter().all(|uid| self.can(*uid, needed))
            || on_mats.any(|node| !nodes.contains(&node))
        {
            return None;
        }
        // Of the nodes if there are any: the other things may be much larger.
        let middle = if nodes.is_empty() { &chosen } else { &nodes };
        let positions = middle.iter().filter_map(|uid| self.position(*uid));
        let center = positions.sum::<Vec2>() / middle.len() as f32;
        let bridges = self.bridges(&nodes)?;

        let mut inner = self.create_local_subgraph(None)?;
        inner.set_resolver(self.resolver.clone());
        let copied = self.copy_elements(&chosen);
        let pasted = inner.paste_elements(&copied, -center, &|_| true);
        if !pasted.skipped.is_empty() {
            return None;
        }
        let mut counts = HashMap::new();
        let mut outer_ends = Vec::new();
        for bridge in bridges {
            let count: &mut u32 = counts.entry(bridge.inside.direction).or_default();
            *count += 1;
            let (name, kind) = match bridge.inside.direction {
                PortDirection::Output => (format!("out{count}"), VariableKind::Output),
                PortDirection::Input => (format!("in{count}"), VariableKind::Input),
            };
            let variable = inner.create_variable(VariableCreationInfos {
                scope: VariableScope::Local,
                ..VariableCreationInfos::new(name, bridge.data_type, kind)
            })?;
            let node = *pasted.nodes.get(&bridge.inside.node)?;
            inner.connect_variable(
                variable,
                PortKey {
                    node,
                    ..bridge.inside
                },
            );
            outer_ends.push((variable, bridge.outside));
        }
        inner.settle_ports();

        // Nothing has changed here until now.
        let target = SubgraphTarget::Local(self.add_local_subgraph(inner));
        let node = self.create_subgraph_node(target, "Subgraph", center)?;
        for (variable, outside) in outer_ends {
            let direction = outside.direction.opposite();
            let port = PortKey::new(node, direction, variable.to_string());
            self.create_wire(&port, &outside);
        }
        self.delete_elements(&chosen);
        Some(node)
    }

    /// The wires with one end at `nodes` or their blocks. `None` when there can be no variable for one.
    fn bridges(&self, nodes: &[Uuid]) -> Option<Vec<Bridge>> {
        let selected = self.with_blocks(nodes);
        let kinds = self.graph.subgraph_variable_kinds();
        let mut bridges = Vec::new();
        for wire in self.wires.iter() {
            let from = selected.contains(&wire.from.node);
            let to = selected.contains(&wire.to.node);
            if from == to {
                continue;
            }
            let (inside, outside, kind) = if from {
                (&wire.from, &wire.to, VariableKind::Output)
            } else {
                (&wire.to, &wire.from, VariableKind::Input)
            };
            if self.graph.is_container_graph() || !kinds.contains(&kind) {
                return None;
            }
            let mut ports = [inside, outside]
                .into_iter()
                .filter_map(|key| self.port(key));
            let real = ports.find(|port| !port.is_missing())?;
            bridges.push(Bridge {
                inside: inside.clone(),
                outside: outside.clone(),
                data_type: real.data_type.clone(),
            });
        }
        Some(bridges)
    }

    /// These nodes and the blocks in them.
    pub(super) fn with_blocks(&self, nodes: &[Uuid]) -> HashSet<Uuid> {
        let models = nodes.iter().filter_map(|uid| self.nodes.get(*uid));
        let blocks = models.flat_map(|node| node.kind.blocks());
        nodes.iter().chain(blocks).copied().collect()
    }

    /// A node for `variable` next to `port`, and a wire between them.
    fn connect_variable(&mut self, variable: Uuid, port: PortKey) {
        let Some(position) = self.position(port.node) else {
            return;
        };
        let distance = match port.direction {
            PortDirection::Output => VARIABLE_DISTANCE,
            PortDirection::Input => -VARIABLE_DISTANCE,
        };
        let position = position + Vec2::new(distance, 0.0);
        if let Some(node) = self.create_variable_node(variable, position) {
            let direction = port.direction.opposite();
            let end = PortKey::new(node, direction, super::define::VARIABLE_PORT);
            // It may be missing, or a part nobody asked for so far.
            let port = self.add_missing_port(port);
            self.create_wire(&end, &port);
        }
    }
}
