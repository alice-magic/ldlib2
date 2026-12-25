//! `HistoryView` and `IHistoryStack` — what was done, one line for each, and a click goes back to it.
//!
//! The stack is [`HistoryStack`], which the undo of the node graph is over as well. Java has a second one
//! here, two `java.util.Stack`s and which entry is current, for its entries are actions and not states.
//! They are here too, and that makes a difference in one place: a step of the stack says between which two
//! entries it went, and [`HistoryView::go`] runs what is to be run for that.
//!
//! The rows are the entries, in order, so that the entry an [undo](HistoryStack::undo_size) goes back to is
//! the row of that number. Java has a map from one to the other.
//!
//! # Records
//!
//! An [`EditAction::Record`] is the state after an edit, and undoing it is no different from doing it: see
//! [`configurator::core`](crate::configurator::core). So going back ends with doing the entry that is current
//! then, if it is one. The first is never undone, for before it there is nothing to go back to.
//!
//! In Java that is all, and with an entry of another kind in between the object stays as it was after the edit
//! that was undone. Here the last record of the same object before that is done as well.
//!
//! # Deviations
//!
//! - What pushes an entry says where from with a text, and a record does with the object it is of. In Java it
//!   is any object, and the inspector gives the row.
//! - `clearRedo` is gone. Nothing calls it.

use std::cell::{Cell, RefCell};

use crate::configurator::core::{EditAction, RecordAction};
use crate::gui::ui::elements::keywords::{TextWrap, Vertical};
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{self, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Own, Toolkit, method};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::widget::{EventKind, UIElement, Widget};
use crate::utils::history::HistoryStack;

const FULL: Length = Length::Percent(100.0);
/// `MAX_HISTORY_COUNT` — how many entries there are, with the current one.
pub const MAX_HISTORY: usize = 20;

/// `HistoryItem`.
#[derive(Clone)]
struct Entry {
    name: String,
    action: EditAction,
    source: Option<String>,
    /// Two entries are never the same, whatever they do.
    id: u64,
}

impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Entry {
    /// Whether `next` goes on with what this began.
    fn goes_on(&self, name: &str, action: &EditAction, source: Option<&str>) -> bool {
        let is_same_object = match (&self.action, action) {
            (EditAction::Record(own), EditAction::Record(next)) => own.same_target(next),
            (EditAction::Record(_), _) | (_, EditAction::Record(_)) => false,
            _ => true,
        };
        source.is_some() && self.source.as_deref() == source && self.name == name && is_same_object
    }
}

/// `HistoryView`. A widget.
pub struct HistoryView {
    kit: Toolkit,
    own: Own,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    stack: RefCell<Option<HistoryStack<Entry>>>,
    rows: RefCell<Vec<UIElement>>,
    /// `mergeable` — whether nothing ended the gesture the last entry is from.
    can_merge: Cell<bool>,
    next: Cell<u64>,
}

