//! `StructuredTagEditor` — a piece of NBT as a tree of rows, each with a name, a kind and a value.
//!
//! What it does to the tag is [`TagTree`]'s. Here are the rows, the menus, and what a value is edited with:
//! a [`TextField`] for text and numbers, a [`Switch`] for a boolean, and for the rest nothing but how much
//! is in it. None of that takes the game.
//!
//! [`edit_tag`] opens one in a window for a [`TagField`], which is what the button of that does.
//!
//! # Deviations
//!
//! - The kinds the whole tag can be are those the validator lets through. Java has a second filter for
//!   that, which has to be set to the same.
//! - Every row is as wide as the widest. In Java each tells the others when it was laid out.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use taffy::{AlignItems, FlexDirection};

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::Length;
use super::super::util::MenuBuilder;
use super::super::widget::{EventKind, UIElement, UIEvent, Widget};
use super::controls::{Button, Switch};
use super::dialog::Dialog;
use super::edit::keys;
use super::keywords::{TextWrap, Vertical};
use super::menu::Menu;
use super::scroll::ScrollerView;
use super::skin::{self, icon, texture};
use super::tag_tree::{PathStep, TagKind, TagPath, TagRow, TagTree};
use super::text::{Text, TextElement};
use super::text_field::{FieldMode, TagField, TextField};
use super::{Bindable, Bound, Own, Plain, Toolkit, method};
use crate::configurator::core::NumberType;

const FULL: Length = Length::Percent(100.0);
/// How high a row is, and what is in it.
const ROW: f32 = 16.0;
const PART: f32 = 14.0;
/// How much further in each level is.
const INDENT: f32 = 6.0;

/// A row that is shown.
#[derive(Clone)]
struct Shown {
    path: TagPath,
    element: UIElement,
    /// `keyContainer`, for one that has a name.
    key: Option<UIElement>,
}

type TagCheck = Rc<dyn Fn(&Value) -> bool>;

/// `StructuredTagEditor`. Its value is the tag, and null for none.
pub struct StructuredTagEditor {
    kit: Toolkit,
    own: Own,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    rows: UIElement,
    tree: RefCell<TagTree>,
    tag: Bound<Value>,
    shown: RefCell<Vec<Shown>>,
    /// `tagValidator`.
    validator: RefCell<Option<TagCheck>>,
    /// `keyWidth`.
    key_width: Cell<f32>,
}

