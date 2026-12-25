//! `utils.HistoryStack` — undo and redo over whole states.
//!
//! The layout is the Java's: undo entries oldest to newest, then the current state, then what was
//! undone. The maximum size counts the current state and the undo entries. Redo is not counted.
//!
//! # Deviations
//!
//! - A size below one is refused with `None` or `false` instead of an `IllegalArgumentException`.
//! - A null state cannot be recorded. The Java lets one through, and every method then checks for it;
//!   here the only way to have no current state is not to have recorded one.
//! - `@Configurable` and `@ConfigNumber` on `maxSize` describe an editor field. Whoever builds that
//!   editor declares it, and should start its range at one: the Java's starts at zero, which the
//!   setter then throws on.

use std::collections::VecDeque;

/// `HistoryStack<T>`.
#[derive(Clone, Debug)]
pub struct HistoryStack<T> {
    undo: VecDeque<T>,
    redo: Vec<T>,
    current: Option<T>,
    max_size: usize,
    /// `isDedupeConsecutive` / `setDedupeConsecutive` — whether recording the current state again
    /// does nothing. On by default.
    pub dedupe_consecutive: bool,
}

impl<T> HistoryStack<T> {
    /// `new HistoryStack(maxSize)`. `None` when `max_size` is zero.
    pub fn new(max_size: usize) -> Option<Self> {
        (max_size > 0).then(|| Self {
            undo: VecDeque::new(),
            redo: Vec::new(),
            current: None,
            max_size,
            dedupe_consecutive: true,
        })
    }

    /// `clear` — forget everything, the current state included.
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.current = None;
    }

    /// `getCurrent` — `None` until something is recorded.
    pub fn current(&self) -> Option<&T> {
        self.current.as_ref()
    }

    /// `getUndoStack` with the current state after it, the oldest first.
    pub fn past(&self) -> impl DoubleEndedIterator<Item = &T> {
        self.undo.iter().chain(&self.current)
    }

    /// `replaceCurrent` — swap the current state without touching undo or redo, for loading.
    pub fn replace_current(&mut self, value: T) {
        self.current = Some(value);
    }

    /// `undo` — step back. False when there is nothing to step back to.
    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop_back() else {
            return false;
        };
        self.redo.extend(self.current.replace(previous));
        true
    }

    /// `redo` — step forward again. False when nothing was undone, or something was recorded since.
    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.extend(self.current.replace(next));
        // Only over capacity when the maximum was lowered after the undo.
        self.enforce_capacity();
        true
    }

    /// `canUndo`.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// `canRedo`.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// `getMaxSize`.
    pub fn max_size(&self) -> usize {
        self.max_size
    }

    /// `setMaxSize` — drops the oldest undo entries if there are now too many. False, with nothing
    /// changed, when `max_size` is zero.
    pub fn set_max_size(&mut self, max_size: usize) -> bool {
        if max_size == 0 {
            return false;
        }
        self.max_size = max_size;
        self.enforce_capacity();
        true
    }

    /// `undoSize`.
    pub fn undo_size(&self) -> usize {
        self.undo.len()
    }

    /// `redoSize`.
    pub fn redo_size(&self) -> usize {
        self.redo.len()
    }

    /// `trackedSize` — the undo entries and the current state, which is what the maximum limits.
    pub fn tracked_size(&self) -> usize {
        self.undo.len() + usize::from(self.current.is_some())
    }

    fn enforce_capacity(&mut self) {
        let excess = self.tracked_size().saturating_sub(self.max_size);
        self.undo.drain(..excess.min(self.undo.len()));
    }
}

