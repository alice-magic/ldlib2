//! `region Copy/Paste`.
//!
//! What is copied has the form of a save with only the selection in it, so it can cross to another
//! graph, or wait in a file. Java writes the wires in a form of their own here, by port name instead
//! of port uid. A save does that anyway now.
//!
//! **Deviation.** Java leaves out a wire whose port the copy does not have: a part of a folded port, or
//! a missing one. The copy has such a port here too, as it would if it were loaded.

use std::collections::{HashMap, HashSet};

use glam::Vec2;
use serde_json::{Map, Value};
use uuid::Uuid;

use super::save::{SavedWire, from_object, objects, read, renew_uids, save_point, to_value};
use super::{ElementRef, GraphModel};
use crate::nodegraph::element::{DeclarationModel, ElementId};
use crate::nodegraph::node::{NodeKind, NodeModel, SubgraphTarget};
use crate::nodegraph::variable::VariableDeclarationModel;
use crate::nodegraph::widget::{PlacematModel, StickyNoteModel};
use crate::syncdata::PersistedSerializable;

/// `PasteResult`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PasteResult {
    /// `elements` — the new nodes, placemats and notes.
    pub elements: Vec<Uuid>,
    /// `oldToNewNodeMap` — what became of each copied node and block.
    pub nodes: HashMap<Uuid, Uuid>,
    /// `skipped` — the titles of the nodes this graph does not take.
    pub skipped: Vec<String>,
}

/// What the declarations of the copied graph are in this one.
#[derive(Default)]
struct Translation {
    variables: HashMap<Uuid, Uuid>,
    /// The names of those there is nothing for.
    unsupported: HashMap<Uuid, String>,
    subgraphs: HashMap<Uuid, Uuid>,
}

impl GraphModel {
    /// `copyElements` — nodes, placemats and notes, the wires between the nodes, and what the nodes
    /// refer to. Anything else among `uids` is skipped, and so is a block: it is copied with its
    /// context.
    pub fn copy_elements(&self, uids: &[Uuid]) -> Value {
        let mut nodes = Vec::new();
        let mut placemats = Vec::new();
        let mut notes = Vec::new();
        for uid in uids {
            match self.element(*uid) {
                Some(ElementRef::Node(node)) if node.kind.context().is_none() => nodes.push(node),
                Some(ElementRef::Placemat(placemat)) => placemats.push(to_value(placemat)),
                Some(ElementRef::StickyNote(note)) => notes.push(to_value(note)),
                _ => {}
            }
        }
        let covered = self.with_blocks(&nodes.iter().map(|node| node.uid).collect::<Vec<_>>());
        let wires = self.wires.iter();
        let wires = wires
            .filter(|wire| covered.contains(&wire.from.node) && covered.contains(&wire.to.node));
        let wires: Vec<_> = wires.collect();
        // Those that share a point still do when they are pasted.
        let points = wires.iter().flat_map(|w| self.reroute_chain(w.route_via));
        let used: HashSet<_> = points.collect();
        let points = self.reroute_points.iter();
        let points = points.filter(|point| used.contains(&point.uid));

        let declarations: HashSet<_> = nodes.iter().filter_map(|n| n.kind.declaration()).collect();
        let variables = self.variables.iter();
        let variables = variables.filter(|variable| declarations.contains(&variable.uid));
        let portals = self.portals.iter();
        let portals = portals.filter(|portal| declarations.contains(&portal.uid));
        let subgraphs = self.local_subgraphs.iter().filter(|graph| {
            let target = SubgraphTarget::Local(graph.uid);
            nodes.iter().any(|node| match &node.kind {
                NodeKind::Subgraph { target: shown, .. } => *shown == target,
                _ => false,
            })
        });

        let mut out = Map::new();
        let mut put = |key: &str, list: Vec<Value>| out.insert(key.into(), list.into());
        put("nodes", nodes.iter().map(|n| self.save_node(n)).collect());
        put("wires", wires.iter().map(|w| self.save_wire(w)).collect());
        put("reroutePoints", points.map(save_point).collect());
        put(
            "variables",
            variables.map(|v| self.save_variable(v)).collect(),
        );
        put("portals", portals.map(to_value).collect());
        put("placemats", placemats);
        put("stickyNotes", notes);
        put(
            "localSubGraphs",
            subgraphs.map(|graph| graph.save_as_subgraph()).collect(),
        );
        Value::Object(out)
    }

