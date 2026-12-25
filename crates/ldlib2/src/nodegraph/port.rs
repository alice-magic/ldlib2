//! `PortModel`, `OrderedPorts` and `api/port` — where wires end.
//!
//! A port belongs to its node and is made anew each time the node is defined, so it has no setters:
//! what it looks like is what the definition says. Java reuses the objects between definitions, and
//! has to overwrite each field, null included, for a port not to inherit what an earlier one set.
//! `setPortId` and `setDirection` have no caller in Java either.
//!
//! The model's half of `IPort` that asks about wires is on [`GraphModel`](super::GraphModel).

use std::fmt;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::definition::SubPortLens;
use super::element::ChangeHints;
use super::types::TypeHandle;
use crate::configurator::core::Configurable;

/// `PortDirection`, less its `NONE`, which only an unfinished builder had.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PortDirection {
    /// `INPUT` — a wire ends here.
    Input,
    /// `OUTPUT` — a wire starts here.
    Output,
}

impl PortDirection {
    /// `getOpposite`.
    pub const fn opposite(self) -> Self {
        match self {
            Self::Input => Self::Output,
            Self::Output => Self::Input,
        }
    }
}

/// `PortOrientation` — which way wires leave the port.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortOrientation {
    /// At the left or right side of the node.
    #[default]
    Horizontal,
    /// At its top or bottom.
    Vertical,
}

/// `PortType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortType {
    /// `DEFAULT` — carries values or the flow of execution.
    #[default]
    Default,
    /// `STATE` — a state machine's transitions.
    State,
    /// `MISSING_PORT` — the node no longer has it, but a wire still ends there.
    Missing,
}

/// `PortCapacity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortCapacity {
    /// No wires.
    None,
    /// One wire.
    Single,
    /// Any number.
    Multiple,
}

/// `PortModelOptions`. Its values are masks in Java, but a port only ever holds one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PortModelOptions {
    /// `NONE`.
    #[default]
    None,
    /// `NO_EMBEDDED_CONSTANT` — an input that has no value of its own while nothing is connected.
    NoEmbeddedConstant,
    /// `HIDDEN`.
    Hidden,
    /// `NODE_OPTION` — not a port at all, but the value behind a [`NodeOption`](super::NodeOption).
    NodeOption,
}

/// `PortConnectorUI` — the names of the two icons a connector is drawn with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PortConnectorUi {
    /// `unconnectedIcon`.
    pub unconnected_icon: &'static str,
    /// `connectedIcon`.
    pub connected_icon: &'static str,
}

impl PortConnectorUi {
    /// `DEFAULT` — a dot.
    pub const DEFAULT: Self = Self {
        unconnected_icon: "radiobox_blank",
        connected_icon: "radiobox_marked",
    };
    /// `FLOW` — an arrow.
    pub const FLOW: Self = Self {
        unconnected_icon: "play_empty",
        connected_icon: "play_fill",
    };

    /// `getIcon`.
    pub const fn icon(&self, is_connected: bool) -> &'static str {
        if is_connected {
            self.connected_icon
        } else {
            self.unconnected_icon
        }
    }
}

impl Default for PortConnectorUi {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// `PortWireIndex.PortKey` — which port. See [the module](super) for why this is the only name one has.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PortKey {
    /// `nodeGuid`.
    pub node: Uuid,
    /// `direction`.
    pub direction: PortDirection,
    /// `portUniqueName`.
    pub name: String,
}

impl PortKey {
    /// The input called `name`.
    pub fn input(node: Uuid, name: impl Into<String>) -> Self {
        Self::new(node, PortDirection::Input, name)
    }

    /// The output called `name`.
    pub fn output(node: Uuid, name: impl Into<String>) -> Self {
        Self::new(node, PortDirection::Output, name)
    }

    /// The port called `name` on that side.
    pub fn new(node: Uuid, direction: PortDirection, name: impl Into<String>) -> Self {
        Self {
            node,
            direction,
            name: name.into(),
        }
    }
}

/// `PortModel` and `PortModelImpl`.
#[derive(Clone)]
pub struct PortModel {
    /// Which port this is.
    pub key: PortKey,
    /// `portId` — the name without the parent's.
    pub id: String,
    /// `parentPort`, by its name.
    pub parent: Option<String>,
    /// `title`, when it is not the id.
    pub title: Option<String>,
    /// `getCustomTooltips`.
    pub tooltips: Vec<String>,
    /// `dataTypeHandle`.
    pub data_type: TypeHandle,
    /// `portType`.
    pub port_type: PortType,
    /// `orientation`.
    pub orientation: PortOrientation,
    /// `options`.
    pub options: PortModelOptions,
    /// `portCapacity`, when it is not what [`capacity`](Self::capacity) works out.
    pub fixed_capacity: Option<PortCapacity>,
    /// `connectorUI`.
    pub connector: PortConnectorUi,
    /// `isExpandable` — whether the graph can show its parts as ports of their own.
    pub expandable: bool,
    /// `customTypeConfigurable`, and `None` for `configuratorEnabled` being false.
    pub configurable: Option<Configurable>,
    /// `computedConstant` — a sub port's value, as a part of its parent's.
    pub lens: Option<SubPortLens>,
}

