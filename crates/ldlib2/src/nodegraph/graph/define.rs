//! `NodeModel.defineNode` — a node's ports and their values, worked out from what the node is.
//!
//! Java does it in place. It empties the node, has the definition put ports back one at a time,
//! finding the old one for each, and then goes over what was left behind. Here
//! [`GraphModel::lay_out`] only reads: it returns the ports and values the node *should* have. Then
//! [`GraphModel::define_node`] compares that with what the node has, and deals with the difference:
//!
//! - A port that is gone and has wires stays as a [missing](super::super::PortType::Missing) one, so
//!   they are not lost, and is the real one again once the node defines it again.
//! - A port that changed type keeps the wires that still fit. The others are parked on a missing port
//!   named after it with [`TYPE_CONFLICT_SUFFIX`], and come back when the type does.
//! - A port that changed sides takes its wires with it into nothing.

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;
use uuid::Uuid;

use super::{GraphModel, LogLevel};
use crate::nodegraph::definition::{
    OPTION_PREFIX, OptionDefinitionContext, PortBuilder, PortDefinitionContext, SubPort,
};
use crate::nodegraph::element::{ChangeHints, ElementId};
use crate::nodegraph::node::{CachedPort, NodeKind, NodeModel, NodeOption, SubgraphTarget};
use crate::nodegraph::port::{
    OrderedPorts, PortDirection, PortKey, PortModel, PortModelOptions, PortOrientation,
};
use crate::nodegraph::types::{Constant, TypeHandle};
use crate::nodegraph::wire::WireSide;

/// `ConstantNodeModel.OUTPUT_PORT_ID`.
pub(super) const CONSTANT_PORT: &str = "Output_0";
/// `VariableNodeModel.MAIN_PORT_ID`.
pub(super) const VARIABLE_PORT: &str = "main";
/// The only port of a wire portal. Java gives it no id.
pub(super) const PORTAL_PORT: &str = "";
/// `NodeModel.TYPE_CONFLICT_SUFFIX`.
const TYPE_CONFLICT_SUFFIX: &str = "!missing";
/// How deep ports are taken apart. Java never stops, if the graph finds a type inside itself.
const MAX_SUB_PORT_DEPTH: usize = 8;

const SIDES: [PortDirection; 2] = [PortDirection::Input, PortDirection::Output];

/// What a node should have.
#[derive(Default)]
struct Layout {
    inputs: OrderedPorts,
    outputs: OrderedPorts,
    options: Vec<NodeOption>,
    constants: HashMap<String, Constant>,
    /// The new `portCache` of a subgraph that was found.
    cache: Option<Vec<CachedPort>>,
    problems: Vec<String>,
}

impl Layout {
    fn ports(&self, direction: PortDirection) -> &OrderedPorts {
        match direction {
            PortDirection::Input => &self.inputs,
            PortDirection::Output => &self.outputs,
        }
    }

    fn ports_mut(&mut self, direction: PortDirection) -> &mut OrderedPorts {
        match direction {
            PortDirection::Input => &mut self.inputs,
            PortDirection::Output => &mut self.outputs,
        }
    }

    fn port(&self, key: &PortKey) -> Option<&PortModel> {
        let mut options = self.options.iter().map(|option| &option.port);
        let port = self.ports(key.direction).get(&key.name);
        port.or_else(|| options.find(|port| port.key == *key))
    }

    /// Hand it to the node.
    fn give_to(self, node: &mut NodeModel) {
        let Self {
            inputs, outputs, ..
        } = self;
        node.expanded.retain(|(direction, name)| match direction {
            PortDirection::Input => inputs.contains(name),
            PortDirection::Output => outputs.contains(name),
        });
        node.inputs = inputs;
        node.outputs = outputs;
        node.options = self.options;
        node.constants = self.constants;
        // The rest wait for their ports, see `settle_ports`.
        let held = &node.constants;
        node.saved_constants
            .retain(|name, _| !held.contains_key(name));
        if let (NodeKind::Subgraph { ports, .. }, Some(cache)) = (&mut node.kind, self.cache) {
            *ports = cache;
        }
    }
}