    /// `canPaste` — whether anything would come of pasting `copied`.
    pub fn can_paste(&self, copied: &Value) -> bool {
        let Some(copied) = copied.as_object() else {
            return false;
        };
        let has_any = |key| objects(copied, key).next().is_some();
        let mut nodes = objects(copied, "nodes");
        has_any("placemats")
            || has_any("stickyNotes")
            || nodes.any(|saved| self.takes(&self.read_node(saved, None).0))
    }

    /// `acceptsPastedNode`.
    fn takes(&self, node: &NodeModel) -> bool {
        match &node.kind {
            NodeKind::Placeholder { .. } => false,
            NodeKind::Subgraph { .. } => self.graph.allow_subgraph_creation(),
            kind => kind.portal().is_none() || self.graph.allow_portal_creation(),
        }
    }

    /// `pasteElements` and `pasteElementsWithMap` — add what [`copy_elements`](Self::copy_elements)
    /// returned, moved by `offset`.
    ///
    /// Everything pasted is new. A variable is not: one with the uid, or else with the name, type and
    /// modifiers, is taken to be the same, and only when there is none a copy is made.
    /// `accepts_external` is asked whether an external subgraph may be shown here, for a graph that
    /// would end up in itself.
    pub fn paste_elements(
        &mut self,
        copied: &Value,
        offset: Vec2,
        accepts_external: &dyn Fn(&str) -> bool,
    ) -> PasteResult {
        let mut result = PasteResult::default();
        let Some(copied) = copied.as_object() else {
            return result;
        };
        let translation = self.paste_declarations(copied);
        for saved in objects(copied, "nodes") {
            self.paste_node(saved, offset, &translation, accepts_external, &mut result);
        }
        let points = self.load_reroute_points(copied, Some(offset));
        for saved in objects(copied, "wires") {
            self.paste_wire(saved, &result.nodes, &points);
        }
        self.settle_ports();
        for saved in objects(copied, "placemats") {
            if let Some(placemat) = from_object::<PlacematModel>(saved) {
                let position = placemat.position + offset;
                result.elements.push(self.add_placemat(PlacematModel {
                    uid: Uuid::new_v4(),
                    position,
                    ..placemat
                }));
            }
        }
        for saved in objects(copied, "stickyNotes") {
            if let Some(note) = from_object::<StickyNoteModel>(saved) {
                let position = note.position + offset;
                result.elements.push(self.add_sticky_note(StickyNoteModel {
                    uid: Uuid::new_v4(),
                    position,
                    ..note
                }));
            }
        }
        // A wire that was not pasted leaves its points behind.
        self.sweep_reroute_points();
        result
    }

    /// Subgraphs, variables and portals: whatever the nodes will look for.
    fn paste_declarations(&mut self, copied: &Map<String, Value>) -> Translation {
        let mut translation = Translation::default();
        if self.graph.allow_subgraph_creation() {
            for saved in objects(copied, "localSubGraphs") {
                let class = read::<String>(saved, "graphClass");
                let clone = self.create_local_subgraph(class.as_deref());
                let (Some(old), Some(mut clone)) = (read(saved, "uid"), clone) else {
                    continue;
                };
                clone.set_resolver(self.resolver.clone());
                clone.load_from(saved);
                clone.uid = Uuid::new_v4();
                let new = self.add_local_subgraph(clone);
                translation.subgraphs.insert(old, new);
            }
        }
        let mut supported = None;
        for saved in objects(copied, "variables") {
            let Some(mut variable) = self.read_variable(saved) else {
                continue;
            };
            let old = variable.uid;
            let target = self.variable_like(&variable);
            let target = target.unwrap_or_else(|| {
                let types = supported.get_or_insert_with(|| self.variable_support_types());
                if !types.contains(&variable.data_type) {
                    translation.unsupported.insert(old, variable.name.clone());
                    return old;
                }
                variable.name = self.unique_variable_name(&variable.name);
                self.add_variable(variable.clone(), None, None);
                old
            });
            translation.variables.insert(old, target);
        }
        if self.graph.allow_portal_creation() {
            for saved in objects(copied, "portals") {
                let portal: Option<DeclarationModel> = from_object(saved);
                let is_new = |portal: &DeclarationModel| {
                    self.portals.get(portal.uid).is_none()
                        && (self.element(portal.uid).is_none()
                            || self.placeholders.contains(portal.uid))
                };
                if let Some(portal) = portal.filter(is_new) {
                    self.add_portal_declaration(portal);
                }
            }
        }
        translation
    }