impl PortModel {
    /// `computeUniqueName`. Java puts the parent's name last, and saves refer to it that way.
    pub fn unique_name(id: &str, parent: Option<&str>) -> String {
        match parent {
            Some(parent) => format!("{id}.{parent}"),
            None => id.to_string(),
        }
    }

    /// `getTitle`.
    pub fn title(&self) -> &str {
        self.title.as_deref().unwrap_or(&self.id)
    }

    /// `getPortCapacity`. An input takes one value but the flow may arrive from anywhere.
    pub fn capacity(&self) -> PortCapacity {
        if let Some(fixed) = self.fixed_capacity {
            return fixed;
        }
        let takes_one = self.port_type != PortType::State
            && self.key.direction == PortDirection::Input
            && self.data_type != TypeHandle::EXECUTION_FLOW;
        if takes_one {
            PortCapacity::Single
        } else {
            PortCapacity::Multiple
        }
    }

    /// Whether this only stands in for a port, see [`PortType::Missing`].
    pub fn is_missing(&self) -> bool {
        self.port_type == PortType::Missing
    }

    /// Whether the order of its wires means something: the flow leaves through them one by one. The
    /// half of `hasReorderableWires` that does not ask whether there are any.
    pub fn orders_its_wires(&self) -> bool {
        self.data_type == TypeHandle::EXECUTION_FLOW && self.key.direction == PortDirection::Output
    }

    /// `addMissingPort`, and `degradeToMissingPort` with the parent it had.
    pub(super) fn missing(key: PortKey, parent: Option<String>) -> Self {
        Self {
            id: key.name.clone(),
            key,
            parent,
            title: None,
            tooltips: Vec::new(),
            data_type: TypeHandle::MISSING_PORT,
            port_type: PortType::Missing,
            orientation: PortOrientation::Horizontal,
            options: PortModelOptions::NoEmbeddedConstant,
            fixed_capacity: None,
            connector: PortConnectorUi::DEFAULT,
            expandable: false,
            configurable: None,
            lens: None,
        }
    }

    /// What a new definition of the port changed.
    pub(super) fn changes_since(&self, before: &Self) -> ChangeHints {
        let data = self.data_type != before.data_type
            || self.port_type != before.port_type
            || self.orientation != before.orientation
            || self.options != before.options
            || self.fixed_capacity != before.fixed_capacity
            || self.expandable != before.expandable;
        let style = self.title != before.title
            || self.tooltips != before.tooltips
            || self.connector != before.connector;
        ChangeHints::DATA
            .when(data)
            .union(ChangeHints::STYLE.when(style))
    }
}

/// What it is and where, without the closures.
impl fmt::Debug for PortModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PortModel")
            .field("key", &self.key)
            .field("data_type", &self.data_type)
            .field("port_type", &self.port_type)
            .finish_non_exhaustive()
    }
}

/// `OrderedPorts` — a node's ports on one side, by name and in the order they are shown.
///
/// Java keeps a map, a list, and a second list of positions in the first, so that
/// `swapPortsOrder` need not move a port. Nothing calls that, and `getInputsByDisplayOrder` returns
/// the list that is *not* reordered. One list does it all: a node has a handful of ports, and moving
/// one is moving a value.
#[derive(Clone, Debug, Default)]
pub struct OrderedPorts {
    ports: Vec<PortModel>,
}

impl OrderedPorts {
    /// `size`.
    pub fn len(&self) -> usize {
        self.ports.len()
    }

    /// `isEmpty`.
    pub fn is_empty(&self) -> bool {
        self.ports.is_empty()
    }

    /// `get(key)`.
    pub fn get(&self, name: &str) -> Option<&PortModel> {
        self.ports.iter().find(|port| port.key.name == name)
    }

    /// `containsKey`.
    pub fn contains(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    /// `values().indexOf(port)`.
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.ports.iter().position(|port| port.key.name == name)
    }

