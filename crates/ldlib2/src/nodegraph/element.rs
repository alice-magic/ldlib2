//! The files directly in `model/` — what every element of a graph has, whatever its kind.
//!
//! # The flag sets
//!
//! Java writes all of these as enums or as objects in a list. What each becomes depends on whether
//! more than one can hold at a time:
//!
//! - [`Capabilities`] and [`ChangeHints`] are sets, merged and tested far more often than they are
//!   built, so they are bits behind named constants. A struct of twelve bools would spell out every
//!   union field by field. `ChangeHintList` was this set as an `ArrayList`, with six shared
//!   instances and copy-on-write to keep it from allocating; a byte needs none of it.
//! - [`ModelState`] is one thing or the other, so it stays an enum. Java leaves a new node's state
//!   null, and nothing tells that from enabled.
//! - `SpawnFlags` has one bit that means anything, `ORPHAN`: a node that is built but not in the
//!   graph. That is a [`NodeModel`](super::NodeModel) nobody has added, which is what
//!   [`GraphModel::instantiate`](super::GraphModel::instantiate) returns. No flag is left.
//!
//! # Change hints and `syncdata`
//!
//! [`syncdata`](crate::syncdata) marks which *field* of one object is dirty, by index in a
//! [`BitSet`](crate::syncdata::BitSet). A hint says which *aspect* of an element changed, so that its
//! widget knows what to redo. It has nothing for that, and nothing of it is written again here.
//!
//! # Placeholders
//!
//! In Java these are five classes and a list in the graph that nothing ever adds to, so what a graph
//! cannot resolve is dropped on load and gone with the next save. Here they work:
//!
//! - A node whose class is unknown is a [`NodeKind::Placeholder`](super::NodeKind::Placeholder). It is
//!   a node like any other, since wires end at it.
//! - The rest is a [`Placeholder`]: a variable or portal declaration some node asks for, and a wire
//!   that ends at a node which is not there.
//!
//! All are saved as they were found, so loading the graph once the missing part exists resolves them.

use glam::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use uuid::Uuid;

use super::port::PortKey;

/// `Capabilities` — what may be done to an element.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities(u16);

impl Capabilities {
    /// None at all.
    pub const NONE: Self = Self(0);
    /// `RENAMABLE`.
    pub const RENAMABLE: Self = Self(1);
    /// `DELETABLE`.
    pub const DELETABLE: Self = Self(1 << 1);
    /// `MOVABLE`.
    pub const MOVABLE: Self = Self(1 << 2);
    /// `SELECTABLE`.
    pub const SELECTABLE: Self = Self(1 << 3);
    /// `COLLAPSIBLE`.
    pub const COLLAPSIBLE: Self = Self(1 << 4);
    /// `RESIZABLE`.
    pub const RESIZABLE: Self = Self(1 << 5);
    /// `DROPPABLE`.
    pub const DROPPABLE: Self = Self(1 << 6);
    /// `COPIABLE`.
    pub const COPIABLE: Self = Self(1 << 7);
    /// `COLORABLE`.
    pub const COLORABLE: Self = Self(1 << 8);
    /// `ASCENDABLE`.
    pub const ASCENDABLE: Self = Self(1 << 9);
    /// `NEEDS_CONTAINER`.
    pub const NEEDS_CONTAINER: Self = Self(1 << 10);
    /// `DISABLEABLE`.
    pub const DISABLEABLE: Self = Self(1 << 11);

    /// `PlaceholderModelHelper.setPlaceholderCapabilities` — it can be picked and thrown away.
    pub const PLACEHOLDER: Self = Self::DELETABLE.with(Self::SELECTABLE);

    /// `DeclarationModel`'s, and so a variable's and a portal's.
    pub const DECLARATION: Self = Self::PLACEHOLDER
        .with(Self::DROPPABLE)
        .with(Self::COPIABLE)
        .with(Self::RENAMABLE);

