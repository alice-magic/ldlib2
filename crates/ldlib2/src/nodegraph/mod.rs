//! `com.lowdragmc.lowdraglib2.nodegraphtookit.model` — the node graph's data, without its drawing.
//!
//! # One owner, and names instead of pointers
//!
//! Java's `GraphModel` is a web. A wire holds its ports, a port its node, a node its graph, and the
//! graph all of them, so any object can reach and change any other. That is why it is one class of
//! 169 KB with eighty more around it: every setter on every element has to find its way back to the
//! graph to say what changed.
//!
//! Here [`GraphModel`] owns every element and elements name each other by uid. That one decision
//! settles the rest:
//!
//! - **What an element is** is a closed set, so it is an enum. [`ElementRef`] has nine cases and
//!   [`NodeKind`] another nine, and `match` replaces `IMovable`, `IHasName`, `IHasElementColor`,
//!   `IHasDeclarationModel`, `ICustomNodeModel`, `IGraphElementContainer`, `ISingleInputPortNodeModel`
//!   and the `instanceof` chains that told them apart. A new kind is a compile error everywhere it
//!   is not handled, which an interface with a default method is not.
//! - **What a host brings** is an open set, so it is a trait. There are two, both object safe:
//!   [`Graph`], which is Java's `Graph` and the overridable half of `GraphModel` in one, and
//!   [`Node`], a user's node. Generics over the node type were the third choice. They would put one
//!   type in a graph that mixes dozens, and make every signature here carry a parameter.
//! - **What a port is called** is its [`PortKey`]: the node, the direction and the name. Java used
//!   that only as the key of its wire index, and gave the port a uid hashed from its type besides.
//!   A port that changed type then had a new identity, and had to be registered again, looked up by
//!   node and name on load, and re-keyed by hand so that a save would find it. A name that does not
//!   contain the type needs none of that.
//!
//! # Where the Java files went
//!
//! | File | Java |
//! |---|---|
//! | [`element`] | the interfaces directly in `model/`, the flag sets, the placeholders, the menu items |
//! | [`types`] | `constant/`, and as much of `api/type` as a constant stands on |
//! | [`port`] | `PortModel`, `PortModelImpl`, `OrderedPorts`, and the enums of `api/port` |
//! | [`definition`] | `node/definition/`, and `api/node/Node` |
//! | [`node`] | every other class in `node/` |
//! | [`wire`] | `wire/` and `graph/PortWireIndex` |
//! | [`variable`] | `variable/` and `group/`, since a group holds nothing but variables and groups |
//! | [`widget`] | `wiget/` |
//! | [`graph`] | `graph/` |
//! | [`gui`] | not of `model/`: the canvas the graph is edited on |
//! | [`editor`] | not of `model/` either: the files graphs are in, and an editor for those |
//!
//! Each is the unit its parts change together in. `GraphModel` is one type over several files, one
//! for each thing it does: hold, define, edit, wire, save, paste and configure.
//!
//! # Undo
//!
//! [`GraphChangeDescription`] says *which* elements an edit touched and nothing about what they were,
//! so it cannot take anything back. It is a notice to whoever draws the graph, and the graph keeps
//! its own. Undo is a [`HistoryStack`](crate::utils::history::HistoryStack) of saved graphs, as it is
//! in Java: record [`to_value`](crate::syncdata::PersistedSerializable::to_value) after an edit, and
//! [restore](crate::syncdata::SavePoint::restore) what the stack steps back to.
//! [`History`](gui::history::History) does both.
//!
//! # What was dropped
//!
//! - Everything that makes a widget: `createElementUI`, `IGraphElementUIModel`, node icons.
//! - `canExecuteCommand` and `onCommandExecuted`. Their argument is a `gui/command` class.
//! - The polymorphic port, which in Java is six `TODO`s around an `isAutomatic()` that is false.
//! - `UUID.randomUUID()` is [`Uuid::new_v4`](uuid::Uuid::new_v4). It never was `LDLib2.RANDOM`, and a
//!   seeded generator would hand two graphs the same uids.

pub mod definition;
pub mod editor;
pub mod element;
pub mod graph;
pub mod gui;
pub mod node;
pub mod port;
pub mod types;
pub mod variable;
pub mod widget;
pub mod wire;

pub use definition::{
    Node, NodeRole, NodeType, OptionDefinitionContext, OptionVisibility, PortBuilder,
    PortDefinitionContext, SubPort, SubPortLens,
};
pub use element::{
    Capabilities, ChangeHints, ContextualMenuItem, DeclarationModel, ElementId, ModelState,
    Placeholder, PlaceholderData, PlaceholderKind,
};
pub use graph::{
    ElementConfigurator, ElementRef, ElementsByType, Graph, GraphChangeDescription, GraphError,
    GraphLogger, GraphModel, GraphResolver, LogEntry, LogLevel, PasteResult,
};
pub use node::{CachedPort, NodeKind, NodeModel, NodeOption, NodeSettings, Portal, SubgraphTarget};
pub use port::{
    OrderedPorts, PortCapacity, PortConnectorUi, PortDirection, PortKey, PortModel,
    PortModelOptions, PortOrientation, PortType,
};
pub use types::{Constant, TypeHandle, TypeHandles, TypeInfo, ValueCodec};
pub use variable::{
    GroupModel, ModifierFlags, VariableCreationInfos, VariableDeclarationModel, VariableFlags,
    VariableKind, VariableScope,
};
pub use widget::{PlacematModel, StickyNoteModel};
pub use wire::{
    GhostWireModel, PortWireIndex, ReorderType, WireModel, WireReroutePointModel, WireSide,
};
