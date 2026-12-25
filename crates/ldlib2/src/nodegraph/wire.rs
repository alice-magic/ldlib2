//! `wire/` and `graph/PortWireIndex` — wires, the points they bend at, and finding them by port.
//!
//! A [`WireModel`] always has both ends. Java's may lack either, and every loop over them checks for
//! it; the only wires that really do are one being dragged, which is a [`GhostWireModel`], and one
//! whose node is gone, which is a [`Placeholder`](super::Placeholder). `addMissingPorts` returns two
//! nulls around a commented-out body, and `PortMigrationResult` describes them. Both are dropped;
//! loading a graph is what adds missing ports.
//!
//! # The index
//!
//! [`PortWireIndex`] is not geometry but a multimap, from a port to its wires in order. Its lists,
//! its incremental updates and its reordering are Java's. What is gone is being *dirty*. Java looks a
//! wire up by its port's current name, so any change to a node's ports may leave a wire filed under a
//! name it no longer has, and the index throws everything away to be safe. Here a wire holds the very
//! key it is filed under, and the two cannot part.

use std::collections::HashMap;

use glam::Vec2;
use uuid::Uuid;

use super::element::Capabilities;
use super::port::PortKey;

/// `WireSide`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WireSide {
    /// The output it starts at.
    From,
    /// The input it ends at.
    To,
}

impl WireSide {
    /// `getOpposite`.
    pub const fn opposite(self) -> Self {
        match self {
            Self::From => Self::To,
            Self::To => Self::From,
        }
    }
}

/// `ReorderType` — where a wire goes among the others at its port.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReorderType {
    /// `MOVE_FIRST`.
    First,
    /// `MOVE_UP` — one towards the first.
    Up,
    /// `MOVE_DOWN` — one towards the last.
    Down,
    /// `MOVE_LAST`.
    Last,
}

/// `WireModel`.
#[derive(Clone, Debug, PartialEq)]
pub struct WireModel {
    /// `uid`.
    pub uid: Uuid,
    /// `fromPort` — an output.
    pub from: PortKey,
    /// `toPort` — an input.
    pub to: PortKey,
    /// `bubbleText`. Not saved.
    pub bubble_text: Option<String>,
    /// `routeVia` — the last [`WireReroutePointModel`] on the way. The ones before it hang off it.
    pub route_via: Option<Uuid>,
    /// `capabilities`.
    pub capabilities: Capabilities,
}

impl WireModel {
    /// From an output to an input.
    pub fn new(from: PortKey, to: PortKey) -> Self {
        Self {
            uid: Uuid::new_v4(),
            from,
            to,
            bubble_text: None,
            route_via: None,
            capabilities: Capabilities::PLACEHOLDER
                .with(Capabilities::COPIABLE)
                .with(Capabilities::ASCENDABLE),
        }
    }

    /// `getPort`.
    pub fn port(&self, side: WireSide) -> &PortKey {
        match side {
            WireSide::From => &self.from,
            WireSide::To => &self.to,
        }
    }

    /// The end that is not `port`.
    pub fn other_end(&self, port: &PortKey) -> &PortKey {
        if self.from == *port {
            &self.to
        } else {
            &self.from
        }
    }
}

/// `GhostWireModel` — a wire being dragged. It is in no graph.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GhostWireModel {
    /// `fromPort`, when that end is connected.
    pub from: Option<PortKey>,
    /// `toPort`, when that end is connected.
    pub to: Option<PortKey>,
    /// `fromWorldPoint` — where it starts otherwise.
    pub from_point: Vec2,
    /// `toWorldPoint` — where it ends otherwise.
    pub to_point: Vec2,
}

/// `WireReroutePointModel` — a dot that wires are drawn through. It never changes what they connect.
///
/// Any number of wires may leave it, and they share the way up to it: a point knows only the one
/// [`upstream`](Self::upstream) of it, and the points of a graph are trees. The chains are walked by
/// [`GraphModel::reroute_chain`](super::GraphModel::reroute_chain).
#[derive(Clone, Debug, PartialEq)]
pub struct WireReroutePointModel {
    /// `uid`.
    pub uid: Uuid,
    /// `position` — the top left corner.
    pub position: Vec2,
    /// `upstream` — the point before this one, or `None` for the first after the port.
    pub upstream: Option<Uuid>,
    /// `capabilities`.
    pub capabilities: Capabilities,
}

