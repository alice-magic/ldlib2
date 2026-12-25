//! `region Serialization` — a graph as a [`Value`], and back.
//!
//! The keys are Java's, less the `_additional` it puts half of them under. A wire is saved by the
//! node, the name and the type of both its ports. Java saves the ports' uids, which have the type
//! hashed into them, and the node and name next to that for when the uid is not found. The type is
//! what tells whether a port became another in the meantime, so it is simply written down.
//!
//! # What cannot be resolved is kept
//!
//! Java logs a warning and leaves it out, and it is gone when the graph is saved again. Here:
//!
//! - a node of an unknown class, or that cannot be read, is a
//!   [placeholder](crate::nodegraph::NodeKind::Placeholder) that is written back as it was;
//! - a variable or portal that a node refers to and that is not there is a
//!   [`Placeholder`], and so is a wire that ends at a node which is not there;
//! - a wire to a port that is not there gets a [missing](crate::nodegraph::PortType::Missing) one;
//! - a local subgraph of an unknown kind is put aside, and its node shows the ports it last had.
//!
//! So loading a save again is all it takes for them to be resolved, once they can be.
//!
//! What went wrong is in [`GraphModel::diagnostics`].

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};

use glam::Vec2;
use uuid::Uuid;

use super::{GraphModel, LogLevel};
use crate::nodegraph::definition::NodeRole;
use crate::nodegraph::element::{DeclarationModel, Placeholder, PlaceholderData, PlaceholderKind};
use crate::nodegraph::node::{NodeKind, NodeModel, NodeSettings, Portal, SubgraphTarget};
use crate::nodegraph::port::{PortKey, PortModel};
use crate::nodegraph::types::{Constant, TypeHandle};
use crate::nodegraph::variable::{GroupModel, VariableDeclarationModel};
use crate::nodegraph::widget::{PlacematModel, StickyNoteModel};
use crate::nodegraph::wire::{WireModel, WireReroutePointModel};
use crate::syncdata::{PersistedSerializable, encode};

/// A wire. `None` for a type means that nobody knows what the port was.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SavedWire {
    #[serde(default = "Uuid::new_v4")]
    pub(super) uid: Uuid,
    pub(super) from_node_uid: Uuid,
    pub(super) from_port_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) from_type: Option<TypeHandle>,
    pub(super) to_node_uid: Uuid,
    pub(super) to_port_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) to_type: Option<TypeHandle>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) route_via: Option<Uuid>,
}

#[derive(Serialize, Deserialize)]
struct SavedPoint {
    uid: Uuid,
    x: f32,
    y: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    upstream: Option<Uuid>,
}

/// `serializeNBT` and `deserializeNBT`.
///
/// Loading replaces the whole graph, as it does in Java, and not only what the save has. Afterwards
/// there are no [`changes`](GraphModel::changes): everything is new, and has to be drawn as such.
impl PersistedSerializable for GraphModel {
    fn save_to(&self, out: &mut Map<String, Value>) {
        let sections = self.sections().map(|section| self.save_group(section));
        let sections = sections.collect::<Vec<_>>();
        let variables = self.variables.iter().map(|v| self.save_variable(v));
        let nodes = self.nodes().map(|node| self.save_node(node));
        let lost = self.placeholders.iter().filter_map(|p| match &p.kind {
            PlaceholderKind::Wire(saved) => Some(Value::Object(saved.clone())),
            PlaceholderKind::Variable | PlaceholderKind::Portal => None,
        });
        let wires = self.wires.iter().map(|wire| self.save_wire(wire));
        let subgraphs = self.local_subgraphs.iter().map(|g| g.save_as_subgraph());
        let subgraphs = subgraphs.chain(self.unread_subgraphs.iter().cloned());
        let subgraphs = subgraphs.collect::<Vec<_>>();
        let points = self.reroute_points.iter().map(save_point);

        out.insert("uid".into(), json!(self.uid));
        out.insert("variables".into(), variables.collect());
        out.insert(
            "portals".into(),
            self.portals.iter().map(to_value).collect(),
        );
        out.insert("sections".into(), sections.into());
        out.insert("nodes".into(), nodes.collect());
        out.insert("reroutePoints".into(), points.collect());
        out.insert("wires".into(), wires.chain(lost).collect());
        let placemats = self.placemats.iter().map(to_value);
        out.insert("placemats".into(), placemats.collect());
        let notes = self.sticky_notes.iter().map(to_value);
        out.insert("stickyNotes".into(), notes.collect());
        if !subgraphs.is_empty() {
            out.insert("localSubGraphs".into(), subgraphs.into());
        }
    }