impl StructuredTagEditor {
    /// `new StructuredTagEditor()`.
    pub fn new(kit: &Toolkit) -> Self {
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.layout().width(FULL).height(FULL);
        let rows = kit.element(Plain);
        rows.layout().gap_all(1.0);
        // What is in a view is not a part of it, but these are a part of this, and not in a file.
        rows.mark_as_internal();
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.container.add_child(&rows);
        }
        Self {
            kit: kit.clone(),
            own: Own::default(),
            scroller,
            rows,
            tree: RefCell::default(),
            tag: Bound::default(),
            shown: RefCell::default(),
            validator: RefCell::default(),
            key_width: Cell::new(50.0),
        }
    }

    /// `setTagValidator` — which tags are right. `setCompoundTagOnly` is `Value::is_object`, and
    /// `setListOnly` is `Value::is_array`. What is in one can be anything.
    pub fn set_validator(&self, is_right: impl Fn(&Value) -> bool + 'static) -> &Self {
        self.validator.replace(Some(Rc::new(is_right)));
        self
    }

    fn allows(&self, tag: &Value) -> bool {
        let validator = self.validator.borrow().clone();
        validator.is_none_or(|is_right| is_right(tag))
    }

    /// `setKeyWidth` — how wide the column of names is.
    pub fn set_key_width(&self, width: f32) -> &Self {
        self.key_width.set(width);
        self.reload();
        self
    }

    /// The tag with what is unfolded and picked out, as it is now.
    pub fn tree(&self) -> TagTree {
        self.tree.borrow().clone()
    }

    /// `setExpanded`.
    pub fn set_expanded(&self, path: &[PathStep], is_expanded: bool) -> &Self {
        if self.tree.borrow_mut().set_expanded(path, is_expanded) {
            self.reload();
        }
        self
    }

    /// The rows there are, with their elements.
    pub fn rows(&self) -> Vec<(TagPath, UIElement)> {
        let shown = self.shown.borrow();
        let pair = |row: &Shown| (row.path.clone(), row.element.clone());
        shown.iter().map(pair).collect()
    }

    // ---- editing ----

    /// `changed` — edits the tag, and makes the rows anew when it did something. False when not.
    fn edit(&self, run: impl FnOnce(&mut TagTree) -> bool) -> bool {
        let mut next = self.tree();
        if !run(&mut next) || !self.allows(next.value()) && self.allows(&self.value()) {
            return false;
        }
        self.tree.replace(next);
        self.reload();
        self.tell();
        true
    }

    /// `notifyOnly`.
    fn tell(&self) {
        let value = self.tree.borrow().value().clone();
        if self.tag.replace(value) {
            self.tag.notify();
        }
    }

    /// What was typed into the row at `path`, whose element stays.
    fn write(&self, path: &[PathStep], tag: Value) {
        if self.tree.borrow_mut().set(path, tag) {
            self.tell();
        }
    }

    /// `addCompoundChild` and `addListElement`, and then the name of what was added is typed at once: the
    /// one it has is only there to be replaced.
    pub fn add(&self, path: &[PathStep], kind: TagKind) -> Option<TagPath> {
        let mut added = None;
        self.edit(|tree| {
            added = tree.add(path, kind);
            added.is_some()
        });
        let added = added.filter(|added| self.tree.borrow().get(added).is_some())?;
        self.reveal(&added);
        self.start_rename(&added);
        Some(added)
    }

    /// `deleteFromContextMenu` — the entry at `path`, or all that are picked out if it is one of them.
    pub fn remove(&self, path: &[PathStep]) -> bool {
        self.edit(|tree| {
            if tree.is_one_of_several(path) {
                tree.remove_selected()
            } else {
                tree.remove(path)
            }
        })
    }

    /// `setType` — of the tag at `path`, or of all that are picked out if it is one of them.
    pub fn convert(&self, path: &[PathStep], kind: TagKind) -> bool {
        self.edit(|tree| {
            if !path.is_empty() && tree.is_one_of_several(path) {
                tree.convert_selected(kind)
            } else {
                tree.convert(path, kind)
            }
        })
    }

    fn reveal(&self, path: &[PathStep]) {
        let shown = self.shown.borrow().iter().find_map(|row| {
            let is_it = row.path == path;
            is_it.then(|| row.element.clone())
        });
        let view = self.scroller.widget::<ScrollerView>();
        if let (Some(view), Some(row)) = (view, shown) {
            view.scroll_to_when_laid_out(&row);
        }
    }

    // ---- rows ----

    /// `reloadRows`.
    fn reload(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        self.rows.clear_children();
        let rows = self.tree.borrow().rows();
        let deepest = rows.iter().map(|row| row.path.len()).max().unwrap_or(0);
        let width = (180.0 + 18.0 * deepest as f32).max(320.0) - 120.0;
        let shown: Vec<_> = rows
            .iter()
            .map(|row| {
                let shown = self.make_row(&own, row);
                let width = width + self.key_width.get() - 50.0;
                shown.element.layout().width(FULL).min_width(width);
                shown
            })
            .collect();
        self.shown.replace(shown.clone());
        for row in &shown {
            self.rows.add_child(&row.element);
            row.element.mark_as_internal();
        }
        self.repaint();
    }

    /// `createRow`.
    fn make_row(&self, own: &UIElement, row: &TagRow) -> Shown {
        let element = self.kit.element(Plain);
        let layout = element.layout();
        layout.height(ROW).gap_all(2.0);
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        let path = row.path.clone();
        element.on(
            EventKind::MouseDown,
            method(own, move |editor: &Self, event| {
                editor.on_row_pressed(&path, event)
            }),
        );
        for kind in [EventKind::MouseEnter, EventKind::MouseLeave] {
            element.on_capture(kind, method(own, |editor: &Self, _| editor.repaint()));
        }

        element.add_child(&self.arrow(own, row));
        let key = row.path.last().map(|step| {
            let holder = self.kit.element(Plain);
            holder.layout().width(self.key_width.get()).height(PART);
            holder.add_child(&self.key_label(own, &row.path, step));
            holder
        });
        if let Some(key) = &key {
            element.add_child(key);
        }
        let kind = self.kit.element(Button::new(&self.kit));
        kind.layout().width(70.0).height(PART);
        let path = row.path.clone();
        if let Some(button) = kind.widget::<Button>() {
            button.set_text(Text::literal(row.kind.name()));
            button.on_click(method(own, move |editor: &Self, event| {
                let mut menu = MenuBuilder::default();
                editor.add_kinds(&mut menu, &path);
                editor.open_menu(menu, event.position);
            }));
        }
        element.add_child(&kind);
        element.add_child(&self.value_editor(own, row));
        Shown {
            path: row.path.clone(),
            element,
            key,
        }
    }

    /// `expandButton`.
    fn arrow(&self, own: &UIElement, row: &TagRow) -> UIElement {
        let around = self.kit.element(Plain);
        let layout = around.layout();
        layout.margin_left(INDENT * row.path.len() as f32);
        layout.width(12.0).height(12.0).padding_all(2.0);
        let picture = self.kit.element(Plain);
        picture.layout().width(FULL).height(FULL);
        around.add_child(&picture);
        if !row.is_expandable() {
            return around;
        }
        let look = if row.is_expanded {
            skin::DOWN_S_WHITE
        } else {
            skin::RIGHT_S_WHITE
        };
        picture.style().set_background(texture(look));
        let (path, is_expanded) = (row.path.clone(), row.is_expanded);
        around.on(
            EventKind::MouseDown,
            method(own, move |editor: &Self, event| {
                if event.button == 0 {
                    event.stop_propagation();
                    editor.set_expanded(&path, !is_expanded);
                }
            }),
        );
        around
    }

    /// `createKeyLabel`.
    fn key_label(&self, own: &UIElement, path: &TagPath, step: &PathStep) -> UIElement {
        let text = match step {
            PathStep::Key(key) => key.clone(),
            PathStep::Index(index) => format!("[{index}]"),
        };
        let label = self.kit.text_row(Text::literal(text));
        label.layout().width(FULL).height(FULL);
        let path = path.clone();
        label.on(
            EventKind::DoubleClick,
            method(own, move |editor: &Self, _| {
                editor.start_rename(&path);
            }),
        );
        label
    }

    /// `createValueEditor`.
    fn value_editor(&self, own: &UIElement, row: &TagRow) -> UIElement {
        let tag = self.tree.borrow().get(&row.path).cloned();
        let (tag, path) = (tag.unwrap_or_default(), row.path.clone());
        if row.kind == TagKind::Boolean {
            let element = self.kit.element(Switch::new(&self.kit));
            element.layout().height(PART);
            if let Some(switch) = element.widget::<Switch>() {
                switch.set_value(tag == json!(true), false);
                let write = self.writer(own, path);
                switch.on_change(move |is_on| write(json!(is_on)));
            }
            return element;
        }
        let (kind, text) = match &tag {
            Value::String(text) => (None, text.clone()),
            // Not as JSON has it, for that writes some with an exponent.
            Value::Number(number) if number.is_f64() => {
                let number = number.as_f64().unwrap_or_default();
                (Some(NumberType::Double), number.to_string())
            }
            Value::Number(_) => (Some(NumberType::Long), tag.to_string()),
            _ => {
                let label = self.kit.element(TextElement::label(&self.kit));
                label.layout().height(PART).flex(Some(1.0));
                label.style().set(P::VERTICAL_ALIGN, Vertical::Center);
                label.style().set(P::TEXT_WRAP, TextWrap::HoverRoll);
                if let Some(label) = label.widget::<TextElement>() {
                    // No text for what is nothing, and not one that is empty: a file knows no such.
                    let summary = row.count.map(|_| Text::literal(row.summary()));
                    label.set_text(summary.unwrap_or_default());
                }
                return label;
            }
        };
        let element = self.kit.element(TextField::new(&self.kit));
        element.layout().height(PART).flex(Some(1.0));
        if let Some(field) = element.widget::<TextField>() {
            if let Some(kind) = kind {
                let (min, max, _) = kind.limits();
                field.set_mode(FieldMode::number(kind, min, max));
                // As many decimals as it has. The four of a field would change it.
                let decimals = text.split_once('.').map_or(0, |(_, part)| part.len());
                field.set_wheel(kind.limits().2, decimals.max(4));
            }
            field.set_value(text, false);
            let write = self.writer(own, path);
            field.on_change(move |text| match kind {
                None => write(json!(text)),
                Some(NumberType::Long) => {
                    if let Ok(number) = text.parse::<i64>() {
                        write(json!(number));
                    }
                }
                Some(_) => {
                    if let Ok(number) = text.parse::<f64>() {
                        write(json!(number));
                    }
                }
            });
        }
        element
    }

    fn writer(&self, own: &UIElement, path: TagPath) -> impl Fn(Value) + 'static + use<> {
        let own = own.downgrade();
        move |tag| {
            if let Some(own) = own.upgrade()
                && let Some(editor) = own.widget::<Self>()
            {
                editor.write(&path, tag);
            }
        }
    }

    /// What is behind each row, which in Java is looked up while it is drawn.
    fn repaint(&self) {
        let shown = self.shown.borrow().clone();
        for row in &shown {
            let look = if self.tree.borrow().is_selected(&row.path) {
                skin::BLUE
            } else if row.element.is_self_or_child_hovered() {
                skin::T_WHITE
            } else {
                skin::T_GRAY
            };
            row.element.style().set_background(texture(look));
        }
    }

    // ---- renaming ----

    /// `startRename` — puts a field in place of the name of the entry at `path`. Enter renames it, and
    /// escape or leaving the field does not. False for an element of a list, and for what has no row.
    pub fn start_rename(&self, path: &[PathStep]) -> bool {
        let shown = self.shown.borrow().iter().find_map(|row| {
            let is_it = row.path == path;
            is_it.then(|| row.key.clone())?
        });
        let (Some(own), Some(holder)) = (self.own.get(), shown) else {
            return false;
        };
        let Some(PathStep::Key(key)) = path.last() else {
            return false;
        };
        holder.clear_children();
        let element = self.kit.element(TextField::new(&self.kit));
        element.layout().width(FULL).height(FULL);
        if let Some(field) = element.widget::<TextField>() {
            field.set_value(key.clone(), false);
            let (weak, path) = (own.downgrade(), path.to_vec());
            field.set_text_validator(move |name| {
                let own = weak.upgrade();
                let editor = own.as_ref().and_then(UIElement::widget::<Self>);
                editor.is_some_and(|editor| editor.tree.borrow().can_rename(&path, name))
            });
        }
        let is_done = Rc::new(Cell::new(false));
        let (done, at) = (Rc::clone(&is_done), path.to_vec());
        element.on(
            EventKind::KeyDown,
            method(&own, move |editor: &Self, event| {
                let is_enter = matches!(event.key_code, keys::ENTER | keys::KEYPAD_ENTER);
                if !is_enter && event.key_code != keys::ESCAPE {
                    return;
                }
                event.stop_propagation();
                done.set(true);
                let name = event.current.widget::<TextField>().map(TextField::raw_text);
                // Before the field goes: with the focus on what is gone, the next key would go nowhere.
                if let Some(own) = editor.own.get() {
                    own.focus();
                }
                editor.finish_rename(&at, name.filter(|_| is_enter));
            }),
        );
        let at = path.to_vec();
        element.on(
            EventKind::Blur,
            method(&own, move |editor: &Self, _| {
                if !is_done.replace(true) {
                    editor.finish_rename(&at, None);
                }
            }),
        );
        holder.add_child(&element);
        element.focus();
        true
    }

    fn finish_rename(&self, path: &[PathStep], name: Option<String>) {
        let mut renamed = None;
        if let Some(name) = name {
            self.edit(|tree| {
                renamed = tree.rename(path, &name);
                renamed.is_some()
            });
        }
        if let Some(renamed) = renamed {
            self.reveal(&renamed);
            return;
        }
        // The label again, and not all rows. Whatever was pressed to leave the field would be gone before
        // the press got there.
        let shown = self.shown.borrow().clone();
        let row = shown.into_iter().find(|row| row.path == path);
        let holder = row.and_then(|row| row.key);
        if let (Some(own), Some(holder), Some(step)) = (self.own.get(), holder, path.last()) {
            holder.clear_children();
            holder.add_child(&self.key_label(&own, &path.to_vec(), step));
        }
    }

    // ---- events ----

    fn on_row_pressed(&self, path: &TagPath, event: &mut UIEvent) {
        if event.button == 1 {
            event.stop_propagation();
            self.open_context_menu(path, event.position);
            return;
        }
        // `isRowSelectionTarget`: what is pressed for itself does not pick out its row.
        let row = event.current.clone();
        let mut pressed = event
            .target
            .ancestors()
            .take_while(|element| *element != row);
        let is_for_itself = pressed.any(|element| {
            element.widget::<Button>().is_some()
                || element.widget::<TextField>().is_some()
                || element.widget::<Switch>().is_some()
        });
        if event.button == 0 && !is_for_itself {
            let modifiers = event.modifiers;
            let mut tree = self.tree.borrow_mut();
            tree.select(path, modifiers.shift, modifiers.ctrl);
            drop(tree);
            self.repaint();
            if let Some(own) = self.own.get() {
                own.focus();
            }
        }
    }

    // ---- menus ----

    /// `showMenu`.
    fn open_menu(&self, menu: MenuBuilder, at: Vec2) -> Option<UIElement> {
        let ui = self.own.get()?.ui()?;
        Menu::open(&self.kit, &ui, &menu.build(), at)
    }

    /// Something for an entry of a menu to do, that holds this weakly.
    fn action<F: Fn(&Self) + 'static>(&self, run: F) -> impl Fn() + 'static + use<F> {
        let own = self.own.get().map(|own| own.downgrade());
        move || {
            let own = own.as_ref().and_then(|own| own.upgrade());
            if let Some(editor) = own.as_ref().and_then(UIElement::widget::<Self>) {
                run(editor);
            }
        }
    }

    /// `openContextMenu` — what can be done to the entry at `path`. `None` outside a UI.
    pub fn open_context_menu(&self, path: &[PathStep], at: Vec2) -> Option<UIElement> {
        let mut menu = MenuBuilder::default();
        let tag = self.tree.borrow().get(path).cloned()?;
        let add = |menu: &mut MenuBuilder, name: String, kind| {
            let path = path.to_vec();
            menu.leaf(
                &*name,
                self.action(move |editor| {
                    editor.add(&path, kind);
                }),
            );
        };
        match &tag {
            Value::Object(_) => {
                menu.branch("Add", |menu| {
                    for kind in TagKind::ALL {
                        add(menu, kind.name().to_owned(), kind);
                    }
                });
            }
            Value::Array(tags) => {
                let kinds = TagKind::ALL
                    .into_iter()
                    .filter(|kind| *kind != TagKind::End);
                if let Some(first) = tags.first() {
                    let kind = TagKind::of(first);
                    add(&mut menu, format!("Add {}", kind.name()), kind);
                } else {
                    menu.branch("Add", |menu| {
                        for kind in kinds.clone() {
                            add(menu, kind.name().to_owned(), kind);
                        }
                    });
                }
                menu.branch("Convert Elements", |menu| {
                    for kind in kinds {
                        let path = path.to_vec();
                        let convert = move |editor: &Self| {
                            editor.edit(|tree| tree.convert_elements(&path, kind));
                        };
                        menu.leaf(kind.name(), self.action(convert));
                    }
                });
            }
            _ => {}
        }
        if !path.is_empty() {
            let name = if self.tree.borrow().is_one_of_several(path) {
                "Delete Selected"
            } else {
                "Delete"
            };
            let path = path.to_vec();
            let remove = self.action(move |editor| {
                editor.remove(&path);
            });
            menu.cross_line().leaf((icon("remove"), name), remove);
        }
        let name = if path.is_empty() {
            "Root Type"
        } else {
            "Change Type"
        };
        menu.cross_line()
            .branch(name, |menu| self.add_kinds(menu, path));
        self.open_menu(menu, at)
    }

    /// `addTypeLeaves` — the kinds the tag at `path` can be.
    fn add_kinds(&self, menu: &mut MenuBuilder, path: &[PathStep]) {
        for kind in TagKind::ALL {
            if path.is_empty() && !self.allows(&kind.default_tag()) {
                continue;
            }
            let path = path.to_vec();
            let convert = move |editor: &Self| {
                editor.convert(&path, kind);
            };
            menu.leaf(kind.name(), self.action(convert));
        }
    }
}

