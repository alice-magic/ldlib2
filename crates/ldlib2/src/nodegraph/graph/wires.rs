//! The wires of a graph: making, moving and deleting them, what they connect, and the points they are
//! drawn through.
//!
//! **Deviations.**
//!
//! - Following a wire through portals, Java recurses for ever when an exit portal leads back into its
//!   own entry. Here each port is followed once.
//! - Java lets reroute points be linked into a ring and stops after 256 of them whenever it walks one.
//!   Here the link that would close a ring is refused, and a chain is as long as it is.

use std::collections::HashSet;

use glam::Vec2;
use uuid::Uuid;

use super::GraphModel;
use super::save::read;
use crate::nodegraph::element::{Capabilities, ChangeHints, ElementId, PlaceholderKind};
use crate::nodegraph::node::NodeKind;
use crate::nodegraph::port::{PortCapacity, PortDirection, PortKey, PortModel};
use crate::nodegraph::wire::{ReorderType, WireModel, WireReroutePointModel, WireSide};

/// What is connected to what.
impl GraphModel {
    /// `getWiresForPort`, in order.
    pub fn wires_for_port(&self, port: &PortKey) -> &[Uuid] {
        self.index.wires_for_port(port)
    }

    /// `PortModel.isConnected`.
    pub fn is_connected(&self, port: &PortKey) -> bool {
        !self.index.wires_for_port(port).is_empty()
    }

    /// `PortModel.getConnectedPorts` — the other end of each of its wires.
    pub fn connected_ports(&self, port: &PortKey) -> Vec<&PortKey> {
        let wires = self.index.wires_for_port(port).iter();
        let wires = wires.filter_map(|uid| self.wires.get(*uid));
        wires.map(|wire| wire.other_end(port)).collect()
    }

    /// `IPort.getConnectedPorts` — the same, but a wire that goes into a portal ends where the wires
    /// from its other side do.
    pub fn connected_ports_through_portals(&self, port: &PortKey) -> Vec<PortKey> {
        let mut found = Vec::new();
        self.follow(port, &mut HashSet::new(), &mut found);
        found
    }

    fn follow(&self, port: &PortKey, seen: &mut HashSet<PortKey>, found: &mut Vec<PortKey>) {
        if !seen.insert(port.clone()) {
            return;
        }
        for other in self.connected_ports(port) {
            let Some(node) = self.nodes.get(other.node) else {
                continue;
            };
            let far_side = match &node.kind {
                NodeKind::PortalEntry(portal) => self.exit_portals(portal.declaration),
                NodeKind::PortalExit(portal) => self.entry_portals(portal.declaration),
                _ => {
                    found.push(other.clone());
                    continue;
                }
            };
            for far in far_side.iter().filter_map(|uid| self.nodes.get(*uid)) {
                for port in far.all_ports() {
                    self.follow(&port.key, seen, found);
                }
            }
        }
    }

    /// `PortModel.isConnectedTo`, and `getAnyWireConnectedToPorts` — a wire between the two.
    pub fn wire_between(&self, a: &PortKey, b: &PortKey) -> Option<Uuid> {
        let mut wires = self.index.wires_for_port(a).iter();
        let joins = |uid: &&Uuid| self.wires.get(**uid).is_some_and(|w| w.other_end(a) == b);
        wires.find(joins).copied()
    }

    /// `getConnectedWires` of a node.
    pub fn connected_wires(&self, node: Uuid) -> Vec<Uuid> {
        let ports = self.nodes.get(node).into_iter().flat_map(|n| n.all_ports());
        let wires = ports.flat_map(|port| self.index.wires_for_port(&port.key));
        // One from the node to itself is at two of its ports.
        let mut seen = HashSet::new();
        wires.copied().filter(|wire| seen.insert(*wire)).collect()
    }

    /// `canAssignTo`, whichever of the two the wire would start from.
    pub(super) fn can_assign(&self, a: &PortModel, b: &PortModel) -> bool {
        match a.key.direction {
            PortDirection::Input => self.graph.can_assign_to(a, b),
            PortDirection::Output => self.graph.can_assign_to(b, a),
        }
    }