impl WireReroutePointModel {
    /// `WIDTH` and `HEIGHT`.
    pub const SIZE: Vec2 = Vec2::new(24.0, 12.0);
    /// `DOT_SIZE` — how wide each of its two dots is.
    pub const DOT_SIZE: f32 = 7.0;
    /// `DOT_INSET` — how far each is from its side.
    pub const DOT_INSET: f32 = 2.0;

    /// A point with its corner at `position`.
    pub fn new(position: Vec2) -> Self {
        Self {
            uid: Uuid::new_v4(),
            position,
            upstream: None,
            capabilities: Capabilities::PLACEHOLDER.with(Capabilities::MOVABLE),
        }
    }

    /// `centerToPosition` — the corner of a point whose centre is `center`.
    pub fn center_to_position(center: Vec2) -> Vec2 {
        center - Self::SIZE / 2.0
    }

    /// `getCenter`.
    pub fn center(&self) -> Vec2 {
        self.position + Self::SIZE / 2.0
    }

    /// `getInputAnchor` — where the wire arrives: the middle of the left dot.
    pub fn input_anchor(&self) -> Vec2 {
        let x = Self::DOT_INSET + Self::DOT_SIZE / 2.0;
        self.position + Vec2::new(x, Self::SIZE.y / 2.0)
    }

    /// `getOutputAnchor` — where every branch leaves: the middle of the right dot.
    pub fn output_anchor(&self) -> Vec2 {
        let x = Self::SIZE.x - Self::DOT_INSET - Self::DOT_SIZE / 2.0;
        self.position + Vec2::new(x, Self::SIZE.y / 2.0)
    }
}

/// `PortWireIndex` — the wires at each port, in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PortWireIndex {
    wires_by_port: HashMap<PortKey, Vec<Uuid>>,
}