/// How a node's ports differ from what they were.
#[derive(Default)]
struct PortDiff {
    added: Vec<PortKey>,
    removed: Vec<PortKey>,
    degraded: Vec<PortKey>,
    retyped: Vec<PortKey>,
    changed: Vec<(PortKey, ChangeHints)>,
}

impl GraphModel {
    /// `SpawnFlags.ORPHAN` — the node with its ports, but not in the graph. For a preview, or to ask
    /// what it would have.
    pub fn instantiate(&self, mut node: NodeModel) -> NodeModel {
        self.lay_out(&node).give_to(&mut node);
        node
    }

    /// `CustomGraphModelImpl.detectSupportedTypes` — every type a port of a supported node has.
    ///
    /// Java keeps the answer for each class of graph, for as long as the game runs. A caller that asks
    /// often can keep it.
    pub(super) fn detect_supported_types(&self) -> Vec<TypeHandle> {
        let mut found = BTreeSet::new();
        for node in self.graph.support_nodes() {
            let node = self.instantiate(NodeModel::new(NodeKind::of(node.clone())));
            found.extend(node.all_ports().map(|port| port.data_type.clone()));
        }
        found.into_iter().collect()
    }

    /// `defineNode` — work out the node's ports again, after something they depend on changed. False
    /// when there is no such node.
    ///
    /// The graph does this by itself whenever an option, a variable or a subgraph changes.
    pub fn define_node(&mut self, uid: Uuid) -> bool {
        let Some(node) = self.nodes.get(uid) else {
            return false;
        };
        let mut layout = self.lay_out(node);
        let diff = self.keep_wired_ports(node, &mut layout);
        let same_constants = node.constants.len() == layout.constants.len()
            && layout.constants.iter().all(|(name, constant)| {
                let before = node.constants.get(name);
                before.is_some_and(|before| before.type_handle == constant.type_handle)
            });
        let blocks = node.kind.blocks().to_vec();

        for problem in std::mem::take(&mut layout.problems) {
            self.report(LogLevel::Error, problem, uid);
        }
        if let Some(node) = self.nodes.get_mut(uid) {
            layout.give_to(node);
        }
        let topology = [&diff.added, &diff.removed, &diff.degraded];
        let topology = topology.iter().any(|ports| !ports.is_empty());
        let hints = ChangeHints::GRAPH_TOPOLOGY
            .when(topology)
            .union(ChangeHints::UNSPECIFIED.when(!same_constants));
        self.note_changed(ElementId::Model(uid), hints);
        for (key, hints) in diff.changed {
            self.note_changed(ElementId::Port(key), hints);
        }
        for key in diff.degraded {
            self.note_changed(ElementId::Port(key), ChangeHints::GRAPH_TOPOLOGY);
        }
        for key in diff.added {
            self.note_new(ElementId::Port(key));
        }
        for key in diff.removed {
            let wires = self.index.wires_for_port(&key).to_vec();
            self.drop_wires(&wires);
            self.note_deleted(ElementId::Port(key));
        }
        self.park_conflicting_wires(&diff.retyped);
        for wire in self.connected_wires(uid) {
            self.unpark(wire);
        }
        for block in blocks {
            self.define_node(block);
        }
        true
    }

