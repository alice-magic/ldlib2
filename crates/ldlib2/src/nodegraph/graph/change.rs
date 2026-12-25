//! `GraphChangeDescription`, `ElementsByType` and `GraphLogger` — what the graph tells others about.

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::{ElementRef, GraphModel};
use crate::nodegraph::element::{ChangeHints, ElementId};

/// `GraphChangeDescription` — which elements were added, deleted and changed since it was last taken.
///
/// It is for whoever draws the graph, and it is not undo, see [the module](crate::nodegraph). What
/// the graph writes in here is not tidied up: something added and deleted again is in both sets.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphChangeDescription {
    /// `getNewModels`.
    pub new_models: HashSet<ElementId>,
    /// `getDeletedModels`.
    pub deleted_models: HashSet<ElementId>,
    /// `getChangedModels`.
    pub changed_models: HashMap<ElementId, ChangeHints>,
}

impl GraphChangeDescription {
    /// `addNewModel`.
    pub fn add_new(&mut self, id: ElementId) {
        self.new_models.insert(id);
    }

    /// `addDeletedModel`.
    pub fn add_deleted(&mut self, id: ElementId) {
        self.deleted_models.insert(id);
    }

    /// `addChangedModel`. The hints add up.
    pub fn add_changed(&mut self, id: ElementId, hints: ChangeHints) {
        if !hints.is_empty() {
            let known = self.changed_models.entry(id).or_default();
            *known = known.union(hints);
        }
    }

    /// `union`.
    pub fn union(&mut self, other: Self) {
        self.new_models.extend(other.new_models);
        self.deleted_models.extend(other.deleted_models);
        for (id, hints) in other.changed_models {
            self.add_changed(id, hints);
        }
    }

    /// Whether nothing happened.
    pub fn is_empty(&self) -> bool {
        self.new_models.is_empty()
            && self.deleted_models.is_empty()
            && self.changed_models.is_empty()
    }

    /// What changed about the element with this uid.
    pub fn hints(&self, uid: Uuid) -> ChangeHints {
        let hints = self.changed_models.get(&ElementId::Model(uid));
        hints.copied().unwrap_or_default()
    }
}

/// `ElementsByType` — a selection, sorted by what is in it. A group brings along what it holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ElementsByType {
    /// `stickyNoteModels`.
    pub sticky_notes: Vec<Uuid>,
    /// `placematModels`.
    pub placemats: Vec<Uuid>,
    /// `variableDeclarationsModels`.
    pub variables: Vec<Uuid>,
    /// `groupModels`.
    pub groups: Vec<Uuid>,
    /// `wireModels`.
    pub wires: Vec<Uuid>,
    /// `wireReroutePointModels`.
    pub reroute_points: Vec<Uuid>,
    /// `nodeModels`.
    pub nodes: Vec<Uuid>,
    /// The placeholders, which Java leaves out and so cannot delete.
    pub placeholders: Vec<Uuid>,
}

impl ElementsByType {
    /// `new ElementsByType(elements)`. A uid the graph does not have is skipped.
    pub fn of(graph: &GraphModel, uids: &[Uuid]) -> Self {
        let mut found = Self::default();
        let mut seen = HashSet::new();
        let mut stack: Vec<Uuid> = uids.iter().rev().copied().collect();
        while let Some(uid) = stack.pop() {
            let Some(element) = graph.element(uid).filter(|_| seen.insert(uid)) else {
                continue;
            };
            let list = match element {
                ElementRef::Node(_) => &mut found.nodes,
                ElementRef::Wire(_) => &mut found.wires,
                ElementRef::ReroutePoint(_) => &mut found.reroute_points,
                ElementRef::Variable(_) => &mut found.variables,
                ElementRef::Group(group) => {
                    stack.extend(group.items.iter().rev());
                    &mut found.groups
                }
                ElementRef::Placemat(_) => &mut found.placemats,
                ElementRef::StickyNote(_) => &mut found.sticky_notes,
                ElementRef::Placeholder(_) => &mut found.placeholders,
                // It goes with the last of its nodes.
                ElementRef::Portal(_) => continue,
            };
            list.push(uid);
        }
        found
    }
}

/// `GraphLogger.Level`, the most serious first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum LogLevel {
    /// `ERROR`.
    Error,
    /// `WARNING`.
    Warning,
    /// `INFO`.
    Info,
}

/// `GraphLogger.Entry`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogEntry {
    /// `level`.
    pub level: LogLevel,
    /// `message`.
    pub message: String,
    /// `context` — the element it is about.
    pub element: Option<ElementId>,
}

/// `GraphLogger` — what is wrong with a graph.
///
/// The model logs to it as well, where Java's writes to the game's log and carries on.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphLogger {
    entries: Vec<LogEntry>,
}

impl GraphLogger {
    /// `log`. Saying the same thing again changes nothing: a node is defined many times over.
    pub fn log(&mut self, level: LogLevel, message: impl Into<String>, element: Option<ElementId>) {
        let entry = LogEntry {
            level,
            message: message.into(),
            element,
        };
        if !self.entries.contains(&entry) {
            self.entries.push(entry);
        }
    }

    /// `getEntries`.
    pub fn entries(&self) -> &[LogEntry] {
        &self.entries
    }

    /// `getSortedEntries` — the most serious first, otherwise as they came.
    pub fn sorted_entries(&self) -> Vec<&LogEntry> {
        let mut sorted: Vec<_> = self.entries.iter().collect();
        sorted.sort_by_key(|entry| entry.level);
        sorted
    }

    /// `isEmpty`.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptions_add_up() {
        let id = ElementId::Model(Uuid::from_u128(1));
        let mut first = GraphChangeDescription::default();
        first.add_changed(id.clone(), ChangeHints::NONE);
        assert!(first.is_empty(), "no change is no entry");
        first.add_changed(id.clone(), ChangeHints::DATA);

        let mut second = GraphChangeDescription::default();
        second.add_new(ElementId::Preview(Uuid::from_u128(1)));
        second.add_changed(id, ChangeHints::STYLE);
        first.union(second);
        assert_eq!(first.new_models.len(), 1);
        let both = ChangeHints::DATA.union(ChangeHints::STYLE);
        assert_eq!(first.hints(Uuid::from_u128(1)), both);
        assert_eq!(first.hints(Uuid::from_u128(2)), ChangeHints::NONE);
    }

    #[test]
    fn a_log_puts_errors_first_and_says_things_once() {
        let mut log = GraphLogger::default();
        log.log(LogLevel::Info, "a", None);
        log.log(LogLevel::Error, "b", None);
        log.log(LogLevel::Error, "c", None);
        log.log(LogLevel::Error, "b", None);
        let messages = |entries: Vec<&LogEntry>| -> Vec<String> {
            entries.iter().map(|e| e.message.clone()).collect()
        };
        assert_eq!(messages(log.entries().iter().collect()), ["a", "b", "c"]);
        assert_eq!(messages(log.sorted_entries()), ["b", "c", "a"]);
    }
}
