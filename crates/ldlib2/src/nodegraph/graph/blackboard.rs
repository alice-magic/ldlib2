//! The variables of a graph and the groups they are in — what the editor's blackboard shows.
//!
//! **Deviations.**
//!
//! - `deleteGroups` in Java registers the groups it is meant to remove, and never calls the method that
//!   would: a deleted group is still there. Here it goes, with what is in it.
//! - A group outside every section would not be saved. A new one is put into the first, and moved from
//!   there.
//! - `isContainerGraph` rules out variables that are an input or an output, but not both. Here it is
//!   all three.

use std::collections::HashSet;

use serde_json::Value;
use uuid::Uuid;

use super::nodes::edited;
use super::{ElementsByType, GraphModel, LogLevel};
use crate::nodegraph::element::{Capabilities, ChangeHints, ElementId};
use crate::nodegraph::types::Constant;
use crate::nodegraph::variable::{
    GroupModel, ModifierFlags, VariableCreationInfos, VariableDeclarationModel, VariableKind,
    VariableScope,
};

/// `DEFAULT_SECTION_NAME`.
const DEFAULT_SECTION: &str = "";

/// `region Variable Declaration`.
impl GraphModel {
    /// `sanitizeSubgraphVariableModifiers` — what is left of the modifiers in a graph that does not
    /// support every kind.
    pub(super) fn sanitize(&self, modifiers: ModifierFlags) -> ModifierFlags {
        let kinds = self.graph.subgraph_variable_kinds();
        ModifierFlags::from_bits(
            modifiers.reads() && kinds.contains(&VariableKind::Input),
            modifiers.writes() && kinds.contains(&VariableKind::Output),
        )
    }

    /// `createGraphVariableDeclaration` and `createVariable`. The name gets a number when it is taken.
    ///
    /// `None` when the uid is taken, or for an input or output of a graph that cannot have any.
    pub fn create_variable(&mut self, infos: VariableCreationInfos) -> Option<Uuid> {
        let uid = infos.uid.unwrap_or_else(Uuid::new_v4);
        let modifiers = self.sanitize(infos.modifiers);
        let is_taken = self.element(uid).is_some() && !self.placeholders.contains(uid);
        let is_refused = self.graph.is_container_graph() && modifiers != ModifierFlags::None;
        if is_taken || is_refused {
            return None;
        }
        let mut scope = infos.scope;
        if scope == VariableScope::Exposed && !self.graph.allow_exposed_variable_creation() {
            scope = VariableScope::Local;
            let message = "The graph has no exposed variables. This one is local.";
            self.report(LogLevel::Warning, message, uid);
        }
        let mut variable = VariableDeclarationModel {
            uid,
            name: self.unique_variable_name(&infos.name),
            data_type: infos.data_type,
            initialization: infos.initialization,
            scope,
            show_on_inspector_only: false,
            description: String::new(),
            tooltips: Vec::new(),
            modifiers,
            flags: Default::default(),
            capabilities: Capabilities::DECLARATION,
        };
        if variable.initialization.is_none() {
            variable.initialization = self.initial_value(&variable);
        }
        self.add_variable(variable, infos.group, infos.index_in_group);
        Some(uid)
    }

    /// `createInitializationValue`.
    fn initial_value(&self, variable: &VariableDeclarationModel) -> Option<Constant> {
        let wanted = variable.data_type.has_values()
            && self.graph.variable_requires_initialization(variable);
        wanted.then(|| Constant::new(variable.data_type.clone(), self.graph.types()))
    }

    /// `addVariableDeclaration`, and into a group. If nodes were waiting for it they get their ports
    /// back, and if a group was, it stays there.
    pub(super) fn add_variable(
        &mut self,
        variable: VariableDeclarationModel,
        group: Option<Uuid>,
        index: Option<usize>,
    ) {
        let uid = variable.uid;
        self.variables.insert(uid, variable);
        self.note_new(ElementId::Model(uid));
        let was_missing = self.placeholders.remove(uid).is_some();
        if group.is_some() || self.parent_group(uid).is_none() {
            let group = group.filter(|group| self.groups.contains(*group));
            let group = group.unwrap_or_else(|| self.default_section());
            self.insert_item(group, uid, index);
        }
        if was_missing {
            for node in self.references(uid) {
                self.define_node(node);
            }
        }
    }