    /// `isCompatiblePort` — whether the user may draw a wire between the two.
    ///
    /// **Deviation.** Java means to refuse the two ends of one portal too, but compares the uid of a
    /// declaration with that of a node.
    pub fn is_compatible_port(&self, a: &PortKey, b: &PortKey) -> bool {
        let (Some(from), Some(to)) = (self.port(a), self.port(b)) else {
            return false;
        };
        let portal = |key: &PortKey| {
            let portal = self.nodes.get(key.node).and_then(|n| n.kind.portal());
            portal.map(|portal| portal.declaration)
        };
        a.node != b.node && (portal(a).is_none() || portal(a) != portal(b)) && self.fits(from, to)
    }

    /// The half of [`is_compatible_port`](Self::is_compatible_port) that only looks at the two ports. They
    /// need not be in the graph: the library asks for a node nobody has made yet.
    pub(in crate::nodegraph) fn fits(&self, a: &PortModel, b: &PortModel) -> bool {
        a.key.direction != b.key.direction
            && a.capacity() != PortCapacity::None
            && b.capacity() != PortCapacity::None
            && a.port_type == b.port_type
            && !a.is_missing()
            && self.can_assign(a, b)
    }

    /// `getPortsFitToConnectTo` — the ports of `node` that a wire from `port` could end at.
    pub fn compatible_ports(&self, node: Uuid, port: &PortKey) -> Vec<&PortModel> {
        let Some(node) = self.nodes.get(node) else {
            return Vec::new();
        };
        let candidates = node.ports(port.direction.opposite()).iter();
        let fits = |candidate: &&PortModel| self.is_compatible_port(port, &candidate.key);
        candidates.filter(fits).collect()
    }
}

/// Changing wires.
impl GraphModel {
    /// `createWire`. The two can be given either way around: a wire runs from the output to the input.
    ///
    /// Whether the types agree, or there is room for another wire, is not asked: Java leaves that to
    /// whoever draws it, see [`is_compatible_port`](Self::is_compatible_port). `None` when one of the
    /// ports does not exist, both are on the same side, or one takes no wires at all.
    pub fn create_wire(&mut self, a: &PortKey, b: &PortKey) -> Option<Uuid> {
        let (from, to) = match (a.direction, b.direction) {
            (PortDirection::Output, PortDirection::Input) => (a, b),
            (PortDirection::Input, PortDirection::Output) => (b, a),
            _ => return None,
        };
        let takes_wires = |port: &PortModel| port.capacity() != PortCapacity::None;
        if !self.port(from).is_some_and(takes_wires) || !self.port(to).is_some_and(takes_wires) {
            return None;
        }
        Some(self.add_wire(WireModel::new(from.clone(), to.clone())))
    }

    pub(super) fn add_wire(&mut self, wire: WireModel) -> Uuid {
        let uid = wire.uid;
        self.index.wire_added(&wire);
        self.note_new(ElementId::Model(uid));
        for port in [&wire.from, &wire.to] {
            self.note_port_wired(port);
        }
        self.wires.insert(uid, wire);
        uid
    }

    /// `WireModel.setPort` — move one end of a wire. False when it is there already, or cannot be:
    /// there is no such port, or it is on the wrong side.
    pub fn set_wire_port(&mut self, wire: Uuid, side: WireSide, port: &PortKey) -> bool {
        let direction = match side {
            WireSide::From => PortDirection::Output,
            WireSide::To => PortDirection::Input,
        };
        if port.direction != direction || self.port(port).is_none() {
            return false;
        }
        let Some(model) = self.wires.get_mut(wire).filter(|w| w.port(side) != port) else {
            return false;
        };
        let end = match side {
            WireSide::From => &mut model.from,
            WireSide::To => &mut model.to,
        };
        let old = std::mem::replace(end, port.clone());
        self.index.wire_port_changed(wire, &old, port);
        self.note_port_wired(&old);
        self.note_port_wired(port);
        self.note_changed(ElementId::Model(wire), ChangeHints::UNSPECIFIED);
        self.remove_unused_missing_port(&old);
        if side == WireSide::From {
            self.apply_order(port);
        }
        true
    }

    /// `deleteWires`. The points only these went through go with them.
    pub fn delete_wires(&mut self, wires: &[Uuid]) {
        let mut wires = wires.to_vec();
        wires.retain(|wire| self.can(*wire, Capabilities::DELETABLE));
        self.drop_wires(&wires);
    }