impl HistoryView {
    /// `new HistoryView(editor)`.
    pub fn new(kit: &Toolkit) -> Self {
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.layout().width(FULL).flex(Some(1.0));
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.port.layout().padding_all(1.0);
            view.port.style().set_background(Texture::default());
            view.container.layout().gap_all(1.0);
        }
        Self {
            kit: kit.clone(),
            own: Own::default(),
            scroller,
            stack: RefCell::new(HistoryStack::new(MAX_HISTORY)),
            rows: RefCell::default(),
            can_merge: Cell::new(false),
            next: Cell::new(0),
        }
    }

    fn read<R: Default>(&self, read: impl FnOnce(&HistoryStack<Entry>) -> R) -> R {
        self.stack.borrow().as_ref().map(read).unwrap_or_default()
    }

    // ---- looking ----

    /// The name of every entry, those that were undone as well.
    pub fn names(&self) -> Vec<String> {
        let rows = self.rows.borrow();
        let text = |row: &UIElement| {
            let text = row.widget::<TextElement>()?;
            let text = crate::gui::ui::elements::Bindable::value(text);
            Some(text.0.first()?.content.clone())
        };
        rows.iter().filter_map(text).collect()
    }

    /// `getCurrentHistory` — which of them the editor is at.
    pub fn current(&self) -> Option<usize> {
        self.read(|stack| stack.current().map(|_| stack.undo_size()))
    }

    /// `!undoStack.isEmpty()`, and more than the first in it.
    pub fn can_undo(&self) -> bool {
        self.read(HistoryStack::can_undo)
    }

    /// `!redoStack.isEmpty()`.
    pub fn can_redo(&self) -> bool {
        self.read(HistoryStack::can_redo)
    }

    // ---- pushing ----

    /// `setMaxHistoryCount`. False, with nothing changed, for none.
    pub fn set_max(&self, count: usize) -> bool {
        let mut stack = self.stack.borrow_mut();
        let is_set = stack
            .as_mut()
            .is_some_and(|stack| stack.set_max_size(count));
        drop(stack);
        self.trim_rows();
        is_set
    }

    /// The next entry is one of its own, whatever it is like: a mouse button went down, which begins another
    /// edit.
    pub fn end_gesture(&self) {
        self.can_merge.set(false);
    }

    /// `pushHistory` — something was done. With `execute` it is done now. What was undone before can not be
    /// done again.
    ///
    /// Several in a row with the same name and `source`, within one gesture, are one entry: a number that is
    /// dragged is one step back.
    pub fn push(&self, name: &str, action: EditAction, source: Option<&str>, execute: bool) {
        if execute {
            action.execute();
        }
        let mut borrowed = self.stack.borrow_mut();
        let Some(stack) = borrowed.as_mut() else {
            return;
        };
        let last = stack.current().filter(|_| self.can_merge.get()).cloned();
        let last = last.filter(|last| last.goes_on(name, &action, source));
        if let Some(last) = last {
            let action = match last.action {
                EditAction::Record(mut record) => {
                    record.update_snapshot();
                    EditAction::Record(record)
                }
                before => action.merge_execute_after(before),
            };
            stack.replace_current(Entry { action, ..last });
            return;
        }
        let kept = stack.tracked_size();
        self.next.set(self.next.get() + 1);
        stack.record(Entry {
            name: name.to_owned(),
            action,
            source: source.map(str::to_owned),
            id: self.next.get(),
        });
        drop(borrowed);
        self.can_merge.set(true);
        for undone in self.rows.borrow_mut().split_off(kept) {
            undone.remove_self();
        }
        self.add_row(name);
        self.trim_rows();
        self.paint();
    }

    /// `clearHistory`.
    pub fn clear(&self) {
        if let Some(stack) = self.stack.borrow_mut().as_mut() {
            stack.clear();
        }
        self.end_gesture();
        for row in self.rows.take() {
            row.remove_self();
        }
    }

    // ---- going ----

    /// `undo`. False when there is nothing before the current one.
    pub fn undo(&self) -> bool {
        let to = self.current().and_then(|current| current.checked_sub(1));
        to.is_some_and(|to| self.go(to))
    }

    /// `redo`. False when nothing was undone.
    pub fn redo(&self) -> bool {
        self.current().is_some_and(|current| self.go(current + 1))
    }

    /// `jumpToHistory` — undoes or does again what is between here and the entry of that number. False when
    /// there is no such one, or it is the current one.
    pub fn go(&self, to: usize) -> bool {
        let count = self.rows.borrow().len();
        let Some(from) = self.current().filter(|from| to < count && *from != to) else {
            return false;
        };
        self.end_gesture();
        let steps = from.abs_diff(to);
        let mut undone = Vec::new();
        for _ in 0..steps {
            // Nothing is borrowed while an action runs, which may push another entry.
            let step = |stack: &mut HistoryStack<Entry>| {
                let before = stack.current().cloned();
                if to < from {
                    stack.undo().then_some(before)?.map(|entry| (entry, true))
                } else {
                    stack.redo().then_some(())?;
                    stack.current().cloned().map(|entry| (entry, false))
                }
            };
            let entry = self.stack.borrow_mut().as_mut().and_then(step);
            match entry {
                Some((entry, true)) => {
                    entry.action.undo();
                    undone.push(entry.action);
                }
                Some((entry, false)) => {
                    entry.action.execute();
                }
                None => break,
            }
        }
        if to < from {
            for record in self.records_before(&undone) {
                record.execute();
            }
        }
        self.trim_rows();
        self.paint();
        true
    }

    /// The states to go back to once these were undone: the last one there is of each of their objects, and at
    /// the end the current entry, if that is one.
    fn records_before(&self, undone: &[EditAction]) -> Vec<RecordAction> {
        let stack = self.stack.borrow();
        let past = stack.iter().flat_map(HistoryStack::past);
        let past = past.map(|entry| &entry.action);
        let records: Vec<_> = past
            .enumerate()
            .filter_map(|(index, action)| match action {
                EditAction::Record(record) => Some((index, record)),
                _ => None,
            })
            .collect();
        let last_of = |action: &EditAction| {
            let EditAction::Record(undone) = action else {
                return None;
            };
            let mut before = records.iter().rev();
            before
                .find(|(_, record)| record.same_target(undone))
                .map(|(index, _)| *index)
        };
        let mut places: Vec<_> = undone.iter().filter_map(last_of).collect();
        places.extend(stack.as_ref().map(HistoryStack::undo_size));
        places.sort_unstable();
        places.dedup();
        let wanted = records.iter().filter(|(index, _)| places.contains(index));
        wanted.map(|(_, record)| (*record).clone()).collect()
    }

    // ---- rows ----

    fn add_row(&self, name: &str) {
        let (Some(own), Some(view)) = (self.own.get(), self.scroller.widget::<ScrollerView>())
        else {
            return;
        };
        let row = self.kit.element(TextElement::label(&self.kit));
        row.add_class("__history_row__");
        row.layout().width(FULL);
        row.style().set(P::VERTICAL_ALIGN, Vertical::Center);
        row.style().set(P::TEXT_WRAP, TextWrap::HoverRoll);
        if let Some(label) = row.widget::<TextElement>() {
            label.set_text(Text::from(name));
        }
        row.on(
            EventKind::MouseDown,
            method(&own, |history: &Self, event| {
                let place = {
                    let rows = history.rows.borrow();
                    rows.iter().position(|row| *row == event.current)
                };
                if let Some(place) = place.filter(|_| event.button == 0) {
                    history.go(place);
                }
            }),
        );
        view.container.add_child(&row);
        self.rows.borrow_mut().push(row);
    }

    /// `checkStackSize` — the oldest go when there are too many.
    fn trim_rows(&self) {
        let count = self.read(|stack| stack.tracked_size() + stack.redo_size());
        let mut rows = self.rows.borrow_mut();
        let excess = rows.len().saturating_sub(count);
        let gone: Vec<_> = rows.drain(..excess).collect();
        drop(rows);
        for row in gone {
            row.remove_self();
        }
    }

    /// Lights up the current one.
    fn paint(&self) {
        let current = self.current();
        for (index, row) in self.rows.borrow().iter().enumerate() {
            let is_lit = current == Some(index);
            let lit = is_lit.then(|| texture(skin::T_BLUE));
            row.style().set_overlay(lit.unwrap_or_default());
        }
    }
}