    /// `setCapability(capability, true)`.
    pub const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// `setCapability(capability, false)`.
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// `hasCapability`, and with it `isDeletable`, `isMovable` and the other ten. All of them, when
    /// `other` is more than one.
    pub const fn has(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

/// `ChangeHint` and `ChangeHintList` — what about an element changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ChangeHints(u8);

impl ChangeHints {
    /// Nothing changed.
    pub const NONE: Self = Self(0);
    /// `UNSPECIFIED` — anything could have. It takes the place of whatever else is known.
    pub const UNSPECIFIED: Self = Self(1);
    /// `DATA` — its value.
    pub const DATA: Self = Self(1 << 1);
    /// `LAYOUT` — where it is, or how large.
    pub const LAYOUT: Self = Self(1 << 2);
    /// `STYLE` — how it looks.
    pub const STYLE: Self = Self(1 << 3);
    /// `GRAPH_TOPOLOGY` — what it is connected to.
    pub const GRAPH_TOPOLOGY: Self = Self(1 << 4);
    /// `GROUPING` — what is in it, for a group.
    pub const GROUPING: Self = Self(1 << 5);

    /// `add` and `addRange`.
    pub const fn union(self, other: Self) -> Self {
        let both = self.0 | other.0;
        if both & Self::UNSPECIFIED.0 != 0 {
            Self::UNSPECIFIED
        } else {
            Self(both)
        }
    }

    /// `self` when `condition` holds, else nothing.
    pub(super) const fn when(self, condition: bool) -> Self {
        if condition { self } else { Self::NONE }
    }

    /// `hasChange` and `hasAnyChange` — whether any of `needles` may have happened.
    pub const fn has_any(self, needles: Self) -> bool {
        self.0 & (needles.0 | Self::UNSPECIFIED.0) != 0
    }

    /// `isSupersetOf` — whether these say everything `needles` does. Only an unspecified change says
    /// as much as an unspecified one.
    pub const fn is_superset_of(self, needles: Self) -> bool {
        self.0 & Self::UNSPECIFIED.0 != 0 || needles.0 & !self.0 == 0
    }

    /// Whether nothing changed.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// `ModelState`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModelState {
    /// `ENABLED`.
    #[default]
    Enabled,
    /// `DISABLED`.
    Disabled,
}

/// Names anything a change can be about.
///
/// In Java that is the uid of a `GraphElementModel`, which ports and previews are as well. A port has
/// a [`PortKey`] here. `NodePreviewModel` is gone: all it held was a copy of the node's
/// [`preview_expanded`](super::NodeSettings::preview_expanded), but a widget still draws it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ElementId {
    /// Any element with a uid of its own.
    Model(Uuid),
    /// A port.
    Port(PortKey),
    /// The preview panel of this node.
    Preview(Uuid),
}

/// An element that is edited by handing out the whole of it, see
/// [`GraphModel::edit_node`](super::GraphModel::edit_node).
pub(super) trait Edited: Clone {
    /// Put back what the edit was not allowed to change.
    fn restrain(&mut self, before: &Self);

    /// What the edit did.
    fn changes_since(&self, before: &Self) -> ChangeHints;
}

/// `DeclarationModel` — what a wire portal's two ends have in common.
///
/// A variable extends this in Java. It has its own struct here, since the name is all they share.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DeclarationModel {
    /// `uid`.
    pub uid: Uuid,
    /// `name`.
    #[serde(default)]
    pub name: String,
    /// `capabilities`.
    #[serde(skip, default = "declaration_capabilities")]
    pub capabilities: Capabilities,
}

fn declaration_capabilities() -> Capabilities {
    Capabilities::DECLARATION
}

impl DeclarationModel {
    /// `instantiatePortalDeclaration`.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            uid: Uuid::new_v4(),
            name: name.into(),
            capabilities: Capabilities::DECLARATION,
        }
    }
}

/// `IPlaceHolder` — something the graph refers to and does not have.
#[derive(Clone, Debug, PartialEq)]
pub struct Placeholder {
    /// The uid of what is missing, so that it is found when it turns up.
    pub uid: Uuid,
    /// What is missing.
    pub kind: PlaceholderKind,
    /// `PlaceholderData`.
    pub data: PlaceholderData,
}

/// Which of Java's placeholder classes this is.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaceholderKind {
    /// `VariableDeclarationPlaceholder`.
    Variable,
    /// `PortalDeclarationPlaceholder`.
    Portal,
    /// `WirePlaceHolder`, with the wire as it was saved.
    Wire(Map<String, Value>),
}

/// `PlaceholderData` — where what is missing belongs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaceholderData {
    /// `groupName` — the group a variable was in. It goes back there.
    pub group_name: Option<String>,
    /// `position` — where in the graph the first node is that needs it.
    pub position: Vec2,
}