    /// The same, for wires that have lost an end and go whether they can be deleted or not.
    pub(super) fn drop_wires(&mut self, wires: &[Uuid]) {
        for uid in wires {
            let Some(wire) = self.wires.remove(*uid) else {
                continue;
            };
            self.index.wire_removed(&wire);
            self.note_deleted(ElementId::Model(*uid));
            for port in [&wire.from, &wire.to] {
                self.note_port_wired(port);
                self.remove_unused_missing_port(port);
            }
        }
        self.sweep_reroute_points();
    }

    /// The wires at a port changed. When it is a part of a folded one, that decides whether it is
    /// shown, and the node has to be drawn anew.
    fn note_port_wired(&mut self, key: &PortKey) {
        self.note_changed(ElementId::Port(key.clone()), ChangeHints::GRAPH_TOPOLOGY);
        let node = self.nodes.get(key.node);
        let port = node.and_then(|node| node.port(key.direction, &key.name));
        if let (Some(node), Some(port)) = (node, port)
            && !node.are_ancestors_expanded(port)
        {
            self.note_changed(ElementId::Model(key.node), ChangeHints::DATA);
        }
    }

    /// `reorderWire` — change a wire's place among those the flow leaves the port by. False for any
    /// other wire, whose order means nothing.
    pub fn reorder_wire(&mut self, wire: Uuid, order: ReorderType) -> bool {
        let Some(model) = self.wires.get(wire) else {
            return false;
        };
        let from = model.from.clone();
        if !self.port(&from).is_some_and(PortModel::orders_its_wires)
            || !self.index.wire_reordered(model, order)
        {
            return false;
        }
        self.apply_order(&from);
        for sibling in self.index.wires_for_port(&from).to_vec() {
            self.note_changed(ElementId::Model(sibling), ChangeHints::GRAPH_TOPOLOGY);
        }
        self.note_changed(ElementId::Port(from), ChangeHints::GRAPH_TOPOLOGY);
        true
    }

    /// `applyReorderToGraph` — put the wires of a port into the graph's list in the order the index has
    /// them, so that they are saved in it.
    ///
    /// With `[A, B, C, D, E]` in the graph and `[D, B]` at the port, those two are at 1 and 3, and end
    /// up as `[A, D, C, B, E]`.
    fn apply_order(&mut self, port: &PortKey) {
        if !self.port(port).is_some_and(PortModel::orders_its_wires) {
            return;
        }
        let ordered = self.index.wires_for_port(port);
        let members: HashSet<_> = ordered.iter().copied().collect();
        let slots = self.wires.uids_mut().iter_mut();
        let slots = slots.filter(|uid| members.contains(&**uid));
        for (slot, wire) in slots.zip(ordered) {
            *slot = *wire;
        }
    }
}

/// `WireReroutePointModel` — the points wires are drawn through.
impl GraphModel {
    /// `chainFrom` — the points up to `point`, the one nearest the port first.
    pub fn reroute_chain(&self, point: Option<Uuid>) -> Vec<Uuid> {
        let upstream = |uid: &Uuid| self.reroute_points.get(*uid).and_then(|p| p.upstream);
        let mut chain: Vec<_> = std::iter::successors(point, upstream).collect();
        chain.reverse();
        chain
    }

    /// `WireModel.getReroutePoints`.
    pub fn wire_reroute_points(&self, wire: Uuid) -> Vec<Uuid> {
        self.reroute_chain(self.wires.get(wire).and_then(|wire| wire.route_via))
    }

    /// `getWiresThroughReroutePoint`.
    pub fn wires_through(&self, point: Uuid) -> Vec<Uuid> {
        let through = |wire: &&WireModel| self.reroute_chain(wire.route_via).contains(&point);
        let wires = self.wires.iter().filter(through);
        wires.map(|wire| wire.uid).collect()
    }

    /// `getSourcePort` — where the wires through a point come from.
    pub fn reroute_source(&self, point: Uuid) -> Option<&PortKey> {
        let wire = *self.wires_through(point).first()?;
        self.wires.get(wire).map(|wire| &wire.from)
    }

    /// `createWireReroutePoint` — a point no wire goes through yet. Deleting any wire takes away the
    /// points that are still like that.
    pub fn create_reroute_point(&mut self, position: Vec2, upstream: Option<Uuid>) -> Uuid {
        let point = self.add_reroute_point(WireReroutePointModel::new(position));
        self.set_upstream(point, upstream);
        point
    }

    pub(super) fn add_reroute_point(&mut self, point: WireReroutePointModel) -> Uuid {
        let uid = point.uid;
        self.reroute_points.insert(uid, point);
        self.note_new(ElementId::Model(uid));
        uid
    }