impl PortWireIndex {
    /// `reindex` — the index of these wires.
    pub fn of<'a>(wires: impl IntoIterator<Item = &'a WireModel>) -> Self {
        let mut index = Self::default();
        for wire in wires {
            index.wire_added(wire);
        }
        index
    }

    /// `getWiresForPort`.
    pub fn wires_for_port(&self, port: &PortKey) -> &[Uuid] {
        self.wires_by_port.get(port).map_or(&[], Vec::as_slice)
    }

    /// `wireAdded`. Adding one twice is adding it once.
    pub fn wire_added(&mut self, wire: &WireModel) {
        self.add(&wire.from, wire.uid);
        self.add(&wire.to, wire.uid);
    }

    /// `wireRemoved`.
    pub fn wire_removed(&mut self, wire: &WireModel) {
        self.remove(&wire.from, wire.uid);
        self.remove(&wire.to, wire.uid);
    }

    /// `wirePortsChanged` — one end of `wire` moved. It becomes the last at its new port.
    pub fn wire_port_changed(&mut self, wire: Uuid, old: &PortKey, new: &PortKey) {
        if old != new {
            self.remove(old, wire);
            self.add(new, wire);
        }
    }

    /// `portUniqueNameChanged` and `portDirectionChanged` — the wires at `old` are now at `new`. False
    /// when there are none.
    ///
    /// Whoever calls this gives the wires the new key as well.
    pub fn port_changed(&mut self, old: &PortKey, new: PortKey) -> bool {
        match self.wires_by_port.remove(old) {
            Some(wires) => self.wires_by_port.insert(new, wires).is_none(),
            None => false,
        }
    }

    /// `wireReordered` — among the wires at the port it starts from. False where Java throws, when it
    /// is not one of them.
    ///
    /// `reorderElements` can move several at once. It is only ever given one, and for one it is this.
    pub fn wire_reordered(&mut self, wire: &WireModel, order: ReorderType) -> bool {
        let Some(wires) = self.wires_by_port.get_mut(&wire.from) else {
            return false;
        };
        let Some(index) = wires.iter().position(|uid| *uid == wire.uid) else {
            return false;
        };
        let last = wires.len() - 1;
        let target = match order {
            ReorderType::First => 0,
            ReorderType::Up => index.saturating_sub(1),
            ReorderType::Down => (index + 1).min(last),
            ReorderType::Last => last,
        };
        wires.remove(index);
        wires.insert(target, wire.uid);
        true
    }

    fn add(&mut self, port: &PortKey, wire: Uuid) {
        let wires = self.wires_by_port.entry(port.clone()).or_default();
        if !wires.contains(&wire) {
            wires.push(wire);
        }
    }

    fn remove(&mut self, port: &PortKey, wire: Uuid) {
        if let Some(wires) = self.wires_by_port.get_mut(port) {
            wires.retain(|uid| *uid != wire);
            if wires.is_empty() {
                self.wires_by_port.remove(port);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wires(count: usize) -> (Vec<WireModel>, PortKey) {
        let from = PortKey::output(Uuid::new_v4(), "out");
        let to = |i| PortKey::input(Uuid::new_v4(), format!("in{i}"));
        let wires = (0..count).map(|i| WireModel::new(from.clone(), to(i)));
        (wires.collect(), from)
    }

    #[test]
    fn a_wire_is_found_at_both_ends_until_it_is_gone() {
        let (wires, from) = wires(2);
        let mut index = PortWireIndex::of(&wires);
        index.wire_added(&wires[0]);
        assert_eq!(index.wires_for_port(&from), [wires[0].uid, wires[1].uid]);
        assert_eq!(index.wires_for_port(&wires[1].to), [wires[1].uid]);

        index.wire_removed(&wires[1]);
        assert_eq!(index.wires_for_port(&from), [wires[0].uid]);
        assert!(index.wires_for_port(&wires[1].to).is_empty());
        index.wire_removed(&wires[0]);
        assert_eq!(index, PortWireIndex::default(), "no empty lists stay");
    }

    #[test]
    fn a_direction_is_part_of_the_port() {
        let node = Uuid::new_v4();
        let wire = WireModel::new(PortKey::output(node, "x"), PortKey::input(node, "x"));
        let index = PortWireIndex::of([&wire]);
        assert_eq!(index.wires_by_port.len(), 2);
    }

    #[test]
    fn moving_an_end_or_a_port_moves_the_entry() {
        let (mut wires, from) = wires(2);
        let mut index = PortWireIndex::of(&wires);
        let moved = PortKey::output(Uuid::new_v4(), "elsewhere");
        index.wire_port_changed(wires[0].uid, &from, &moved);
        wires[0].from = moved.clone();
        assert_eq!(index, PortWireIndex::of(&wires));

        let renamed = PortKey::output(from.node, "renamed");
        assert!(index.port_changed(&from, renamed.clone()));
        assert!(index.wires_for_port(&from).is_empty());
        assert_eq!(index.wires_for_port(&renamed), [wires[1].uid]);
        assert!(!index.port_changed(&from, renamed), "nothing is there now");
    }

    #[test]
    fn reordering_moves_one_and_keeps_the_rest_in_order() {
        let (wires, from) = wires(4);
        let order_after = |wire: usize, order| {
            let mut index = PortWireIndex::of(&wires);
            assert!(index.wire_reordered(&wires[wire], order));
            let place = |uid: &Uuid| wires.iter().position(|w| w.uid == *uid).unwrap();
            let order: Vec<_> = index.wires_for_port(&from).iter().map(place).collect();
            order
        };
        assert_eq!(order_after(2, ReorderType::First), [2, 0, 1, 3]);
        assert_eq!(order_after(2, ReorderType::Up), [0, 2, 1, 3]);
        assert_eq!(order_after(1, ReorderType::Down), [0, 2, 1, 3]);
        assert_eq!(order_after(1, ReorderType::Last), [0, 2, 3, 1]);
        assert_eq!(order_after(0, ReorderType::Up), [0, 1, 2, 3], "at the end");
        assert_eq!(order_after(3, ReorderType::Down), [0, 1, 2, 3]);

        let stranger = WireModel::new(from.clone(), wires[0].to.clone());
        let mut index = PortWireIndex::of(&wires);
        assert!(!index.wire_reordered(&stranger, ReorderType::First));
    }

    #[test]
    fn a_reroute_point_is_placed_by_its_centre() {
        let center = Vec2::new(100.0, 50.0);
        let point = WireReroutePointModel::new(WireReroutePointModel::center_to_position(center));
        assert_eq!(point.position, Vec2::new(88.0, 44.0));
        assert_eq!(point.center(), center);
        assert_eq!(point.input_anchor(), Vec2::new(93.5, 50.0));
        assert_eq!(point.output_anchor(), Vec2::new(106.5, 50.0));
    }
}