    fn load_from(&mut self, data: &Map<String, Value>) {
        let uid = read(data, "uid").unwrap_or(self.uid);
        let resolver = self.resolver.take();
        *self = Self::empty(self.graph.clone(), uid);
        self.resolver = resolver;

        for saved in objects(data, "variables") {
            self.load_variable(saved);
        }
        for saved in objects(data, "portals") {
            match from_object::<DeclarationModel>(saved) {
                Some(mut portal) => {
                    portal.uid = self.unused(portal.uid);
                    self.add_portal_declaration(portal);
                }
                None => self.report_unreadable("portal", saved),
            }
        }
        for saved in objects(data, "sections") {
            self.load_group(saved, true);
        }
        self.default_section();
        // Before the nodes that show them.
        for saved in objects(data, "localSubGraphs") {
            self.load_subgraph(saved);
        }
        for saved in objects(data, "nodes") {
            self.load_node(saved);
        }
        self.load_reroute_points(data, None);
        for saved in objects(data, "wires") {
            self.load_wire(saved);
        }
        for saved in objects(data, "placemats") {
            match from_object::<PlacematModel>(saved) {
                Some(mut placemat) => {
                    placemat.uid = self.unused(placemat.uid);
                    self.add_placemat(placemat);
                }
                None => self.report_unreadable("placemat", saved),
            }
        }
        for saved in objects(data, "stickyNotes") {
            match from_object::<StickyNoteModel>(saved) {
                Some(mut note) => {
                    note.uid = self.unused(note.uid);
                    self.add_sticky_note(note);
                }
                None => self.report_unreadable("sticky note", saved),
            }
        }
        self.finish_loading();
        self.settle();
        self.was_loaded = true;
    }

    /// Undo is a load as well, and then the graph is not as it is in its file.
    fn mark_dirty(&mut self) {
        self.is_dirty = true;
    }
}

/// Saving.
impl GraphModel {
    pub(super) fn save_variable(&self, variable: &VariableDeclarationModel) -> Value {
        let mut out = to_object(variable);
        if let Some(constant) = &variable.initialization {
            out.insert("initializationModel".into(), constant.save());
        }
        out.into()
    }

    /// `serializeGroupItems`, and the group around them.
    fn save_group(&self, group: &GroupModel) -> Value {
        let item = |uid: &Uuid| match self.groups.get(*uid) {
            Some(group) => {
                let mut saved = self.save_group(group);
                saved["type"] = json!("group");
                saved
            }
            None => json!({"type": "variable", "uid": uid}),
        };
        let items: Vec<_> = group.items.iter().map(item).collect();
        json!({"uid": group.uid, "name": group.name, "items": items})
    }