    /// `findPasteTargetVariable`.
    fn variable_like(&self, copied: &VariableDeclarationModel) -> Option<Uuid> {
        let is_like = |variable: &&VariableDeclarationModel| {
            variable.name == copied.name
                && variable.data_type == copied.data_type
                && variable.modifiers == copied.modifiers
        };
        let same = self.variables.get(copied.uid);
        let like = same.or_else(|| self.variables.iter().find(is_like));
        like.map(|variable| variable.uid)
    }

    fn paste_node(
        &mut self,
        saved: &Map<String, Value>,
        offset: Vec2,
        translation: &Translation,
        accepts_external: &dyn Fn(&str) -> bool,
        result: &mut PasteResult,
    ) {
        let (mut node, mut blocks) = self.read_node(saved, None);
        let refused = match &mut node.kind {
            NodeKind::Variable { declaration } => {
                let name = translation.unsupported.get(declaration);
                if let Some(target) = translation.variables.get(declaration) {
                    *declaration = *target;
                }
                name.cloned()
            }
            NodeKind::Subgraph { target, .. } => {
                if let SubgraphTarget::Local(uid) = target
                    && let Some(clone) = translation.subgraphs.get(uid)
                {
                    *uid = *clone;
                }
                let target = target.clone();
                let accepted = self.shows(&target, accepts_external);
                (!accepted).then(|| node.settings.name.clone())
            }
            _ => None,
        };
        let is_lost = !self.takes(&node) || self.awaits_declaration(&node);
        if let Some(title) = refused.or_else(|| is_lost.then(|| saved_title(saved, &node))) {
            result.skipped.push(title);
            return;
        }
        blocks.retain(|block| {
            let is_known = !matches!(block.kind, NodeKind::Placeholder { .. });
            if !is_known {
                result.skipped.push(saved_title(saved, block));
            }
            is_known
        });
        result.nodes.extend(renew_uids(&mut node, &mut blocks));
        node.settings.position += offset;
        for block in blocks {
            if block.kind.has_preview() {
                self.note_new(ElementId::Preview(block.uid));
            }
            self.nodes.insert(block.uid, block);
        }
        result.elements.push(self.place_node(node));
    }

    /// Whether a node here may show `target`. A graph that cannot be found may turn out to be all right.
    fn shows(&self, target: &SubgraphTarget, accepts_external: &dyn Fn(&str) -> bool) -> bool {
        match target {
            SubgraphTarget::Local(uid) => self.local_subgraph(*uid).is_some(),
            SubgraphTarget::External(path) => {
                let is_accepted =
                    |inner: &GraphModel| self.subgraph_kind(inner.graph.name()).is_some();
                accepts_external(path) && self.with_subgraph(target, is_accepted).unwrap_or(true)
            }
        }
    }

    fn paste_wire(
        &mut self,
        saved: &Map<String, Value>,
        nodes: &HashMap<Uuid, Uuid>,
        points: &HashMap<Uuid, Uuid>,
    ) {
        let Some(wire) = from_object::<SavedWire>(saved) else {
            return;
        };
        let from = nodes.get(&wire.from_node_uid);
        let (Some(from), Some(to)) = (from, nodes.get(&wire.to_node_uid)) else {
            return;
        };
        self.place_wire(SavedWire {
            uid: Uuid::new_v4(),
            from_node_uid: *from,
            to_node_uid: *to,
            route_via: wire.route_via.and_then(|via| points.get(&via).copied()),
            ..wire
        });
    }
}

/// What to call a node that was not pasted: it is not in the graph to ask.
fn saved_title(saved: &Map<String, Value>, node: &NodeModel) -> String {
    let class = node.kind.node_type().map(|class| class.node.display_name());
    let title = node.settings.title.clone().or(class);
    let named = Some(node.settings.name.clone()).filter(|name| !name.is_empty());
    title
        .or(named)
        .or_else(|| read(saved, "nodeClass"))
        .or_else(|| read(saved, "_type"))
        .unwrap_or_default()
}