    /// `generateGraphVariableDeclarationUniqueName`.
    pub(super) fn unique_variable_name(&self, name: &str) -> String {
        let taken: HashSet<_> = self.variables.iter().map(|v| v.name.as_str()).collect();
        let numbered = (0..).map(|n| format!("{name}.{n}"));
        let mut names = std::iter::once(name.to_string()).chain(numbered);
        names
            .find(|name| !taken.contains(name.as_str()))
            .unwrap_or_default()
    }

    /// The setters of `VariableDeclarationModel` — hand out the variable, and bring along what depends
    /// on it, which is its nodes. The nodes of the graph around this one are seen to by
    /// [`edit_local_subgraph`](Self::edit_local_subgraph). False when nothing changed.
    ///
    /// A new type brings a new initial value, unless `edit` sets one of that type.
    pub fn edit_variable(
        &mut self,
        uid: Uuid,
        edit: impl FnOnce(&mut VariableDeclarationModel),
    ) -> bool {
        let Some(before) = self.variables.get(uid).cloned() else {
            return false;
        };
        let graph = self.graph.clone();
        let sanitized = |modifiers| self.sanitize(modifiers);
        let mut after = before.clone();
        edit(&mut after);
        after.modifiers = sanitized(after.modifiers);
        let retyped = after.data_type != before.data_type;
        let initial = after.initialization.as_ref();
        if retyped && initial.is_none_or(|c| c.type_handle != after.data_type) {
            let wanted =
                after.data_type.has_values() && graph.variable_requires_initialization(&after);
            after.initialization =
                wanted.then(|| Constant::new(after.data_type.clone(), graph.types()));
        }
        let hints = edited(&mut self.variables, uid, |variable| {
            *variable = after.clone()
        });
        if hints.is_empty() {
            return false;
        }
        self.note_changed(ElementId::Model(uid), hints);

        let turned = after.modifiers != before.modifiers;
        let renamed = after.name != before.name;
        let described = after.custom_tooltips() != before.custom_tooltips();
        for node in self.references(uid) {
            let hints = ChangeHints::STYLE.when(renamed || described);
            self.note_changed(ElementId::Model(node), hints);
            if retyped || turned {
                self.define_node(node);
            }
        }
        true
    }

    /// `getInitializationModel().trySetValue(value)`. False when it has none, or its type cannot hold
    /// `value`.
    pub fn set_variable_value(&mut self, uid: Uuid, value: &Value) -> bool {
        let graph = self.graph.clone();
        let mut is_held = false;
        self.edit_variable(uid, |variable| {
            if let Some(constant) = &mut variable.initialization {
                is_held = constant.try_set(value, graph.types());
            }
        });
        is_held
    }

    /// `canCreateVariableNode` — an output is written in one place, unless it is the flow.
    pub fn can_create_variable_node(&self, uid: Uuid) -> bool {
        self.variables.get(uid).is_some_and(|variable| {
            !variable.data_type.has_values()
                || variable.modifiers != ModifierFlags::Write
                || self.references(uid).is_empty()
        })
    }

    /// `isUsed` — whether a node that stands for it is connected to anything.
    pub fn is_variable_used(&self, uid: Uuid) -> bool {
        let mut nodes = self.references(uid).into_iter();
        nodes.any(|node| !self.connected_wires(node).is_empty())
    }

    /// `deleteVariableDeclarations`, always with the nodes that stand for them.
    pub fn delete_variables(&mut self, variables: &[Uuid]) {
        for uid in variables {
            if !self.can(*uid, Capabilities::DELETABLE) {
                continue;
            }
            let nodes = self.references(*uid);
            if self.variables.remove(*uid).is_none() {
                continue;
            }
            self.take_out_of_group(*uid);
            self.note_deleted(ElementId::Model(*uid));
            self.delete_nodes(&nodes);
        }
    }
}