    pub(super) fn save_node(&self, node: &NodeModel) -> Value {
        if let NodeKind::Placeholder { saved, .. } = &node.kind {
            let mut out = saved.clone();
            out.insert("uid".into(), json!(node.uid));
            return out.into();
        }
        let mut out = to_object(&node.settings);
        out.insert("uid".into(), json!(node.uid));
        // With those that wait for their ports.
        let mut constants = node.saved_constants.clone();
        let held = node.constants.iter();
        constants.extend(held.map(|(name, constant)| (name.clone(), constant.save())));
        if !constants.is_empty() {
            out.insert("inputConstants".into(), constants.into());
        }
        let mut put = |key: &str, value: Value| out.insert(key.into(), value);
        match &node.kind {
            NodeKind::Custom(class) => {
                put("_type", json!("custom"));
                put("nodeClass", json!(class.name));
            }
            NodeKind::Context {
                node: class,
                blocks,
            } => {
                put("_type", json!("context"));
                put("nodeClass", json!(class.name));
                let blocks = blocks.iter().filter_map(|uid| self.nodes.get(*uid));
                put(
                    "blocks",
                    blocks.map(|block| self.save_node(block)).collect(),
                );
            }
            NodeKind::Block { node: class, .. } => {
                put("_type", json!("block"));
                put("nodeClass", json!(class.name));
            }
            NodeKind::Constant(constant) => {
                put("_type", json!("constant"));
                put("constant", constant.save());
            }
            NodeKind::Variable { declaration } => {
                put("_type", json!("variable"));
                put("declarationModelUid", json!(declaration));
            }
            NodeKind::Subgraph { target, ports } => {
                put("_type", json!("subgraph"));
                match target {
                    SubgraphTarget::Local(uid) => {
                        put("kind", json!("LOCAL"));
                        put("localGraphId", json!(uid));
                    }
                    SubgraphTarget::External(path) => {
                        put("kind", json!("EXTERNAL"));
                        put("externalPathString", json!(path));
                    }
                }
                put("portCache", json!(ports));
            }
            NodeKind::PortalEntry(portal) | NodeKind::PortalExit(portal) => {
                let is_entry = matches!(node.kind, NodeKind::PortalEntry(_));
                let side = if is_entry { "entry" } else { "exit" };
                put("_type", json!(format!("wire_portal_{side}")));
                put("modelUid", json!(portal.declaration));
                put("typeHandle", json!(portal.data_type));
            }
            NodeKind::Placeholder { .. } => {}
        }
        out.into()
    }

    pub(super) fn save_wire(&self, wire: &WireModel) -> Value {
        let type_of = |key| {
            let port = self.port(key).filter(|port| !port.is_missing());
            port.map(|port| port.data_type.clone())
        };
        to_value(&SavedWire {
            uid: wire.uid,
            from_node_uid: wire.from.node,
            from_port_id: wire.from.name.clone(),
            from_type: type_of(&wire.from),
            to_node_uid: wire.to.node,
            to_port_id: wire.to.name.clone(),
            to_type: type_of(&wire.to),
            route_via: wire.route_via,
        })
    }

    /// The graph and what kind it is, for the graph it is in.
    pub(super) fn save_as_subgraph(&self) -> Value {
        let mut out = self.to_value();
        out["graphClass"] = json!(self.graph.name());
        out
    }
}

pub(super) fn save_point(point: &WireReroutePointModel) -> Value {
    to_value(&SavedPoint {
        uid: point.uid,
        x: point.position.x,
        y: point.position.y,
        upstream: point.upstream,
    })
}

/// Loading.
impl GraphModel {
    fn report_unreadable(&mut self, what: &str, saved: &Map<String, Value>) {
        let uid = read(saved, "uid").unwrap_or(self.uid);
        self.report(LogLevel::Error, format!("A {what} could not be read"), uid);
    }

    /// `uid`, or another if something has it.
    fn unused(&mut self, uid: Uuid) -> Uuid {
        if self.element(uid).is_none() {
            return uid;
        }
        let message = "Two elements have the same uid. One was given another.";
        self.report(LogLevel::Error, message, uid);
        Uuid::new_v4()
    }

    pub(super) fn read_variable(
        &self,
        saved: &Map<String, Value>,
    ) -> Option<VariableDeclarationModel> {
        let mut variable: VariableDeclarationModel = from_object(saved)?;
        let types = self.graph.types();
        let constant = saved.get("initializationModel");
        variable.initialization = constant.and_then(|saved| Constant::load(saved, types));
        variable.modifiers = self.sanitize(variable.modifiers);
        Some(variable)
    }

    fn load_variable(&mut self, saved: &Map<String, Value>) {
        let Some(mut variable) = self.read_variable(saved) else {
            self.report_unreadable("variable", saved);
            return;
        };
        variable.uid = self.unused(variable.uid);
        let constant = variable.initialization.as_ref();
        if constant.is_some_and(|constant| constant.read_failed) {
            let message = format!("The value of variable {} could not be read", variable.name);
            self.report(LogLevel::Error, message, variable.uid);
        }
        // The sections, which come next, say where it goes.
        self.variables.insert(variable.uid, variable);
    }