    /// `removeObsoletePorts` — put the ports back into `layout` that it lacks and wires still need,
    /// and see what else is different.
    fn keep_wired_ports(&self, node: &NodeModel, layout: &mut Layout) -> PortDiff {
        let mut diff = PortDiff::default();
        for old in node.options.iter().map(|option| &option.port) {
            if layout.port(&old.key).is_none() {
                diff.removed.push(old.key.clone());
            }
        }
        for old in node.all_ports() {
            let (key, name) = (&old.key, &old.key.name);
            if let Some(new) = layout.port(key) {
                let retyped = !old.is_missing() && old.data_type != new.data_type;
                if retyped {
                    diff.retyped.push(key.clone());
                }
                continue;
            }
            let flipped = layout.ports(key.direction.opposite()).contains(name);
            let wired = !self.index.wires_for_port(key).is_empty();
            if !wired || flipped && !old.is_missing() {
                diff.removed.push(key.clone());
                continue;
            }
            // Its value waits with it.
            if let (PortDirection::Input, Some(value)) = (key.direction, node.constants.get(name)) {
                layout.constants.insert(name.clone(), value.clone());
            }
            let kept = if old.is_missing() {
                old.clone()
            } else {
                diff.degraded.push(key.clone());
                PortModel::missing(key.clone(), old.parent.clone())
            };
            layout.ports_mut(key.direction).add(kept);
        }
        let options = layout.options.iter().map(|option| &option.port);
        for new in layout.inputs.iter().chain(&layout.outputs).chain(options) {
            match node.port(new.key.direction, &new.key.name) {
                Some(old) => diff.changed.push((new.key.clone(), new.changes_since(old))),
                None => diff.added.push(new.key.clone()),
            }
        }
        diff
    }

    /// `onDefineNode`, for every kind of node, without touching the node.
    fn lay_out(&self, node: &NodeModel) -> Layout {
        let mut layout = Layout::default();
        let mut options = OptionDefinitionContext::default();
        if let Some(class) = node.kind.node_type() {
            class.node.define_options(&mut options);
        }
        for builder in &options.options {
            self.lay_out_option(node, builder, &mut layout);
        }
        // Whatever the ports depend on is settled now.
        let value = |option: &NodeOption| {
            let constant = layout.constants.get(&option.port.key.name);
            let value = constant.map(|c| c.value.clone()).unwrap_or_default();
            (option.id.clone(), value)
        };
        let values: HashMap<_, _> = layout.options.iter().map(value).collect();
        for builder in self.port_builders(node, &values, &mut layout) {
            let port = builder.port(node.uid, self.graph.types());
            let (direction, name) = (port.key.direction, port.key.name.clone());
            if !layout.ports_mut(direction).add(port) {
                let problem = format!("Two {direction:?} ports have the id \"{name}\"");
                layout.problems.push(problem);
                continue;
            }
            self.lay_out_constant(node, &builder, name, &mut layout);
        }
        for direction in SIDES {
            self.lay_out_sub_ports(node, direction, &mut layout);
        }
        layout
    }

    /// `addNodeOption`.
    fn lay_out_option(&self, node: &NodeModel, builder: &PortBuilder, layout: &mut Layout) {
        let problem = if !builder.data_type.has_values() {
            Some("has a type without values")
        } else if layout.options.iter().any(|o| o.id == builder.id) {
            Some("is there twice")
        } else {
            None
        };
        if let Some(problem) = problem {
            let problem = format!("The option \"{}\" {problem}", builder.id);
            layout.problems.push(problem);
            return;
        }
        let port = builder.port(node.uid, self.graph.types());
        self.lay_out_constant(node, builder, port.key.name.clone(), layout);
        layout.options.push(NodeOption {
            id: builder.id.clone(),
            port,
            visibility: builder.visibility,
        });
    }

    /// `updateConstantForInput` — the value of the input `name`: the one it had, if it can be kept.
    fn lay_out_constant(
        &self,
        node: &NodeModel,
        builder: &PortBuilder,
        name: String,
        layout: &mut Layout,
    ) {
        let types = self.graph.types();
        let Some(fresh) = builder.constant(types) else {
            return;
        };
        let adapt = |value: &Value| self.graph.adapt_constant_value(value, &builder.data_type);
        let constant = if let Some(saved) = node.saved_constants.get(&name) {
            fresh.restored(saved, types, &adapt)
        } else if let Some(before) = node.constants.get(&name) {
            fresh.succeeding(before, types, &adapt)
        } else {
            fresh
        };
        layout.constants.insert(name, constant);
    }