impl Bindable for StructuredTagEditor {
    type Value = Value;

    fn bound(&self) -> &Bound<Value> {
        &self.tag
    }

    fn set_value(&self, tag: Value, notify: bool) {
        if !self.tag.replace(tag.clone()) {
            return;
        }
        self.tree.borrow_mut().set_value(tag);
        self.reload();
        if notify {
            self.tag.notify();
        }
    }
}

impl Widget for StructuredTagEditor {
    fn element_name(&self) -> &str {
        "structured-tag-editor"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).height(FULL);
        element.set_focusable(true);
        element.on(
            EventKind::KeyDown,
            method(element, |own: &Self, event| {
                let is_delete = matches!(event.key_code, keys::DELETE | keys::BACKSPACE);
                if is_delete && event.current.is_focused() {
                    event.stop_propagation();
                    own.edit(TagTree::remove_selected);
                }
            }),
        );
        element.add_child(&self.scroller);
        self.reload();
    }
}

/// `TagField.openStructuredEditor` — opens the tag of a [`TagField`] in a window at the pointer. The field
/// gets it once the user confirms. `None` for another element, and outside a UI.
pub fn edit_tag(kit: &Toolkit, field: &UIElement) -> Option<UIElement> {
    let (tags, ui) = (field.widget::<TagField>()?, field.ui()?);
    let element = kit.element(StructuredTagEditor::new(kit));
    let editor = element.widget::<StructuredTagEditor>()?;
    editor.set_value(tags.value(), false);
    let checked = field.downgrade();
    editor.set_validator(move |tag| {
        let field = checked.upgrade();
        let tags = field.as_ref().and_then(UIElement::widget::<TagField>);
        tags.is_none_or(|tags| tags.allows(tag))
    });
    let window = kit.element(Dialog::new(kit));
    let dialog = window.widget::<Dialog>()?;
    dialog.set_auto_close(false);
    dialog.set_title("structured_tag_editor");
    dialog.set_window(ui.pointer(), Vec2::new(360.0, 260.0));
    dialog.content.add_child(&element);
    let (from, to) = (element.downgrade(), field.downgrade());
    dialog.add_confirm(move || {
        let (Some(from), Some(to)) = (from.upgrade(), to.upgrade()) else {
            return;
        };
        let editor = from.widget::<StructuredTagEditor>();
        if let (Some(editor), Some(tags)) = (editor, to.widget::<TagField>())
            && tags.allows(&editor.value())
        {
            tags.set_value(editor.value(), true);
        }
    });
    dialog.add_cancel();
    dialog.show(ui.root());
    Some(window)
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::super::util::{ITreeNode, MenuKey, MenuNode};
    use super::super::fixture::{Bench, CTRL, NONE, TestGame, click, of};
    use super::*;
    use crate::gui::ui::widget::ModularUI;

    fn path(text: &str) -> TagPath {
        let steps = text.split('/').filter(|step| !step.is_empty());
        let step = |step: &str| match step.parse() {
            Ok(index) => PathStep::Index(index),
            Err(_) => PathStep::Key(step.to_owned()),
        };
        steps.map(step).collect()
    }

    /// An editor of 400 by 200 with everything in the tag unfolded.
    fn editor(bench: &Bench, tag: Value) -> (UIElement, ModularUI) {
        let element = bench.load("<structured-tag-editor/>");
        let own = of::<StructuredTagEditor>(&element);
        own.set_value(tag, false);
        loop {
            let mut rows = own.tree().rows().into_iter();
            let folded = rows.find(|row| row.is_expandable() && !row.is_expanded);
            let Some(row) = folded else {
                break;
            };
            own.set_expanded(&row.path, true);
        }
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&element);
        (element, bench.kit.run(&root, 400, 200, ""))
    }

    fn row(element: &UIElement, at: &str) -> UIElement {
        let rows = of::<StructuredTagEditor>(element).rows();
        let row = rows.into_iter().find(|(own, _)| *own == path(at));
        row.unwrap_or_else(|| panic!("no row at {at:?}")).1
    }

    /// The part of a row that is a `W`.
    fn part<W: Widget>(element: &UIElement, at: &str) -> UIElement {
        let parts = row(element, at).flatten();
        let mut parts = parts
            .into_iter()
            .filter(|part| part.widget::<W>().is_some());
        parts.next().unwrap()
    }

    fn press(ui: &ModularUI, element: &UIElement, button: i32) {
        let at = element.position() + element.size() / 2.0;
        ui.mouse_moved(at);
        ui.mouse_pressed(at, button);
        ui.mouse_released(at, button, Instant::now());
        ui.settle();
    }

    /// Picks an entry of the menu that is open, and of the one that opens from it, and so on.
    fn pick(ui: &ModularUI, names: &[&str]) {
        for (depth, name) in names.iter().enumerate() {
            let menus = ui.root().select("menu");
            let entries = of::<Menu>(&menus[depth]).entries();
            let is_it = |node: &MenuNode| matches!(node.key(), MenuKey::Entry { name: own, .. } if own == name);
            let entry = entries.into_iter().find(|(node, _)| is_it(node));
            let entry = entry.unwrap_or_else(|| panic!("no entry {name}")).1;
            if depth + 1 == names.len() {
                press(ui, &entry, 0);
            } else {
                ui.mouse_moved(entry.position() + entry.size() / 2.0);
                ui.settle();
            }
        }
    }

    #[test]
    fn values_are_edited_in_their_rows() {
        let bench = Bench::new();
        let tag = json!({ "d": 1.5, "i": 7, "s": "text", "t": true, "l": [1, 2], "gone": null });
        let (element, ui) = editor(&bench, tag);
        let own = of::<StructuredTagEditor>(&element);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        own.on_change(move |tag: &Value| log.borrow_mut().push(tag.clone()));
        assert_eq!(own.rows().len(), 9);

        let field = |at: &str| part::<TextField>(&element, at);
        let set = |at: &str, text: &str| {
            let field = field(at);
            field.focus();
            of::<TextField>(&field).select(0, 99).insert(text);
        };
        let kept = field("s");
        set("s", "other");
        assert_eq!(field("s"), kept, "the row stays while something is typed");
        set("i", "-12");
        set("i", "no number");
        set("d", "0.12345678");
        set("l/1", "9000000000");
        press(&ui, &part::<Switch>(&element, "t"), 0);
        let expected = json!({
            "d": 0.12345678, "i": -12, "s": "other", "t": false, "l": [1, 9_000_000_000_i64],
            "gone": null
        });
        assert_eq!(own.value(), expected);
        assert_eq!(*own.tree().value(), expected);
        assert_eq!(heard.borrow().len(), 5);
        assert_eq!(heard.borrow()[4], expected);

        for number in [0.1, 1e-9, 123_456.789, 1e20] {
            own.set_value(json!({ "d": number }), false);
            let shown = of::<TextField>(&field("d")).raw_text();
            assert_eq!(shown.parse(), Ok(number), "{shown}");
        }
        own.set_value(json!({ "gone": null }), false);
        ui.settle();
        // An entry without a value has no editor, and can become something that has.
        let parts = row(&element, "gone").flatten();
        assert!(
            parts
                .iter()
                .all(|part| part.widget::<TextField>().is_none())
        );
        press(&ui, &part::<Button>(&element, "gone"), 0);
        pick(&ui, &["String"]);
        assert_eq!(own.value()["gone"], json!(""));
        set("gone", "here");
        assert_eq!(own.value()["gone"], json!("here"));
    }

    #[test]
    fn a_new_entry_is_named_at_once() {
        let bench = Bench::new();
        let (element, ui) = editor(&bench, json!({ "a": 1 }));
        let own = of::<StructuredTagEditor>(&element);
        press(&ui, &row(&element, ""), 1);
        pick(&ui, &["Add", "Compound"]);
        assert_eq!(own.value(), json!({ "a": 1, "new_compound": {} }));
        let field = ui.focused().unwrap();
        let typed = of::<TextField>(&field);
        assert_eq!(typed.raw_text(), "new_compound");
        typed.select(0, 99).insert("a");
        assert!(typed.is_error(), "there is one of that name");
        ui.key_pressed(keys::ENTER, 0, NONE);
        ui.settle();
        assert_eq!(own.value(), json!({ "a": 1, "new_compound": {} }));
        assert!(element.is_focused());

        assert!(own.start_rename(&path("new_compound")));
        let field = ui.focused().unwrap();
        of::<TextField>(&field).select(0, 99).insert("zoo");
        ui.key_pressed(keys::ENTER, 0, NONE);
        ui.settle();
        assert_eq!(own.value(), json!({ "a": 1, "zoo": {} }));
        assert_eq!(own.tree().selected().collect::<Vec<_>>(), [&path("zoo")]);

        // Neither escape nor leaving the field renames.
        for leaves in [false, true] {
            own.start_rename(&path("zoo"));
            let field = ui.focused().unwrap();
            of::<TextField>(&field).select(0, 99).insert("other");
            if leaves {
                element.focus();
            } else {
                ui.key_pressed(keys::ESCAPE, 0, NONE);
            }
            ui.settle();
            assert!(field.parent().is_none() && element.is_focused());
            assert_eq!(own.value(), json!({ "a": 1, "zoo": {} }));
        }
        assert!(!own.start_rename(&[]) && !own.start_rename(&path("nowhere")));
    }

    #[test]
    fn rows_are_picked_out_and_deleted_or_converted_together() {
        let bench = Bench::new();
        let (element, ui) = editor(&bench, json!({ "a": 1, "b": 2, "c": 3, "l": [1, 2] }));
        let own = of::<StructuredTagEditor>(&element);
        let label = |at: &str| {
            let at = row(&element, at).children()[1].clone();
            at.position() + at.size() / 2.0
        };
        let select = |at: &str, modifiers| {
            ui.set_modifiers(modifiers);
            let at = label(at);
            click(&ui, at.x, at.y);
        };
        select("a", NONE);
        select("c", CTRL);
        ui.set_modifiers(NONE);
        let look = |at: &str| row(&element, at).style().background();
        assert_eq!(look("a"), texture(skin::BLUE));
        assert_eq!(look("b"), texture(skin::T_GRAY));
        press(&ui, &part::<Button>(&element, "c"), 0);
        pick(&ui, &["Decimal"]);
        assert_eq!(
            own.value(),
            json!({ "a": 0.0, "b": 2, "c": 0.0, "l": [1, 2] })
        );

        ui.mouse_moved(label("a"));
        ui.mouse_pressed(label("a"), 1);
        ui.settle();
        pick(&ui, &["Delete Selected"]);
        assert_eq!(own.value(), json!({ "b": 2, "l": [1, 2] }));
        ui.mouse_pressed(label("l/0"), 1);
        ui.settle();
        pick(&ui, &["Delete"]);
        assert_eq!(own.value(), json!({ "b": 2, "l": [2] }));
        select("b", NONE);
        ui.key_pressed(keys::DELETE, 0, NONE);
        assert_eq!(own.value(), json!({ "l": [2] }));
        // Not the tag itself, and not what is typed in.
        select("l", NONE);
        part::<TextField>(&element, "l/0").focus();
        ui.key_pressed(keys::BACKSPACE, 0, NONE);
        assert_eq!(own.value(), json!({ "l": [2] }));
    }

    #[test]
    fn the_whole_can_only_be_what_is_right() {
        let bench = Bench::new();
        let (element, ui) = editor(&bench, json!({ "a": [] }));
        let own = of::<StructuredTagEditor>(&element);
        own.set_validator(Value::is_object);
        assert!(!own.convert(&[], TagKind::List));
        press(&ui, &part::<Button>(&element, ""), 0);
        let menu = ui.root().select("menu").remove(0);
        assert_eq!(of::<Menu>(&menu).entries().len(), 1);
        of::<Menu>(&menu).close();

        press(&ui, &row(&element, "a"), 1);
        pick(&ui, &["Add", "String"]);
        assert_eq!(own.value(), json!({ "a": [""] }));
        press(&ui, &row(&element, "a"), 1);
        pick(&ui, &["Add String"]);
        press(&ui, &row(&element, "a"), 1);
        pick(&ui, &["Convert Elements", "Boolean"]);
        assert_eq!(own.value(), json!({ "a": [false, false] }));

        own.set_value(Value::Null, true);
        ui.settle();
        assert_eq!(own.rows().len(), 1, "no tag is one row");
        assert!(own.convert(&[], TagKind::Compound));
    }

    #[test]
    fn a_tag_field_opens_its_tag_in_a_window() {
        let game = TestGame::default();
        let bench = Bench::with(game);
        let field = bench.load(r#"<tag-field style="width: 100"/>"#);
        let tags = of::<TagField>(&field);
        tags.set_value(json!({ "a": 1 }), false);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        root.add_child(&field);
        let ui = bench.kit.run(&root, 600, 400, "");
        let open = || {
            press(&ui, &tags.button, 0);
            let dialog = ui.root().select("dialog").remove(0);
            let editor = dialog.select("structured-tag-editor").remove(0);
            (dialog, editor)
        };
        let (dialog, editor) = open();
        assert_eq!(
            of::<StructuredTagEditor>(&editor).value(),
            json!({ "a": 1 })
        );
        of::<StructuredTagEditor>(&editor).convert(&path("a"), TagKind::String);
        press(&ui, &dialog.select(".__cancel-button__")[0], 0);
        assert!(dialog.parent().is_none());
        assert_eq!(tags.value(), json!({ "a": 1 }));

        let (dialog, editor) = open();
        of::<StructuredTagEditor>(&editor).convert(&path("a"), TagKind::String);
        press(&ui, &dialog.select(".__confirm-button__")[0], 0);
        assert_eq!(tags.value(), json!({ "a": "" }));
        assert!(dialog.parent().is_none());
        assert_eq!(edit_tag(&bench.tools, &root), None, "it has no tag");

        // One that is not right cannot be made so in there.
        tags.set_validator(Value::is_object);
        let (_, editor) = open();
        assert!(!of::<StructuredTagEditor>(&editor).convert(&[], TagKind::List));
    }
}
