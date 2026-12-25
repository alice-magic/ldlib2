//! `UndoableGraphCommand` and `HistoryStack` — taking back what was done to a graph.
//!
//! Java has three layers here. `IGraphCommand` is something to do. `IUndoableGraphCommand` is one that is
//! handed the history as well. `UndoableGraphCommand` is every one there is: it saves the graph, runs
//! `execute`, saves the graph again, and pushes two closures that load one or the other. So undo never was
//! in the commands. It is a list of saved graphs with a name each, and
//! [`HistoryStack`] is exactly that list: the state a command ended in
//! is the one the next began with, and is kept once.
//!
//! What is left is [`History`], which is that stack and the three things that have to happen around it:
//!
//! - **It begins with what is there.** A graph can be changed by others between two commands. The state
//!   before a command is what it is then, so undoing the command does not undo them too.
//! - **A command is done or not done.** One that fails halfway has its first half taken back, by loading
//!   what was there before. In Java it stays, and as nothing was pushed it cannot be undone either.
//! - **What changes nothing is no step.** The stack drops a state equal to the current one. Java pushes
//!   one for deleting nothing.
//!
//! What others do after an undo is not in what can be done again, as in Java: doing it again takes that
//! back, and one more undo brings it back.
//!
//! Loading replaces every element, so [`undo`](History::undo) says when it did, for whoever keeps
//! something about them.
//!
//! The graph as it is in its file is a [`SavePoint`], and every load goes through it. So
//! [`GraphModel::is_dirty`] is right after an undo as well, though a graph that was loaded takes itself
//! for saved.

use serde_json::Value;

use crate::nodegraph::graph::GraphModel;
use crate::syncdata::{PersistedSerializable, SavePoint};
use crate::utils::history::HistoryStack;

/// `HistoryStack.MAX_HISTORY_COUNT`, the current state included.
pub const MAX_HISTORY: usize = 20;

/// `IHistoryStack.HistoryItem` — a graph, and what was done to get there. Two are the same when the graph
/// is.
#[derive(Clone, Debug)]
struct Snapshot {
    name: String,
    graph: Value,
}

impl PartialEq for Snapshot {
    fn eq(&self, other: &Self) -> bool {
        self.graph == other.graph
    }
}

/// The undo of one graph, see [the module](self).
#[derive(Clone, Debug)]
pub struct History {
    /// `None` could only be for want of a capacity, which there is.
    states: Option<HistoryStack<Snapshot>>,
    /// The graph as it is in its file.
    saved: SavePoint,
}

impl History {
    /// `clearHistory`, and the push that `loadGraph` does after it: the graph as it is now is as far back
    /// as one gets.
    pub fn new(graph: &GraphModel) -> Self {
        let now = graph.to_value();
        let mut states = HistoryStack::new(MAX_HISTORY);
        if let Some(states) = &mut states {
            states.record(Snapshot {
                name: String::new(),
                graph: now.clone(),
            });
        }
        Self {
            states,
            saved: SavePoint::at(now),
        }
    }

    /// `UndoableGraphCommand.execute` — runs `edit` as one step of that name. When it fails, the graph is
    /// what it was, and there is no step.
    pub fn run<T, E>(
        &mut self,
        graph: &mut GraphModel,
        name: &str,
        edit: impl FnOnce(&mut GraphModel) -> Result<T, E>,
    ) -> Result<T, E> {
        let before = self.sync(graph);
        let result = edit(graph);
        let after = graph.to_value();
        match &result {
            Ok(_) => {
                if let Some(states) = &mut self.states {
                    states.record(Snapshot {
                        name: name.into(),
                        graph: after,
                    });
                }
            }
            Err(_) if after != before => {
                self.saved.restore(graph, &before);
            }
            Err(_) => {}
        }
        result
    }

    /// Makes the graph as it is now the current state, whoever changed it, and returns it.
    fn sync(&mut self, graph: &GraphModel) -> Value {
        let now = graph.to_value();
        if let Some(states) = &mut self.states {
            let name = states.current().map(|state| state.name.clone());
            states.replace_current(Snapshot {
                name: name.unwrap_or_default(),
                graph: now.clone(),
            });
        }
        now
    }

    /// `undo`. False when there is nothing to undo, and else the graph was loaded.
    pub fn undo(&mut self, graph: &mut GraphModel) -> bool {
        self.step(graph, HistoryStack::undo)
    }

    /// `redo`. False when there is nothing to do again, and else the graph was loaded.
    pub fn redo(&mut self, graph: &mut GraphModel) -> bool {
        self.step(graph, HistoryStack::redo)
    }

    fn step(
        &mut self,
        graph: &mut GraphModel,
        step: impl FnOnce(&mut HistoryStack<Snapshot>) -> bool,
    ) -> bool {
        self.sync(graph);
        let Some(states) = &mut self.states else {
            return false;
        };
        if !step(states) {
            return false;
        }
        if let Some(state) = states.current() {
            self.saved.restore(graph, &state.graph);
        }
        true
    }

    /// `canUndo`, by the name of what would be undone.
    pub fn undo_name(&self) -> Option<&str> {
        let states = self.states.as_ref().filter(|states| states.can_undo())?;
        states.current().map(|state| state.name.as_str())
    }