    /// The ports each kind of node has.
    ///
    /// One whose declaration is missing has none of its own. The wires that end there make them, as
    /// missing ports, and with the names and on the sides they really had.
    fn port_builders(
        &self,
        node: &NodeModel,
        options: &HashMap<String, Value>,
        layout: &mut Layout,
    ) -> Vec<PortBuilder> {
        type D = PortDirection;
        let one = |direction, id: &str, data_type: &TypeHandle, title: &str| {
            let mut port = PortBuilder::new(direction, id, data_type.clone());
            port.with_display_name(title);
            vec![port]
        };
        match &node.kind {
            NodeKind::Custom(class)
            | NodeKind::Context { node: class, .. }
            | NodeKind::Block { node: class, .. } => {
                let mut context = PortDefinitionContext::new(options);
                class.node.define_ports(&mut context);
                let mut ports = context.ports;
                ports.retain(|port| {
                    let is_bad = port.id.contains('.') || port.id.starts_with(OPTION_PREFIX);
                    if is_bad {
                        let problem = format!("\"{}\" cannot be the id of a port", port.id);
                        layout.problems.push(problem);
                    }
                    !is_bad
                });
                ports
            }
            NodeKind::Constant(constant) => {
                let handle = &constant.type_handle;
                one(D::Output, CONSTANT_PORT, handle, "graph.constant")
            }
            NodeKind::Variable { declaration } => match self.variables.get(*declaration) {
                Some(variable) if variable.modifiers.writes() => {
                    one(D::Input, VARIABLE_PORT, &variable.data_type, "")
                }
                Some(variable) => one(D::Output, VARIABLE_PORT, &variable.data_type, ""),
                None => Vec::new(),
            },
            NodeKind::PortalEntry(portal) if self.portals.contains(portal.declaration) => {
                one(D::Input, PORTAL_PORT, &portal.data_type, "")
            }
            NodeKind::PortalExit(portal) if self.portals.contains(portal.declaration) => {
                one(D::Output, PORTAL_PORT, &portal.data_type, "")
            }
            NodeKind::PortalEntry(_) | NodeKind::PortalExit(_) | NodeKind::Placeholder { .. } => {
                Vec::new()
            }
            NodeKind::Subgraph { target, ports } => match self.exposed_ports(target) {
                Some(exposed) => {
                    let builder = |(port, title): &(CachedPort, String)| {
                        one(port.direction, &port.port_id, &port.data_type, title)
                    };
                    let builders = exposed.iter().flat_map(builder).collect();
                    layout.cache = Some(exposed.into_iter().map(|(port, _)| port).collect());
                    builders
                }
                None => {
                    let builder = |port: &CachedPort| {
                        PortBuilder::new(port.direction, &port.port_id, port.data_type.clone())
                    };
                    ports.iter().map(builder).collect()
                }
            },
        }
    }

    /// `SubgraphNodeModel.onDefineNode` — the ports of a node that shows `target`, and what they are
    /// called. `None` when there is no such graph.
    fn exposed_ports(&self, target: &SubgraphTarget) -> Option<Vec<(CachedPort, String)>> {
        self.with_subgraph(target, Self::exposed_variables)
    }

    /// A port for each variable this graph lets out. What it reads is an input out there.
    pub(super) fn exposed_variables(&self) -> Vec<(CachedPort, String)> {
        let mut ports = Vec::new();
        for variable in self.variables.iter() {
            let (reads, writes) = (variable.modifiers.reads(), variable.modifiers.writes());
            // The two sides of one that is both have to be told apart in a save.
            let suffix = |suffix| if reads && writes { suffix } else { "" };
            for (exposed, direction, suffix) in [
                (reads, PortDirection::Input, suffix("-in")),
                (writes, PortDirection::Output, suffix("-out")),
            ] {
                if exposed {
                    let port = CachedPort {
                        port_id: format!("{}{suffix}", variable.uid),
                        var_uid: Some(variable.uid),
                        data_type: variable.data_type.clone(),
                        direction,
                    };
                    ports.push((port, variable.name.clone()));
                }
            }
        }
        ports
    }