    /// `deserializeGroupItems`, and the group around them.
    fn load_group(&mut self, saved: &Map<String, Value>, is_section: bool) -> Uuid {
        let name: String = read(saved, "name").unwrap_or_default();
        let mut group = if is_section {
            GroupModel::section(name)
        } else {
            GroupModel::new(name)
        };
        if let Some(uid) = read(saved, "uid").filter(|uid| self.element(*uid).is_none()) {
            group.uid = uid;
        }
        let group = self.add_group(group);
        for saved in objects(saved, "items") {
            let item = if saved.get("type") == Some(&json!("group")) {
                Some(self.load_group(saved, false))
            } else {
                read(saved, "uid")
            };
            let Some(item) = item else {
                continue;
            };
            if self.element(item).is_none() {
                self.await_declaration(item, PlaceholderKind::Variable, Vec2::ZERO);
                let name = self.groups.get(group).map(|group| group.name.clone());
                if let Some(placeholder) = self.placeholders.get_mut(item) {
                    placeholder.data.group_name = name;
                }
            }
            self.insert_item(group, item, None);
        }
        group
    }

    fn await_declaration(&mut self, uid: Uuid, kind: PlaceholderKind, position: Vec2) {
        let what = match kind {
            PlaceholderKind::Variable => "variable",
            PlaceholderKind::Portal => "portal",
            PlaceholderKind::Wire(_) => "wire",
        };
        self.report(LogLevel::Warning, format!("A {what} is missing"), uid);
        let data = PlaceholderData {
            group_name: None,
            position,
        };
        self.placeholders
            .insert(uid, Placeholder { uid, kind, data });
    }

    fn load_subgraph(&mut self, saved: &Map<String, Value>) {
        // Java saves from before there could be another kind do not say which it is.
        let class = read(saved, "graphClass").unwrap_or_else(|| self.graph.name().to_string());
        let Some(kind) = self.subgraph_kind(&class) else {
            let message = format!("A subgraph is of the unknown kind {class}");
            self.report(LogLevel::Error, message, self.uid);
            self.unread_subgraphs.push(saved.clone().into());
            return;
        };
        let mut subgraph = GraphModel::new(kind);
        subgraph.set_resolver(self.resolver.clone());
        subgraph.load_from(saved);
        self.add_local_subgraph(subgraph);
    }

    /// `createNodeFromDiscriminator` and `deserializeNBT` — a node as it was saved, and its blocks. It
    /// has no ports yet, and is not in the graph.
    pub(super) fn read_node(
        &self,
        saved: &Map<String, Value>,
        context: Option<Uuid>,
    ) -> (NodeModel, Vec<NodeModel>) {
        let uid = read(saved, "uid").unwrap_or_else(Uuid::new_v4);
        let mut blocks = Vec::new();
        for block in objects(saved, "blocks") {
            blocks.push(self.read_node(block, Some(uid)).0);
        }
        let settings: Option<NodeSettings> = from_object(saved);
        let kind = settings.as_ref().and_then(|_| {
            let block_uids = blocks.iter().map(|block| block.uid).collect();
            self.read_kind(saved, context, block_uids)
        });
        let kind = kind.unwrap_or_else(|| {
            // They are in what is saved.
            blocks.clear();
            NodeKind::Placeholder {
                saved: saved.clone(),
                context,
            }
        });
        let mut node = NodeModel::new(kind).with_uid(uid);
        node.settings = settings.unwrap_or_else(|| NodeSettings {
            position: read(saved, "position").unwrap_or_default(),
            ..NodeSettings::default()
        });
        node.saved_constants = read(saved, "inputConstants").unwrap_or_default();
        (node, blocks)
    }

    fn read_kind(
        &self,
        saved: &Map<String, Value>,
        context: Option<Uuid>,
        blocks: Vec<Uuid>,
    ) -> Option<NodeKind> {
        let class = |role| {
            let name: String = read(saved, "nodeClass")?;
            let class = self.node_type(&name)?;
            (class.role == role).then(|| class.clone())
        };
        if context.is_some() {
            let node = class(NodeRole::Block)?;
            return Some(NodeKind::Block { node, context });
        }
        let portal = || {
            Some(Portal {
                declaration: read(saved, "modelUid")?,
                data_type: read(saved, "typeHandle")?,
            })
        };
        Some(match saved.get("_type")?.as_str()? {
            "custom" => NodeKind::Custom(class(NodeRole::Plain)?),
            "context" => NodeKind::Context {
                node: class(NodeRole::Context)?,
                blocks,
            },
            "constant" => {
                NodeKind::Constant(Constant::load(saved.get("constant")?, self.graph.types())?)
            }
            "variable" => NodeKind::Variable {
                declaration: read(saved, "declarationModelUid")?,
            },
            "subgraph" => NodeKind::Subgraph {
                target: match read::<String>(saved, "externalPathString") {
                    Some(path) => SubgraphTarget::External(path),
                    None => SubgraphTarget::Local(read(saved, "localGraphId")?),
                },
                ports: read(saved, "portCache").unwrap_or_default(),
            },
            "wire_portal_entry" => NodeKind::PortalEntry(portal()?),
            "wire_portal_exit" => NodeKind::PortalExit(portal()?),
            _ => return None,
        })
    }

