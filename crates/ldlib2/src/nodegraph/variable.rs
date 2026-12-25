//! `variable/` and `group/` — the variables a graph declares, and the folders they are sorted into.
//!
//! `VariableDeclarationModelBase` is an abstract class over [`VariableDeclarationModel`] and
//! `VariableDeclarationPlaceholder`, which holds the same fields and never means any of them. The
//! latter is a [`Placeholder`](super::Placeholder).
//!
//! A group lists what is in it. Java also gives every item a `parentGroup`, and the two have to be
//! kept in step; here the graph looks for the group that lists an item. `IGroupItemModel`'s
//! `getGroupItemInTargetGraph`, and `copyFrom` that calls it, have no caller.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::element::{Capabilities, ChangeHints, Edited};
use super::types::{Constant, TypeHandle};

/// `ModifierFlags` — what a variable is to a graph that uses this one as a subgraph.
///
/// Four names for two bits, and saved by name, so it stays the enum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ModifierFlags {
    /// `NONE` — nothing. It is this graph's own.
    #[default]
    None,
    /// `READ` — an input: the outer graph gives it its value.
    Read,
    /// `WRITE` — an output: the outer graph reads it.
    Write,
    /// `READ_WRITE` — both.
    ReadWrite,
}

impl ModifierFlags {
    /// From the two bits.
    pub const fn from_bits(reads: bool, writes: bool) -> Self {
        match (reads, writes) {
            (false, false) => Self::None,
            (true, false) => Self::Read,
            (false, true) => Self::Write,
            (true, true) => Self::ReadWrite,
        }
    }

    /// `hasFlag(READ)`.
    pub const fn reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }

    /// `hasFlag(WRITE)`.
    pub const fn writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// `VariableKind`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariableKind {
    /// Used within the graph.
    Local,
    /// Given by the outer graph.
    Input,
    /// Given to the outer graph.
    Output,
}

/// `VariableScope`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VariableScope {
    /// `UNKNOWN`.
    #[default]
    Unknown,
    /// `LOCAL` — used only within the graph.
    Local,
    /// `EXPOSED` — set through the global inspector.
    Exposed,
}

/// `VariableFlags`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VariableFlags {
    /// `NONE`.
    #[default]
    None,
    /// `GENERATED` — nobody made it by hand.
    Generated,
    /// `HIDDEN`.
    Hidden,
}

/// `VariableDeclarationModel`.
///
/// Changed through [`GraphModel::edit_variable`](super::GraphModel::edit_variable), which brings the
/// nodes that use it along.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariableDeclarationModel {
    /// `uid`.
    pub uid: Uuid,
    /// `name`.
    #[serde(default)]
    pub name: String,
    /// `dataTypeHandle`.
    #[serde(rename = "dataTypeId")]
    pub data_type: TypeHandle,
    /// `initializationModel` — the value it starts with. Written next to the rest by the graph, which
    /// knows the types.
    #[serde(skip)]
    pub initialization: Option<Constant>,
    /// `scope`.
    #[serde(default)]
    pub scope: VariableScope,
    /// `isShowOnInspectorOnly`.
    #[serde(default, rename = "isShowOnInspectorOnly")]
    pub show_on_inspector_only: bool,
    /// `description`.
    #[serde(default)]
    pub description: String,
    /// `tooltips` — set in code, and not saved.
    #[serde(skip)]
    pub tooltips: Vec<String>,
    /// `modifiers`.
    #[serde(default)]
    pub modifiers: ModifierFlags,
    /// `variableFlags`.
    #[serde(default, rename = "variableFlags")]
    pub flags: VariableFlags,
    /// `capabilities`.
    #[serde(skip, default = "variable_capabilities")]
    pub capabilities: Capabilities,
}

fn variable_capabilities() -> Capabilities {
    Capabilities::DECLARATION
}

impl VariableDeclarationModel {
    /// `getVariableKind`. One that is both an input and an output counts as local.
    pub fn kind(&self) -> VariableKind {
        match self.modifiers {
            ModifierFlags::Read => VariableKind::Input,
            ModifierFlags::Write => VariableKind::Output,
            ModifierFlags::None | ModifierFlags::ReadWrite => VariableKind::Local,
        }
    }

    /// `getCustomTooltips` — the description's lines, then the tooltips.
    pub fn custom_tooltips(&self) -> Vec<String> {
        let description = self.description.trim().lines().map(str::to_string);
        description.chain(self.tooltips.iter().cloned()).collect()
    }
}

impl Edited for VariableDeclarationModel {
    fn restrain(&mut self, before: &Self) {
        self.uid = before.uid;
    }