    /// `onDefineSubPorts` — the parts of each port after it, and theirs after them.
    fn lay_out_sub_ports(&self, node: &NodeModel, direction: PortDirection, layout: &mut Layout) {
        let mut problems = Vec::new();
        let ports = layout.ports_mut(direction);
        let mut index = 0;
        while let Some(port) = ports.at_mut(index) {
            index += 1;
            let depth = port.key.name.matches('.').count();
            if port.orientation == PortOrientation::Vertical
                || depth >= MAX_SUB_PORT_DEPTH
                || !self.graph.can_expand_port(port)
            {
                continue;
            }
            port.expandable = true;
            let parent = port.clone();
            let required = self.needs_sub_ports(node, &parent);
            let parts = self.graph.define_sub_ports(&parent, required);
            if required && parts.is_empty() {
                let problem = format!("Port {} has no sub ports", parent.key.name);
                problems.push(problem);
            }
            let parts = parts.into_iter().map(|part| self.sub_port(&parent, part));
            if !ports.insert_range(index, parts.collect()) {
                let problem = format!("Two sub ports of {} have one id", parent.key.name);
                problems.push(problem);
            }
        }
        layout.problems.append(&mut problems);
    }

    /// `refreshMustSpecifySubPorts` — whether the parts of `port` are shown, or have wires.
    fn needs_sub_ports(&self, node: &NodeModel, port: &PortModel) -> bool {
        let direction = port.key.direction;
        if node.is_expanded(direction, &port.key.name) && node.are_ancestors_expanded(port) {
            return true;
        }
        let suffix = format!(".{}", port.key.name);
        let parts = node.ports(direction).iter();
        let mut parts = parts.filter(|part| part.key.name.ends_with(&suffix));
        parts.any(|part| !self.index.wires_for_port(&part.key).is_empty())
    }

    /// `addSubPort` and `addInputSubPort`.
    fn sub_port(&self, parent: &PortModel, part: SubPort) -> PortModel {
        let PortKey {
            node, direction, ..
        } = parent.key;
        let name = PortModel::unique_name(&part.id, Some(&parent.key.name));
        let info = self.graph.types().get(&part.data_type);
        let lens = part.lens.filter(|_| direction == PortDirection::Input);
        let edited = lens.is_some() && parent.configurable.is_some();
        PortModel {
            key: PortKey::new(node, direction, name),
            id: part.id,
            parent: Some(parent.key.name.clone()),
            title: None,
            tooltips: Vec::new(),
            data_type: part.data_type,
            options: PortModelOptions::NoEmbeddedConstant,
            fixed_capacity: None,
            expandable: false,
            configurable: edited.then(|| info.map(|i| i.configurable.clone()).unwrap_or_default()),
            lens,
            ..parent.clone()
        }
    }

    /// `getOrCreateTypeConflictPlaceholder` — where the wires go that `port` can no longer take.
    pub(super) fn conflict_port(&mut self, port: &PortKey) -> PortKey {
        if port.name.ends_with(TYPE_CONFLICT_SUFFIX) {
            return port.clone();
        }
        let name = format!("{}{TYPE_CONFLICT_SUFFIX}", port.name);
        self.add_missing_port(PortKey::new(port.node, port.direction, name))
    }

    /// `addMissingPort`. A port that is there already is left as it is.
    pub(super) fn add_missing_port(&mut self, key: PortKey) -> PortKey {
        if let Some(node) = self.nodes.get_mut(key.node) {
            let port = PortModel::missing(key.clone(), None);
            if node.ports_mut(key.direction).add(port) {
                self.note_new(ElementId::Port(key.clone()));
                let hints = ChangeHints::GRAPH_TOPOLOGY;
                self.note_changed(ElementId::Model(key.node), hints);
            }
        }
        key
    }