    fn load_node(&mut self, saved: &Map<String, Value>) {
        let (mut node, mut blocks) = self.read_node(saved, None);
        let uids = std::iter::once(&node).chain(&blocks).map(|node| node.uid);
        let uids: HashSet<_> = uids.collect();
        let repeats = uids.len() <= blocks.len();
        if repeats || uids.iter().any(|uid| self.element(*uid).is_some()) {
            let message = "Two elements have the same uid. One was given another.";
            self.report(LogLevel::Error, message, node.uid);
            renew_uids(&mut node, &mut blocks);
        }
        if let NodeKind::Placeholder { saved, .. } = &node.kind {
            let class = saved.get("nodeClass").or_else(|| saved.get("_type"));
            let class = class.and_then(|class| class.as_str()).unwrap_or("?");
            let message = format!("A node of class {class} could not be loaded");
            self.report(LogLevel::Error, message, node.uid);
        }
        if let Some(declaration) = node.kind.declaration()
            && self.awaits_declaration(&node)
        {
            let position = node.settings.position;
            match self.placeholders.get_mut(declaration) {
                Some(placeholder) if placeholder.data.position == Vec2::ZERO => {
                    placeholder.data.position = position;
                }
                Some(_) => {}
                None => {
                    let kind = match node.kind.portal() {
                        Some(_) => PlaceholderKind::Portal,
                        None => PlaceholderKind::Variable,
                    };
                    self.await_declaration(declaration, kind, position);
                }
            }
        }
        for block in blocks {
            self.nodes.insert(block.uid, block);
        }
        self.place_node(node);
    }

    /// `readReroutePoints`. With an offset they are pasted: moved by it, and given new uids. Returns
    /// what became of each.
    pub(super) fn load_reroute_points(
        &mut self,
        data: &Map<String, Value>,
        offset: Option<Vec2>,
    ) -> HashMap<Uuid, Uuid> {
        let points = objects(data, "reroutePoints").filter_map(from_object::<SavedPoint>);
        let points: Vec<_> = points.collect();
        let mut loaded = HashMap::new();
        for saved in &points {
            let position = Vec2::new(saved.x, saved.y) + offset.unwrap_or_default();
            let mut point = WireReroutePointModel::new(position);
            if offset.is_none() && self.element(saved.uid).is_none() {
                point.uid = saved.uid;
            }
            loaded.insert(saved.uid, self.add_reroute_point(point));
        }
        // One may be listed before the one it hangs off.
        for saved in &points {
            let upstream = saved.upstream.and_then(|uid| loaded.get(&uid));
            if let (Some(point), Some(upstream)) = (loaded.get(&saved.uid), upstream) {
                self.set_upstream(*point, Some(*upstream));
            }
        }
        loaded
    }

    fn load_wire(&mut self, saved: &Map<String, Value>) {
        let wire: Option<SavedWire> = from_object(saved);
        let known = |wire: &SavedWire| {
            self.nodes.contains(wire.from_node_uid) && self.nodes.contains(wire.to_node_uid)
        };
        let Some(wire) = wire.filter(known) else {
            let uid = read(saved, "uid").unwrap_or_else(Uuid::new_v4);
            let kind = PlaceholderKind::Wire(saved.clone());
            return self.await_declaration(uid, kind, Vec2::ZERO);
        };
        self.place_wire(wire);
    }