/// `ContextualMenuItem` — a line in an element's right-click menu.
///
/// What it does is not in here. Java's items are constants without an action, and the view tells them
/// apart by name to give them one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContextualMenuItem {
    /// `getName` — a translation key.
    pub name: &'static str,
    /// `getPriority` — its place in the menu.
    pub priority: i32,
}

/// `ContextualMenuHelpers`.
impl ContextualMenuItem {
    /// `CREATE_STICKY_NOTE_ITEM`, for the canvas itself.
    pub const CREATE_STICKY_NOTE: Self = Self::new("graph.create_sticky_note", 102);
    const DELETE: Self = Self::new("graph.delete", 400);
    const FRAME_SELECTION: Self = Self::new("graph.frame_selection", 500);

    /// `COMMON_GRAPH_ELEMENT_MENU_ITEMS`.
    pub const COMMON: [Self; 12] = [
        Self::new("graph.create_placemat", 100),
        Self::new("graph.create_subgraph_from_selection", 101),
        Self::new("graph.cut", 200),
        Self::new("graph.copy", 201),
        Self::new("graph.paste", 202),
        Self::new("graph.paste_as_new", 203),
        Self::new("graph.rename", 300),
        Self::new("graph.duplicate", 301),
        Self::DELETE,
        Self::FRAME_SELECTION,
        Self::new("graph.color_picker", 600),
        Self::new("graph.align_and_distribute", 700),
    ];

    /// `AbstractNodeModel.CONTEXTUAL_MENU_ITEMS`, which a node has as well.
    pub const NODE: [Self; 6] = [
        Self::new("graph.delete_and_reconnect", 401),
        Self::new("graph.edit_subtitle", 0),
        Self::new("graph.bypass_node", 1),
        Self::new("graph.disable_node", 2),
        Self::new("graph.disconnect_all_wires", 3),
        Self::new("graph.toggle_collapse", 5),
    ];

    /// `WireReroutePointModel.MENU_ITEMS`. A dot has nothing to rename, copy or colour.
    pub const REROUTE_POINT: [Self; 2] = [Self::DELETE, Self::FRAME_SELECTION];

    const fn new(name: &'static str, priority: i32) -> Self {
        Self { name, priority }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capabilities_are_a_set() {
        let some = Capabilities::MOVABLE.with(Capabilities::DELETABLE);
        assert!(some.has(Capabilities::MOVABLE) && some.has(Capabilities::DELETABLE));
        assert!(!some.has(Capabilities::COPIABLE));
        assert!(
            !some.has(Capabilities::MOVABLE.with(Capabilities::COPIABLE)),
            "all of them, not any"
        );
        assert_eq!(some.without(Capabilities::MOVABLE), Capabilities::DELETABLE);
        assert_eq!(
            some.without(Capabilities::COPIABLE),
            some,
            "taking away what is not there"
        );
    }

    #[test]
    fn an_unspecified_change_swallows_the_rest() {
        let known = ChangeHints::DATA.union(ChangeHints::LAYOUT);
        assert!(known.has_any(ChangeHints::DATA));
        assert!(!known.has_any(ChangeHints::STYLE));
        assert!(known.has_any(ChangeHints::STYLE.union(ChangeHints::LAYOUT)));

        let unknown = known.union(ChangeHints::UNSPECIFIED);
        assert_eq!(unknown, ChangeHints::UNSPECIFIED);
        assert!(unknown.has_any(ChangeHints::GROUPING));
        assert_eq!(unknown.union(ChangeHints::DATA), ChangeHints::UNSPECIFIED);
    }

    #[test]
    fn a_superset_says_at_least_as_much() {
        let known = ChangeHints::DATA.union(ChangeHints::LAYOUT);
        assert!(known.is_superset_of(ChangeHints::DATA));
        assert!(known.is_superset_of(ChangeHints::NONE));
        assert!(!ChangeHints::DATA.is_superset_of(known));
        assert!(ChangeHints::UNSPECIFIED.is_superset_of(known));
        assert!(!known.is_superset_of(ChangeHints::UNSPECIFIED));
        assert!(!ChangeHints::NONE.has_any(known) && ChangeHints::NONE.is_empty());
    }
}