    /// `removeUnusedMissingPort` — a missing port is only there for its wires.
    pub(super) fn remove_unused_missing_port(&mut self, key: &PortKey) {
        let unused = self.port(key).is_some_and(PortModel::is_missing)
            && self.index.wires_for_port(key).is_empty();
        if !unused {
            return;
        }
        // Without its declaration a node has no ports to hold its values, and they go on waiting.
        let node = self.nodes.get(key.node);
        let awaits_declaration = node.is_some_and(|node| self.awaits_declaration(node));
        if let Some(node) = self.nodes.get_mut(key.node) {
            node.ports_mut(key.direction).remove(&key.name);
            node.constants.remove(&key.name);
            if !awaits_declaration {
                node.saved_constants.remove(&key.name);
            }
        }
        self.note_deleted(ElementId::Port(key.clone()));
        self.note_changed(ElementId::Model(key.node), ChangeHints::GRAPH_TOPOLOGY);
    }

    /// `reconcileTypeConflictWires`, for the ports that were given another type.
    fn park_conflicting_wires(&mut self, retyped: &[PortKey]) {
        for key in retyped {
            for uid in self.index.wires_for_port(key).to_vec() {
                let other = self.wires.get(uid).map(|wire| wire.other_end(key));
                let other = other.and_then(|other| self.port(other));
                let (Some(port), Some(other)) = (self.port(key), other) else {
                    continue;
                };
                if other.is_missing() || self.can_assign(port, other) {
                    continue;
                }
                let parked = self.conflict_port(key);
                let side = match key.direction {
                    PortDirection::Output => WireSide::From,
                    PortDirection::Input => WireSide::To,
                };
                self.set_wire_port(uid, side, &parked);
            }
        }
    }

    /// `reviveTypeConflictPlaceholders` — take a parked wire back to its ports, if it fits them again.
    ///
    /// Java only looks at the ports of the node that changed, and gives up on a wire whose other end
    /// is parked too. Whichever end was the reason, and even if both were, it comes back here.
    pub(super) fn unpark(&mut self, wire: Uuid) {
        let Some(model) = self.wires.get(wire) else {
            return;
        };
        let is_parked = |key: &PortKey| key.name.ends_with(TYPE_CONFLICT_SUFFIX);
        if !is_parked(&model.from) && !is_parked(&model.to) {
            return;
        }
        let home = |key: &PortKey| {
            let name = key.name.strip_suffix(TYPE_CONFLICT_SUFFIX);
            PortKey::new(key.node, key.direction, name.unwrap_or(&key.name))
        };
        let (from, to) = (home(&model.from), home(&model.to));
        let real = |key| self.port(key).filter(|port| !port.is_missing());
        let fits = match (real(&from), real(&to)) {
            (Some(from), Some(to)) => self.can_assign(from, to),
            _ => false,
        };
        if fits {
            self.set_wire_port(wire, WireSide::From, &from);
            self.set_wire_port(wire, WireSide::To, &to);
        }
    }

    /// What a graph needs once its nodes *and* its wires have been read.
    ///
    /// - A part of a port is only defined when a wire needs it, and the nodes came before the wires.
    /// - A wire that was parked may fit again.
    /// - A value that was saved for a port that is not there waits for it, but only as long as there
    ///   is a wire that does too, or the node waits for its declaration.
    pub(super) fn settle_ports(&mut self) {
        let needs_parts = |node: &&NodeModel| {
            let mut ports = node.all_ports();
            ports.any(|port| port.is_missing() && port.key.name.contains('.'))
        };
        let nodes = self.nodes.iter().filter(needs_parts);
        for node in nodes.map(|node| node.uid).collect::<Vec<_>>() {
            self.define_node(node);
        }
        for wire in self.wires.uids().to_vec() {
            self.unpark(wire);
        }
        for uid in self.nodes.uids().to_vec() {
            let node = self.nodes.get(uid);
            if node.is_some_and(|node| self.awaits_declaration(node)) {
                continue;
            }
            if let Some(node) = self.nodes.get_mut(uid) {
                let inputs = &node.inputs;
                node.saved_constants.retain(|name, _| inputs.contains(name));
            }
        }
    }