    /// `canRedo`.
    pub fn can_redo(&self) -> bool {
        self.states.as_ref().is_some_and(HistoryStack::can_redo)
    }

    /// Whether the graph differs from its file. [`GraphModel::is_dirty`] says the same, unless somebody
    /// else loaded something into it since the last step.
    pub fn is_dirty(&self, graph: &GraphModel) -> bool {
        let current = self.states.as_ref().and_then(HistoryStack::current);
        graph.is_dirty() || current.is_some_and(|state| self.saved.is_dirty(&state.graph))
    }

    /// `notifySaved` — the graph is in its file as it is now.
    pub fn mark_saved(&mut self, graph: &mut GraphModel) {
        graph.mark_saved();
        self.saved = SavePoint::at(self.sync(graph));
    }
}

#[cfg(test)]
/// Runs a command as the canvas would.
pub(super) fn run(
    history: &mut History,
    graph: &mut GraphModel,
    command: &super::command::Command,
) -> Result<super::command::Outcome, super::command::CommandError> {
    let measures = super::fixture::measure(graph);
    history.run(graph, command.name(), |graph| {
        command.execute(graph, &measures)
    })
}

#[cfg(test)]
mod tests {
    use glam::Vec2;
    use uuid::Uuid;

    use super::super::command::{Command, Outcome};
    use super::super::fixture::{graph, pair};
    use super::*;

    #[test]
    fn with_nothing_to_undo_nothing_happens() {
        let mut graph = graph();
        let [first, ..] = pair(&mut graph);
        let mut history = History::new(&graph);
        let before = graph.to_value();
        assert!(!history.undo(&mut graph) && !history.redo(&mut graph));
        assert_eq!((graph.to_value(), history.undo_name()), (before, None));

        // Nor is there a step for what changes nothing.
        let elements = vec![first];
        for command in [
            Command::Delete(Vec::new()),
            Command::Delete(vec![Uuid::new_v4()]),
            Command::Move {
                elements,
                offset: Vec2::ZERO,
            },
        ] {
            assert_eq!(
                run(&mut history, &mut graph, &command),
                Ok(Outcome::default())
            );
        }
        assert_eq!(history.undo_name(), None);
    }

    #[test]
    fn what_others_did_in_between_is_not_undone() {
        let mut graph = graph();
        let [first, second, _] = pair(&mut graph);
        let mut history = History::new(&graph);
        graph.rename(second, "By hand");
        let elements = vec![first];
        let command = Command::Move {
            elements,
            offset: Vec2::ONE,
        };
        run(&mut history, &mut graph, &command).unwrap();
        graph.rename(first, "By hand, too");

        assert!(history.undo(&mut graph));
        assert_eq!(graph.position(first), Some(Vec2::ZERO));
        let name = |graph: &GraphModel, uid| graph.node(uid).unwrap().settings.name.clone();
        assert_eq!(name(&graph, second), "By hand");
        assert!(history.redo(&mut graph));
        assert_eq!(
            name(&graph, first),
            "By hand, too",
            "and not lost by going there and back"
        );
    }

    #[test]
    fn a_new_command_ends_what_could_be_done_again() {
        let mut graph = graph();
        let mut history = History::new(&graph);
        for x in 0..30 {
            let command = Command::CreateStickyNote(Vec2::new(x as f32, 0.0));
            run(&mut history, &mut graph, &command).unwrap();
        }
        let mut steps = 0;
        while history.undo(&mut graph) {
            steps += 1;
        }
        assert_eq!((steps, graph.sticky_notes().count()), (MAX_HISTORY - 1, 11));
        assert!(history.can_redo());
        run(
            &mut history,
            &mut graph,
            &Command::CreateStickyNote(Vec2::ONE),
        )
        .unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    fn undoing_to_what_was_saved_is_saved() {
        let mut graph = graph();
        let mut history = History::new(&graph);
        assert!(!history.is_dirty(&graph));
        let note = Command::CreateStickyNote(Vec2::ZERO);
        run(&mut history, &mut graph, &note).unwrap();
        assert!(history.is_dirty(&graph));
        history.mark_saved(&mut graph);
        assert!(!history.is_dirty(&graph));
        assert!(history.undo(&mut graph));
        assert!(graph.is_dirty() && history.is_dirty(&graph));
        assert!(history.redo(&mut graph));
        assert!(!graph.is_dirty() && !history.is_dirty(&graph));
    }

    #[test]
    fn a_command_that_fails_leaves_the_graph_as_unsaved_as_it_was() {
        let mut graph = graph();
        let mut history = History::new(&graph);
        let fail = |history: &mut History, graph: &mut GraphModel| {
            let result = history.run(graph, "fail", |graph| {
                graph.create_sticky_note(Vec2::ONE);
                Err::<(), _>(())
            });
            assert_eq!(result, Err(()));
            graph.is_dirty()
        };
        assert!(!fail(&mut history, &mut graph));
        let note = Command::CreateStickyNote(Vec2::ZERO);
        run(&mut history, &mut graph, &note).unwrap();
        assert!(fail(&mut history, &mut graph));
        history.mark_saved(&mut graph);
        assert!(!fail(&mut history, &mut graph));
    }
}