    /// A wire that was read, and the ports that are missing at its ends.
    ///
    /// When a port is not of the type it was, and what it is now does not go with the other end, the
    /// wire is parked next to it, as [defining](GraphModel::define_node) a node does.
    pub(super) fn place_wire(&mut self, wire: SavedWire) {
        let mut from = PortKey::output(wire.from_node_uid, wire.from_port_id);
        let mut to = PortKey::input(wire.to_node_uid, wire.to_port_id);
        for key in [&from, &to] {
            self.add_missing_port(key.clone());
        }
        let real = |key| {
            self.port(key)
                .filter(|port: &&PortModel| !port.is_missing())
        };
        if let (Some(source), Some(target)) = (real(&from), real(&to))
            && !self.can_assign(source, target)
        {
            let from_changed = wire.from_type.as_ref() != Some(&source.data_type);
            let to_changed = wire.to_type.as_ref() != Some(&target.data_type);
            if from_changed {
                from = self.conflict_port(&from);
            }
            if to_changed {
                to = self.conflict_port(&to);
            }
        }
        let mut model = WireModel::new(from, to);
        model.uid = self.unused(wire.uid);
        let uid = self.add_wire(model);
        self.set_route(uid, wire.route_via);
    }

    /// The sweeps after everything is there.
    fn finish_loading(&mut self) {
        self.settle_ports();
        self.drop_wires_on_failed_constants();
        self.sweep_reroute_points();
        // One end of a wire may have been made for nothing.
        let missing = self.nodes.iter().flat_map(|node| node.all_ports());
        let missing = missing.filter(|port| port.is_missing());
        for key in missing.map(|port| port.key.clone()).collect::<Vec<_>>() {
            self.remove_unused_missing_port(&key);
        }
    }

    /// `dropWiresOnFailedInputConstants` — a value was saved that cannot be read, so whatever comes in
    /// there now is not what the graph was saved with. The wires go, to make that seen.
    fn drop_wires_on_failed_constants(&mut self) {
        let mut failed = Vec::new();
        for node in self.nodes.iter() {
            for (name, constant) in &node.constants {
                if constant.read_failed {
                    failed.push(PortKey::input(node.uid, name));
                }
            }
        }
        for key in failed {
            let wires = self.index.wires_for_port(&key).to_vec();
            let mut message = format!("The value of port {} could not be read", key.name);
            if !wires.is_empty() {
                message += ", and its wires were dropped";
            }
            self.report(LogLevel::Error, message, key.node);
            self.drop_wires(&wires);
        }
    }
}

/// New uids for a node and its blocks. Returns which became which.
pub(super) fn renew_uids(node: &mut NodeModel, blocks: &mut [NodeModel]) -> HashMap<Uuid, Uuid> {
    let mut renewed = HashMap::new();
    let mut renew = |uid: &mut Uuid| {
        let old = std::mem::replace(uid, Uuid::new_v4());
        renewed.insert(old, *uid);
    };
    renew(&mut node.uid);
    for block in blocks.iter_mut() {
        renew(&mut block.uid);
        if let NodeKind::Block { context, .. } | NodeKind::Placeholder { context, .. } =
            &mut block.kind
        {
            *context = Some(node.uid);
        }
    }
    if let NodeKind::Context { blocks: uids, .. } = &mut node.kind {
        *uids = blocks.iter().map(|block| block.uid).collect();
    }
    renewed
}

/// Every struct here saves to an object; there is nothing in them that could fail to. A position may
/// be infinite, which `serde_json` by itself would write as null, and an element without a position
/// does not load.
pub(super) fn to_value<T: Serialize>(item: &T) -> Value {
    encode(item)
}

fn to_object<T: Serialize>(item: &T) -> Map<String, Value> {
    match to_value(item) {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

pub(super) fn from_object<T: DeserializeOwned>(saved: &Map<String, Value>) -> Option<T> {
    serde_json::from_value(Value::Object(saved.clone())).ok()
}

pub(super) fn read<T: DeserializeOwned>(saved: &Map<String, Value>, key: &str) -> Option<T> {
    T::deserialize(saved.get(key)?).ok()
}

/// The objects in the list at `key`. Anything else in there, and anything else than a list, is not
/// something this wrote.
pub(super) fn objects<'a>(
    saved: &'a Map<String, Value>,
    key: &str,
) -> impl Iterator<Item = &'a Map<String, Value>> {
    let list = saved.get(key).and_then(Value::as_array);
    list.into_iter().flatten().filter_map(Value::as_object)
}