    /// A port, or the one behind an option.
    pub fn port(&self, key: &PortKey) -> Option<&PortModel> {
        self.nodes.get(key.node)?.port(key.direction, &key.name)
    }

    /// `getVisibleInputsByDisplayOrder` and `getVisibleOutputsByDisplayOrder` — the ports to draw. A
    /// part of a folded port is only shown while it has a wire.
    ///
    /// Java keeps the answer, and has five places that must remember to throw it away.
    pub fn visible_ports(&self, node: Uuid, direction: PortDirection) -> Vec<&PortModel> {
        let Some(node) = self.nodes.get(node) else {
            return Vec::new();
        };
        let ports = node.ports(direction).iter();
        let shown =
            |port: &&PortModel| node.are_ancestors_expanded(port) || self.is_connected(&port.key);
        ports.filter(shown).collect()
    }

    /// `setExpanded` — show the parts of a port as ports, or fold them again. False when it has none.
    pub fn set_port_expanded(&mut self, key: &PortKey, expanded: bool) -> bool {
        if !self.port(key).is_some_and(|port| port.expandable) {
            return false;
        }
        if let Some(node) = self.nodes.get_mut(key.node) {
            let entry = (key.direction, key.name.clone());
            if expanded {
                node.expanded.insert(entry);
            } else {
                node.expanded.remove(&entry);
            }
        }
        self.note_changed(ElementId::Model(key.node), ChangeHints::LAYOUT);
        self.define_node(key.node)
    }

    /// `getEmbeddedValue().getValue()` — what an input or an option has written into it, whether or
    /// not a wire brings something else. `None` for a port that holds nothing.
    pub fn port_value(&self, key: &PortKey) -> Option<Value> {
        let node = self.nodes.get(key.node)?;
        let port = node.port(key.direction, &key.name)?;
        if let (Some(lens), Some(parent)) = (&port.lens, &port.parent) {
            let whole = self.port_value(&PortKey::new(key.node, key.direction, parent))?;
            return Some((lens.get)(&whole));
        }
        let constant = node.constants.get(&key.name);
        let held = constant.filter(|_| key.direction == PortDirection::Input);
        held.map(|constant| constant.value.clone())
    }

    /// `getEmbeddedValue().trySetValue(value)`. Setting an option defines the node again.
    ///
    /// False when the port holds nothing or its type cannot hold `value`.
    pub fn set_port_value(&mut self, key: &PortKey, value: &Value) -> bool {
        let graph = self.graph.clone();
        let types = graph.types();
        let Some(port) = self.port(key) else {
            return false;
        };
        let is_option = port.options == PortModelOptions::NodeOption;
        if let (Some(lens), Some(parent)) = (port.lens.clone(), &port.parent) {
            let parent = PortKey::new(key.node, key.direction, parent);
            let part = types.hold(&port.data_type, value);
            let (Some(part), Some(whole)) = (part, self.port_value(&parent)) else {
                return false;
            };
            return self.set_port_value(&parent, &(lens.set)(&whole, &part));
        }
        let node = self.nodes.get_mut(key.node);
        let constant = node
            .filter(|_| key.direction == PortDirection::Input)
            .and_then(|node| node.constants.get_mut(&key.name));
        let Some(constant) = constant else {
            return false;
        };
        let before = constant.value.clone();
        if !constant.try_set(value, types) {
            return false;
        }
        if constant.value != before {
            self.note_changed(ElementId::Port(key.clone()), ChangeHints::DATA);
            // The port is not saved, but its value is.
            self.is_dirty = true;
            if is_option {
                self.define_node(key.node);
            }
        }
        true
    }
}