impl Widget for HistoryView {
    fn element_name(&self) -> &str {
        "history-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_child(&self.scroller);
    }
}

/// `recordSerializableObject` — what a history hears from an
/// [`Inspector`](crate::gui::ui::elements::inspector::Inspector).
pub(crate) fn record_into(history: &UIElement) -> impl Fn(&str, RecordAction) + 'static {
    let history = history.downgrade();
    move |name, record| {
        let history = history.upgrade();
        if let Some(history) = history.as_ref().and_then(UIElement::widget::<HistoryView>) {
            history.push(name, EditAction::Record(record), Some("inspector"), false);
        }
    }
}

/// One closure as an [`EditAction`] that puts `value` into a cell, and back.
#[cfg(test)]
pub(super) fn set_to(cell: &std::rc::Rc<Cell<i32>>, value: i32) -> EditAction {
    use std::rc::Rc;
    let (next, back, before) = (Rc::clone(cell), Rc::clone(cell), cell.get());
    EditAction::of(move || next.set(value), move || back.set(before))
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::gui::ui::elements::ReadStyle;
    use crate::gui::ui::elements::fixture::{Bench, click, of};
    use crate::gui::ui::widget::ModularUI;

    fn history(bench: &Bench) -> (UIElement, ModularUI) {
        let element = bench.tools.element(HistoryView::new(&bench.tools));
        element.layout().width(FULL).height(FULL);
        (element.clone(), bench.show(&element))
    }

    /// Which rows are lit.
    fn lit(own: &HistoryView) -> Vec<usize> {
        let rows = own.rows.borrow();
        let rows = rows.iter().enumerate();
        rows.filter(|(_, row)| row.texture(P::OVERLAY) != Texture::default())
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn a_history_with_nothing_in_it_goes_nowhere() {
        let bench = Bench::new();
        let (element, ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        assert!(!own.undo() && !own.redo() && !own.go(0) && !own.go(5));
        assert_eq!((own.current(), own.names().len()), (None, 0));
        assert!(!own.can_undo() && !own.can_redo());
        own.clear();

        // Before the first there is nothing to go back to, either.
        let number = Rc::new(Cell::new(0));
        own.push("first", set_to(&number, 1), None, true);
        assert_eq!((number.get(), own.current()), (1, Some(0)));
        assert!(!own.undo() && !own.can_undo() && !own.go(0));
        assert_eq!(number.get(), 1);
        ui.settle();
    }

    #[test]
    fn a_click_goes_back_to_what_is_there() {
        let bench = Bench::new();
        let (element, ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        let number = Rc::new(Cell::new(0));
        for value in 1..=4 {
            own.push(&format!("to {value}"), set_to(&number, value), None, true);
        }
        assert_eq!(own.names(), ["to 1", "to 2", "to 3", "to 4"]);
        assert_eq!((number.get(), lit(own)), (4, vec![3]));
        let press = |row: usize| {
            ui.settle();
            let row = own.rows.borrow()[row].clone();
            let at = row.position() + row.size() / 2.0;
            click(&ui, at.x, at.y);
        };
        press(1);
        assert_eq!(
            (number.get(), lit(own), own.current()),
            (2, vec![1], Some(1))
        );
        assert!(own.can_undo() && own.can_redo());
        press(1);
        assert_eq!(number.get(), 2);
        press(3);
        assert_eq!((number.get(), lit(own)), (4, vec![3]));
        assert!(!own.redo());
        assert!(own.undo() && own.undo() && own.undo() && !own.undo());
        assert_eq!(number.get(), 1);
        assert!(own.redo());
        assert_eq!(number.get(), 2);

        // Something else from here, and the way ahead is gone.
        own.push("other", set_to(&number, 9), None, true);
        assert_eq!(own.names(), ["to 1", "to 2", "other"]);
        assert!(!own.can_redo());
        own.undo();
        assert_eq!(number.get(), 2);
        own.clear();
        assert_eq!((own.names().len(), own.current()), (0, None));
        assert!(!own.undo());
    }

    #[test]
    fn the_oldest_go_when_there_are_too_many() {
        let bench = Bench::new();
        let (element, _ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        let number = Rc::new(Cell::new(0));
        for value in 1..=30 {
            own.push(&value.to_string(), set_to(&number, value), None, true);
        }
        let names = own.names();
        assert_eq!((names.len(), names[0].as_str()), (MAX_HISTORY, "11"));
        own.go(0);
        assert_eq!(
            (number.get(), own.can_undo(), lit(own)),
            (11, false, vec![0])
        );
        own.go(19);
        assert_eq!(number.get(), 30);
        assert!(own.set_max(2) && !own.set_max(0));
        assert_eq!(
            (own.names(), own.current()),
            (vec!["29".into(), "30".into()], Some(1))
        );
    }

    #[test]
    fn one_gesture_is_one_step() {
        let bench = Bench::new();
        let (element, _ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        let number = Rc::new(Cell::new(0));
        let push = |name: &str, value, source| own.push(name, set_to(&number, value), source, true);
        push("open", 1, None);
        for value in [2, 3, 4] {
            push("size", value, Some("row"));
        }
        assert_eq!(own.names(), ["open", "size"]);
        own.end_gesture();
        push("size", 5, Some("row"));
        push("size", 6, Some("other row"));
        push("name", 7, Some("other row"));
        push("name", 8, None);
        push("name", 9, None);
        assert_eq!(
            own.names(),
            ["open", "size", "size", "size", "name", "name", "name"]
        );
        own.go(1);
        assert_eq!(number.get(), 4);
        own.undo();
        assert_eq!(number.get(), 1, "all three at once");
        own.redo();
        assert_eq!(number.get(), 4);
        // Going back ends the gesture, too.
        own.go(6);
        push("name", 10, Some("x"));
        own.undo();
        push("name", 11, Some("x"));
        assert_eq!(own.names().len(), 8);
    }

    #[test]
    fn a_record_is_the_state_after_an_edit() {
        let bench = Bench::new();
        let (element, _ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        let object = Rc::new(RefCell::new(json!(0)));
        let number = Rc::new(Cell::new(0));
        let record = |name: &str| {
            let action = EditAction::Record(RecordAction::of(&object));
            own.push(name, action, Some("inspector"), false);
        };
        record("open");
        object.replace(json!(1));
        record("a");
        object.replace(json!(2));
        record("a");
        assert_eq!(own.names(), ["open", "a"], "it is typed into one row");
        own.push("run", set_to(&number, 5), None, true);
        own.end_gesture();
        object.replace(json!(3));
        record("b");
        for (undone, state, set) in [("b", 2, 5), ("run", 2, 0), ("a", 0, 0)] {
            assert!(own.undo());
            assert_eq!(
                (object.borrow().as_i64(), number.get()),
                (Some(state), set),
                "{undone}"
            );
        }
        own.go(3);
        assert_eq!((object.borrow().as_i64(), number.get()), (Some(3), 5));
        own.go(0);
        assert_eq!((object.borrow().as_i64(), number.get()), (Some(0), 0));

        // Of another object it is another step.
        let other = Rc::new(RefCell::new(json!(7)));
        record("c");
        own.push(
            "c",
            EditAction::Record(RecordAction::of(&other)),
            Some("inspector"),
            false,
        );
        assert_eq!(own.names(), ["open", "c", "c"]);
    }

    #[test]
    fn an_action_may_push_another() {
        let bench = Bench::new();
        let (element, _ui) = history(&bench);
        let own = of::<HistoryView>(&element);
        let number = Rc::new(Cell::new(0));
        own.push("first", set_to(&number, 1), None, true);
        let (weak, again) = (element.downgrade(), Rc::clone(&number));
        let undo = move || {
            let history = weak.upgrade().unwrap();
            of::<HistoryView>(&history).push("pushed", set_to(&again, 7), None, true);
        };
        own.push("second", EditAction::of(|| {}, undo), None, true);
        own.undo();
        assert_eq!(
            (own.names(), number.get()),
            (vec!["first".into(), "pushed".into()], 7)
        );
        assert_eq!(own.current(), Some(1));
        own.undo();
        assert_eq!(number.get(), 1);
    }
}