    fn changes_since(&self, before: &Self) -> ChangeHints {
        let same_but_tooltips = Self {
            tooltips: before.tooltips.clone(),
            ..self.clone()
        } == *before;
        ChangeHints::DATA
            .when(!same_but_tooltips)
            .union(ChangeHints::STYLE.when(self.tooltips != before.tooltips))
    }
}

/// `VariableCreationInfos` — what `createGraphVariableDeclaration` takes, too.
#[derive(Clone, Debug)]
pub struct VariableCreationInfos {
    /// `name`. A number is added when it is taken.
    pub name: String,
    /// `typeHandle`.
    pub data_type: TypeHandle,
    /// `scope`.
    pub scope: VariableScope,
    /// `modifiers`.
    pub modifiers: ModifierFlags,
    /// The value to start with, instead of the type's default.
    pub initialization: Option<Constant>,
    /// `group`. `None` is the section the graph starts with.
    pub group: Option<Uuid>,
    /// `indexInGroup`, or `None` for the end.
    pub index_in_group: Option<usize>,
    /// The uid, or `None` for a new one.
    pub uid: Option<Uuid>,
}

impl Default for VariableCreationInfos {
    fn default() -> Self {
        Self {
            name: String::new(),
            data_type: TypeHandle::FLOAT,
            scope: VariableScope::Local,
            modifiers: ModifierFlags::None,
            initialization: None,
            group: None,
            index_in_group: None,
            uid: None,
        }
    }
}

impl VariableCreationInfos {
    /// `createVariable(name, valueType, …, kind)`. An input or output is exposed.
    pub fn new(name: impl Into<String>, data_type: TypeHandle, kind: VariableKind) -> Self {
        let scope = match kind {
            VariableKind::Local => VariableScope::Local,
            VariableKind::Input | VariableKind::Output => VariableScope::Exposed,
        };
        let (reads, writes) = (kind == VariableKind::Input, kind == VariableKind::Output);
        Self {
            name: name.into(),
            data_type,
            scope,
            modifiers: ModifierFlags::from_bits(reads, writes),
            ..Self::default()
        }
    }
}

/// `GroupModel` and `SectionModel` — a folder of variables and other folders.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupModel {
    /// `uid`.
    pub uid: Uuid,
    /// `name`.
    pub name: String,
    /// `items` — variables and groups, in order.
    pub items: Vec<Uuid>,
    /// `instanceof SectionModel` — at the top, and not the user's to change.
    pub is_section: bool,
    /// `capabilities`.
    pub capabilities: Capabilities,
}

impl GroupModel {
    /// An empty group.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            uid: Uuid::new_v4(),
            name: name.into(),
            items: Vec::new(),
            is_section: false,
            capabilities: Capabilities::DECLARATION.with(Capabilities::COLLAPSIBLE),
        }
    }

    /// An empty section.
    pub fn section(name: impl Into<String>) -> Self {
        Self {
            is_section: true,
            capabilities: Capabilities::COLLAPSIBLE,
            ..Self::new(name)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn variable() -> VariableDeclarationModel {
        serde_json::from_value(json!({"uid": Uuid::nil(), "dataTypeId": "Float"})).unwrap()
    }

    #[test]
    fn modifiers_are_two_bits() {
        type M = ModifierFlags;
        for flags in [M::None, M::Read, M::Write, M::ReadWrite] {
            assert_eq!(M::from_bits(flags.reads(), flags.writes()), flags);
        }
        assert_eq!(json!(M::ReadWrite), json!("READ_WRITE"));
        let kind = |modifiers| {
            let variable = VariableDeclarationModel {
                modifiers,
                ..variable()
            };
            variable.kind()
        };
        assert_eq!(kind(M::Read), VariableKind::Input);
        assert_eq!(kind(M::Write), VariableKind::Output);
        assert_eq!(kind(M::ReadWrite), VariableKind::Local);
    }

    #[test]
    fn a_description_goes_before_the_tooltips() {
        let mut variable = variable();
        assert!(variable.custom_tooltips().is_empty());
        variable.tooltips = vec!["from code".into()];
        variable.description = "  two\nlines\n".into();
        assert_eq!(variable.custom_tooltips(), ["two", "lines", "from code"]);
    }

    #[test]
    fn an_edit_says_what_it_did() {
        let before = variable();
        let mut after = before.clone();
        after.tooltips.push("tip".into());
        assert_eq!(after.changes_since(&before), ChangeHints::STYLE);
        after.name = "named".into();
        assert!(after.changes_since(&before).has_any(ChangeHints::DATA));
        assert!(before.changes_since(&before).is_empty());
    }
}