    /// The iterator, in display order.
    pub fn iter(&self) -> std::slice::Iter<'_, PortModel> {
        self.ports.iter()
    }

    /// `add`. False, and nothing added, when there is one of that name: in Java the map then forgets
    /// a port the list still has.
    pub fn add(&mut self, port: PortModel) -> bool {
        self.insert_range(self.ports.len(), vec![port])
    }

    /// `insertRange`. False, and nothing added, when a name is taken or `index` is past the end.
    pub fn insert_range(&mut self, index: usize, ports: Vec<PortModel>) -> bool {
        let taken = |(i, port): (usize, &PortModel)| {
            let name = &port.key.name;
            self.contains(name) || ports[..i].iter().any(|other| other.key.name == *name)
        };
        if index > self.ports.len() || ports.iter().enumerate().any(taken) {
            return false;
        }
        self.ports.splice(index..index, ports);
        true
    }

    /// `remove`.
    pub fn remove(&mut self, name: &str) -> Option<PortModel> {
        self.index_of(name).map(|index| self.ports.remove(index))
    }

    /// `swapPortsOrder`. False when either is not here.
    pub fn swap(&mut self, a: &str, b: &str) -> bool {
        let (Some(a), Some(b)) = (self.index_of(a), self.index_of(b)) else {
            return false;
        };
        self.ports.swap(a, b);
        true
    }

    pub(super) fn at_mut(&mut self, index: usize) -> Option<&mut PortModel> {
        self.ports.get_mut(index)
    }
}

impl<'a> IntoIterator for &'a OrderedPorts {
    type Item = &'a PortModel;
    type IntoIter = std::slice::Iter<'a, PortModel>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(name: &str) -> PortModel {
        PortModel::missing(PortKey::input(Uuid::nil(), name), None)
    }

    fn ports(names: &[&str]) -> OrderedPorts {
        let mut ports = OrderedPorts::default();
        for name in names {
            assert!(ports.add(port(name)));
        }
        ports
    }

    fn names(ports: &OrderedPorts) -> Vec<&str> {
        ports.iter().map(|port| port.key.name.as_str()).collect()
    }

    #[test]
    fn inserting_and_removing_keeps_the_order() {
        let mut list = ports(&["a", "b", "c"]);
        assert!(list.insert_range(1, vec![port("x"), port("y")]));
        assert_eq!(names(&list), ["a", "x", "y", "b", "c"]);
        assert_eq!(list.remove("x").map(|p| p.id), Some("x".into()));
        assert!(list.remove("x").is_none());
        assert_eq!(names(&list), ["a", "y", "b", "c"]);
        assert_eq!(list.index_of("b"), Some(2));
    }

    #[test]
    fn a_name_is_taken_once() {
        let mut list = ports(&["a", "b"]);
        assert!(!list.add(port("a")));
        assert!(!list.insert_range(0, vec![port("x"), port("x")]));
        assert!(!list.insert_range(3, vec![port("x")]), "past the end");
        assert_eq!(names(&list), ["a", "b"], "all or nothing");
    }

    #[test]
    fn swapping_changes_what_is_shown() {
        let mut list = ports(&["a", "b", "c"]);
        assert!(list.swap("a", "c"));
        assert_eq!(names(&list), ["c", "b", "a"]);
        assert!(!list.swap("a", "nowhere"));
        assert_eq!(list.len(), 3);
    }

    #[test]
    fn how_many_wires_a_port_takes() {
        let typed = |direction, data_type, port_type| PortModel {
            key: PortKey::new(Uuid::nil(), direction, "p"),
            data_type,
            port_type,
            ..port("p")
        };
        use PortDirection::{Input, Output};
        let value = typed(Input, TypeHandle::FLOAT, PortType::Default);
        assert_eq!(value.capacity(), PortCapacity::Single);
        let flow = typed(Input, TypeHandle::EXECUTION_FLOW, PortType::Default);
        assert_eq!(flow.capacity(), PortCapacity::Multiple);
        let output = typed(Output, TypeHandle::FLOAT, PortType::Default);
        assert_eq!(output.capacity(), PortCapacity::Multiple);
        let state = typed(Input, TypeHandle::FLOAT, PortType::State);
        assert_eq!(state.capacity(), PortCapacity::Multiple);
        let none = PortModel {
            fixed_capacity: Some(PortCapacity::None),
            ..output
        };
        assert_eq!(none.capacity(), PortCapacity::None);
    }

    #[test]
    fn a_sub_port_is_named_after_its_parent() {
        assert_eq!(PortModel::unique_name("x", None), "x");
        assert_eq!(PortModel::unique_name("x", Some("pos")), "x.pos");
        assert_eq!(PortModel::unique_name("lo", Some("x.pos")), "lo.x.pos");
    }
}