    /// `setUpstream`. False, with nothing changed, when that is no point of this graph or already
    /// hangs off this one.
    pub fn set_upstream(&mut self, point: Uuid, upstream: Option<Uuid>) -> bool {
        let is_known = upstream.is_none_or(|uid| self.reroute_points.contains(uid));
        if !is_known || self.reroute_chain(upstream).contains(&point) {
            return false;
        }
        let Some(model) = self.reroute_points.get_mut(point) else {
            return false;
        };
        if model.upstream != upstream {
            model.upstream = upstream;
            self.note_changed(ElementId::Model(point), ChangeHints::LAYOUT);
        }
        true
    }

    /// `setRouteVia` — draw a wire through a point and all before it, or straight. False when there is
    /// no such wire or point.
    pub fn set_route(&mut self, wire: Uuid, via: Option<Uuid>) -> bool {
        if via.is_some_and(|point| !self.reroute_points.contains(point)) {
            return false;
        }
        let Some(model) = self.wires.get_mut(wire) else {
            return false;
        };
        if model.route_via != via {
            model.route_via = via;
            self.note_changed(ElementId::Model(wire), ChangeHints::LAYOUT);
        }
        true
    }

    /// `insertReroutePointOnWire` — bend a wire at `position`, before the point that is at `index` on
    /// it now. Past the last, only this wire bends; before that, all that share the way do.
    pub fn insert_reroute_point(
        &mut self,
        wire: Uuid,
        index: usize,
        position: Vec2,
    ) -> Option<Uuid> {
        let via = self.wires.get(wire)?.route_via;
        match self.reroute_chain(via).get(index).copied() {
            Some(downstream) => {
                let upstream = self.reroute_points.get(downstream)?.upstream;
                let point = self.create_reroute_point(position, upstream);
                self.set_upstream(downstream, Some(point));
                Some(point)
            }
            None => {
                let point = self.create_reroute_point(position, via);
                self.set_route(wire, Some(point));
                Some(point)
            }
        }
    }

    /// `setReroutePointSource` — take the wires through a point to another output. False when that is
    /// no output, or there are no such wires.
    pub fn set_reroute_source(&mut self, point: Uuid, source: &PortKey) -> bool {
        let wires = self.wires_through(point);
        let is_output = source.direction == PortDirection::Output;
        if wires.is_empty() || !is_output || self.port(source).is_none() {
            return false;
        }
        self.set_upstream(point, None);
        for wire in wires {
            self.set_wire_port(wire, WireSide::From, source);
        }
        // What was before the point may have led nowhere else.
        self.sweep_reroute_points();
        true
    }

    /// `deleteWireReroutePoints`. What hung off one hangs off the point before it.
    pub fn delete_reroute_points(&mut self, points: &[Uuid]) {
        for uid in points {
            if !self.can(*uid, Capabilities::DELETABLE) {
                continue;
            }
            let Some(point) = self.reroute_points.remove(*uid) else {
                continue;
            };
            for other in self.reroute_points.uids().to_vec() {
                let model = self.reroute_points.get(other);
                if model.is_some_and(|model| model.upstream == Some(*uid)) {
                    self.set_upstream(other, point.upstream);
                }
            }
            for wire in self.wires.uids().to_vec() {
                let model = self.wires.get(wire);
                if model.is_some_and(|model| model.route_via == Some(*uid)) {
                    self.set_route(wire, point.upstream);
                }
            }
            self.note_deleted(ElementId::Model(*uid));
        }
    }

    /// `sweepOrphanReroutePoints` — a point is only there for the wires through it, and for those that
    /// wait for their node.
    pub(super) fn sweep_reroute_points(&mut self) {
        if self.reroute_points.uids().is_empty() {
            return;
        }
        let mut used = HashSet::new();
        for wire in self.wires.iter() {
            used.extend(self.reroute_chain(wire.route_via));
        }
        for placeholder in self.placeholders.iter() {
            if let PlaceholderKind::Wire(saved) = &placeholder.kind {
                used.extend(self.reroute_chain(read(saved, "routeVia")));
            }
        }
        for uid in self.reroute_points.uids().to_vec() {
            if !used.contains(&uid) {
                self.reroute_points.remove(uid);
                self.note_deleted(ElementId::Model(uid));
            }
        }
    }
}