impl<T: PartialEq> HistoryStack<T> {
    /// `record` — make `value` the current state and the old one an undo entry. Whatever was undone
    /// can no longer be redone.
    ///
    /// Recording the current state again does nothing at all while
    /// [`dedupe_consecutive`](Self::dedupe_consecutive) is on, so redo survives that.
    pub fn record(&mut self, value: T) {
        if self.dedupe_consecutive && self.current.as_ref() == Some(&value) {
            return;
        }
        self.undo.extend(self.current.replace(value));
        self.redo.clear();
        self.enforce_capacity();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recorded(max_size: usize, values: &[i32]) -> HistoryStack<i32> {
        let mut history = HistoryStack::new(max_size).unwrap();
        for &value in values {
            history.record(value);
        }
        history
    }

    #[test]
    fn an_empty_history_goes_nowhere() {
        let mut history = recorded(3, &[]);
        assert_eq!(history.current(), None);
        assert_eq!(history.tracked_size(), 0);
        assert!(!history.undo());
        assert!(!history.redo());

        // One state is a current state with nothing behind it.
        history.record(1);
        assert_eq!(history.current(), Some(&1));
        assert_eq!(history.tracked_size(), 1);
        assert!(!history.undo());
        assert_eq!(history.current(), Some(&1));
    }

    #[test]
    fn undo_and_redo_walk_the_same_states() {
        let mut history = recorded(10, &[1, 2, 3]);
        assert!(history.undo());
        assert!(history.undo());
        assert_eq!(history.current(), Some(&1));
        assert!(!history.can_undo());
        assert_eq!(history.redo_size(), 2);

        assert!(history.redo());
        assert_eq!(history.current(), Some(&2));
        assert!(history.redo());
        assert_eq!(history.current(), Some(&3));
        assert!(!history.can_redo());
        assert_eq!(history.undo_size(), 2);
    }

    #[test]
    fn recording_after_an_undo_drops_the_redo() {
        let mut history = recorded(10, &[1, 2]);
        history.undo();
        history.record(9);
        assert!(!history.can_redo());
        assert!(history.undo());
        assert_eq!(history.current(), Some(&1));
    }

    #[test]
    fn recording_the_current_state_again_changes_nothing() {
        let mut history = recorded(10, &[1, 1, 2]);
        assert_eq!(history.undo_size(), 1);

        history.undo();
        history.record(1);
        assert!(
            history.can_redo(),
            "a duplicate does not start a new branch"
        );

        history.dedupe_consecutive = false;
        history.record(1);
        assert_eq!(history.undo_size(), 1);
        assert!(!history.can_redo());
    }

    #[test]
    fn the_maximum_counts_the_current_state() {
        let mut history = recorded(3, &[1, 2, 3, 4, 5]);
        assert_eq!((history.tracked_size(), history.undo_size()), (3, 2));
        history.undo();
        history.undo();
        assert_eq!(history.current(), Some(&3), "the oldest two are gone");
        assert!(!history.can_undo());

        // A maximum of one is a current state and no undo.
        let history = recorded(1, &[1, 2]);
        assert_eq!(history.current(), Some(&2));
        assert!(!history.can_undo());
    }

    #[test]
    fn a_maximum_of_zero_is_refused() {
        assert!(HistoryStack::<i32>::new(0).is_none());
        let mut history = recorded(3, &[1, 2, 3]);
        assert!(!history.set_max_size(0));
        assert_eq!((history.max_size(), history.tracked_size()), (3, 3));
    }

    #[test]
    fn lowering_the_maximum_trims_now_and_on_redo() {
        let mut history = recorded(5, &[1, 2, 3, 4]);
        history.undo();
        history.undo();
        assert!(history.set_max_size(2));
        assert_eq!((history.undo_size(), history.redo_size()), (1, 2));

        // Redo entries are not trimmed, so stepping forward has to drop the oldest undo instead.
        history.redo();
        history.redo();
        assert_eq!(history.current(), Some(&4));
        assert_eq!(history.tracked_size(), 2);
        history.undo();
        assert_eq!(history.current(), Some(&3));
        assert!(!history.can_undo());
    }

    #[test]
    fn replacing_and_clearing() {
        let mut history = recorded(5, &[1, 2, 3]);
        history.undo();
        history.replace_current(20);
        assert_eq!((history.undo_size(), history.redo_size()), (1, 1));
        history.redo();
        history.undo();
        assert_eq!(history.current(), Some(&20));

        history.clear();
        assert_eq!(history.current(), None);
        assert!(!history.can_undo() && !history.can_redo());
    }
}