/// `region Group`.
impl GraphModel {
    /// `getSectionModel(getVariableSection(…))` — where a variable goes that is put nowhere.
    pub(super) fn default_section(&mut self) -> Uuid {
        let named = self.sections().find(|s| s.name == DEFAULT_SECTION);
        if let Some(section) = named.or_else(|| self.sections().next()) {
            return section.uid;
        }
        self.add_group(GroupModel::section(DEFAULT_SECTION))
    }

    /// `createSection`.
    pub fn create_section(&mut self, name: &str) -> Uuid {
        self.add_group(GroupModel::section(name))
    }

    /// `createGroup` — a group with `items` in it. A uid that is no variable or group is skipped.
    pub fn create_group(&mut self, name: &str, items: &[Uuid]) -> Uuid {
        let group = self.add_group(GroupModel::new(name));
        let section = self.default_section();
        self.insert_item(section, group, None);
        for item in items {
            self.insert_item(group, *item, None);
        }
        group
    }

    pub(super) fn add_group(&mut self, group: GroupModel) -> Uuid {
        let uid = group.uid;
        self.groups.insert(uid, group);
        self.note_new(ElementId::Model(uid));
        uid
    }

    /// `getParentGroup`.
    pub fn parent_group(&self, item: Uuid) -> Option<Uuid> {
        let mut groups = self.groups.iter();
        let parent = groups.find(|group| group.items.contains(&item));
        parent.map(|group| group.uid)
    }

    /// `isInGroup` — whether `item` is in `group`, or in a group that is.
    pub fn is_in_group(&self, item: Uuid, group: Uuid) -> bool {
        let mut above =
            std::iter::successors(self.parent_group(item), |uid| self.parent_group(*uid));
        above.any(|uid| uid == group)
    }

    /// `getSection`. A section is its own. An item can be dragged within its section, which is what
    /// `acceptsDraggedModel` asks.
    pub fn section(&self, item: Uuid) -> Option<Uuid> {
        let top = std::iter::successors(Some(item), |uid| self.parent_group(*uid)).last()?;
        let group = self.groups.get(top)?;
        group.is_section.then_some(top)
    }

    /// `insertItem` — move a variable or a group into `group`, at the end without an `index`.
    ///
    /// False, with nothing changed, when either does not exist, the item is a section, or `group` is
    /// the item or in it.
    pub fn insert_item(&mut self, group: Uuid, item: Uuid, index: Option<usize>) -> bool {
        let is_item = self.variables.contains(item)
            || self.placeholders.contains(item)
            || self.groups.get(item).is_some_and(|group| !group.is_section);
        let into_itself = group == item || self.is_in_group(group, item);
        if !is_item || into_itself || !self.groups.contains(group) {
            return false;
        }
        self.take_out_of_group(item);
        if let Some(group) = self.groups.get_mut(group) {
            let index = index.unwrap_or(usize::MAX).min(group.items.len());
            group.items.insert(index, item);
        }
        self.note_changed(ElementId::Model(group), ChangeHints::GROUPING);
        true
    }

    /// `removeItem`.
    pub(super) fn take_out_of_group(&mut self, item: Uuid) {
        let parent = self.parent_group(item);
        if let Some(group) = parent.and_then(|uid| self.groups.get_mut(uid)) {
            let uid = group.uid;
            group.items.retain(|other| *other != item);
            self.note_changed(ElementId::Model(uid), ChangeHints::GROUPING);
        }
    }

    /// `deleteGroups`, with what is in them.
    pub fn delete_groups(&mut self, groups: &[Uuid]) {
        for uid in groups {
            if !self.can(*uid, Capabilities::DELETABLE) || !self.groups.contains(*uid) {
                continue;
            }
            let inside = ElementsByType::of(self, &[*uid]);
            self.delete_variables(&inside.variables);
            for group in inside.groups {
                // Something in there that cannot be deleted moves up.
                let left = self.groups.get(group).map(|g| g.items.clone());
                let left = left.unwrap_or_default();
                let left = left.into_iter().filter(|i| !self.groups.contains(*i));
                for item in left.collect::<Vec<_>>() {
                    let section = self.default_section();
                    self.insert_item(section, item, None);
                }
                self.take_out_of_group(group);
                self.groups.remove(group);
                self.note_deleted(ElementId::Model(group));
            }
        }
    }
}
