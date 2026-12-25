//! `Configurator`, `HeaderConfigurator`, `ValueConfigurator`, `ConfiguratorGroup` and
//! `ArrayConfiguratorGroup` — a label, what is beside it, and what is under it.
//!
//! In Java these are a class and its subclasses. Here the difference is data already, the
//! [`ConfiguratorKind`], so there is one widget that looks at it. What the subclasses did besides:
//!
//! - `onValueUpdatePassively` and `screenTick`: every tick the row asks for its value, and makes its
//!   parts anew when that is not what they show. Not while the user is in the middle of something in
//!   there.
//! - `CHANGE_EVENT`, which went up the tree to whoever listened, is [`RowHooks::on_change`]. It has the
//!   [`EditAction`] with it, which is what every listener in Java went on to find out.
//! - `ArrayConfiguratorGroup` kept its own list and wrote it out. Here adding, removing and moving are
//!   edits of the whole list like any other, and undone like any other.
//!
//! # Deviations
//!
//! - What is copied is text, so it can be pasted into another program and out of one. Every row with a
//!   value can be copied. In Java a selector and a list can only be pasted into.
//! - A press on what is beside a group's label is for that, and does not fold the group.
//! - A list that changes from elsewhere has its rows made anew, and what was unfolded in them is folded.
//!   Java replaces only the ones that differ.

use std::cell::{Cell, RefCell};
use std::iter;
use std::mem::{Discriminant, discriminant};
use std::rc::Rc;

use serde_json::Value;
use taffy::{AlignItems, FlexDirection, FlexWrap};

use super::super::core::{
    Configurator, ConfiguratorGroup, ConfiguratorKind, EditAction, Editor, ListEditor,
    ValueConfigurator,
};
use super::{accept_drop, editor, from_clipboard, to_clipboard};
use crate::gui::ui::elements::controls::{Button, Switch};
use crate::gui::ui::elements::inspector::bound;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::selector::Selector;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::Texture;
use crate::gui::ui::util::{MenuBuilder, UISound};
use crate::gui::ui::widget::{Drag, EventKind, UIElement, UIEvent, Widget};

/// `OVERRIDDEN_COLOR` — the bar Unity draws beside an overridden property of a prefab instance.
pub const OVERRIDDEN_COLOR: i32 = 0xff4a_9eff_u32 as i32;
const LINE_HEIGHT: f32 = 14.0;
/// On something in a row while what it opens is displayed elsewhere.
pub(super) const OPEN_CLASS: &str = "__open__";
/// The least width of a part of a vector.
const MIN_PART_WIDTH: f32 = 40.0;

/// `Consumer<UIEvent>` for a `CHANGE_EVENT` — the row that was edited, and how to take that back.
pub type ChangeListener = Rc<dyn Fn(&Configurator, EditAction)>;
/// `BiConsumer<Configurator, TreeBuilder.Menu>` — adds to the menu of a row.
pub type MenuContributor = Rc<dyn Fn(&Configurator, &mut MenuBuilder)>;
/// Says something about a row.
pub type RowCheck = Rc<dyn Fn(&Configurator) -> bool>;

/// What a row, and those under it, tell whoever made them.
#[derive(Clone, Default)]
pub struct RowHooks {
    /// `CHANGE_EVENT`. For something in a list it is the row of the list.
    pub on_change: Option<ChangeListener>,
    /// `addMenuContributor` — adds to the menu of the row that was clicked with the right button.
    pub menu: Option<MenuContributor>,
    /// `setOverridden` — whether the value of a row differs from where it came from. It is drawn with a
    /// bar and in bold then, and that is all.
    pub is_overridden: Option<RowCheck>,
}

/// The rows of a group, without the group: what `ConfiguratorGroup.hideTitle` is for.
pub fn rows(kit: &Toolkit, configurators: &[Configurator], hooks: &RowHooks) -> Vec<UIElement> {
    let row =
        |row: &Configurator| kit.element(ConfiguratorRow::new(kit, row.clone(), hooks.clone()));
    configurators.iter().map(row).collect()
}

type Shape = Vec<(String, Discriminant<ConfiguratorKind>)>;

/// Something in a list being dragged to another place in it.
struct ItemDrag;

/// `Configurator` and its subclasses.
pub struct ConfiguratorRow {
    kit: Toolkit,
    own: Own,
    hooks: RowHooks,
    described: Configurator,
    /// `lineContainer`.
    pub line: UIElement,
    /// `folderIcon`, for one that folds.
    pub arrow: UIElement,
    /// `label`, a [`TextElement`].
    pub label: UIElement,
    /// `inlineContainer` — what is beside the label.
    pub inline: UIElement,
    /// `tip`.
    pub tip: UIElement,
    /// `overriddenMark`.
    pub mark: UIElement,
    /// `configuratorContainer` — what is under the line.
    pub body: UIElement,
    /// `buttonGroup` of a list, with `addButton` and `removeButton` in it.
    pub buttons: UIElement,
    /// Whether it is folded and can be, and the switches of a group. It has no rows in it.
    state: RefCell<ConfiguratorGroup>,
    /// `value` — what the parts show.
    shown: RefCell<Value>,
    /// Which rows are under it.
    shape: RefCell<Shape>,
    is_stale: Cell<bool>,
    /// `selected`, of a list.
    selected: Cell<Option<usize>>,
}

/// Which rows there are, those of groups included.
fn shape_of(rows: &[Configurator]) -> Shape {
    let shape = |row: &Configurator| {
        let below = row.as_group().map(|group| shape_of(&group.configurators));
        let own = (row.name.clone(), discriminant(&row.kind));
        iter::once(own).chain(below.unwrap_or_default())
    };
    rows.iter().flat_map(shape).collect()
}

impl ConfiguratorRow {
    /// `new Configurator(name)` and the constructors of its subclasses.
    pub fn new(kit: &Toolkit, described: Configurator, hooks: RowHooks) -> Self {
        let part = |name: &str| kit.part(&format!("__configurator_{name}__"));
        let label = kit.element(TextElement::label(kit));
        label.add_class("__configurator_label__");
        let state = match &described.kind {
            ConfiguratorKind::Group(group) => ConfiguratorGroup {
                configurators: Vec::new(),
                ..group.clone()
            },
            ConfiguratorKind::Value(value) => {
                let (collapse, can_collapse) = match &value.editor {
                    Editor::List(list) => (list.collapse, list.can_collapse),
                    Editor::Slot(_) => (true, true),
                    _ => (false, false),
                };
                ConfiguratorGroup {
                    collapse,
                    can_collapse,
                    ..ConfiguratorGroup::default()
                }
            }
            _ => ConfiguratorGroup {
                collapse: false,
                can_collapse: false,
                ..ConfiguratorGroup::default()
            },
        };
        Self {
            kit: kit.clone(),
            own: Own::default(),
            hooks,
            line: part("line"),
            arrow: kit.part("__configurator-group_folder-icon__"),
            label,
            inline: part("inline"),
            tip: part("tip"),
            mark: part("overridden"),
            body: kit.part("__configurator-group_container__"),
            buttons: kit.part("__array-configurator_button-group__"),
            described,
            state: RefCell::new(state),
            shown: RefCell::default(),
            shape: RefCell::default(),
            is_stale: Cell::new(false),
            selected: Cell::new(None),
        }
    }

    /// What it was made from: `getSourceField`, `getNotifyName` and the rest.
    pub fn description(&self) -> &Configurator {
        &self.described
    }

    fn value(&self) -> Option<&ValueConfigurator> {
        self.described.as_value()
    }

    fn list(&self) -> Option<&ListEditor> {
        match &self.value()?.editor {
            Editor::List(list) => Some(list),
            _ => None,
        }
    }

    /// Whether it is a heading with something to unfold.
    fn is_group(&self) -> bool {
        let folds =
            |value: &ValueConfigurator| matches!(value.editor, Editor::List(_) | Editor::Slot(_));
        self.described.as_group().is_some() || self.value().is_some_and(folds)
    }

    // ---- folding ----

    /// `isCollapse`.
    pub fn is_folded(&self) -> bool {
        self.state.borrow().collapse
    }

    /// `setCollapse`, whether or not the user can.
    pub fn set_folded(&self, is_folded: bool) -> &Self {
        self.state.borrow_mut().collapse = is_folded;
        self.show_folded();
        self
    }

    fn show_folded(&self) {
        let is_folded = self.is_folded();
        let look = if is_folded {
            skin::RIGHT_S_LIGHT
        } else {
            skin::DOWN_S_LIGHT
        };
        self.arrow.style().set_background(texture(look));
        // An empty list still has to be somewhere to be added to.
        let has_rows = !self.body.children().is_empty();
        set_displayed(&self.body, !is_folded && has_rows);
        set_displayed(&self.buttons, !is_folded && self.list().is_some());
    }

    fn on_line_pressed(&self, event: &mut UIEvent) {
        let is_beside = self.inline.is_ancestor_of(&event.target);
        if event.button == 0 && !is_beside && self.state.borrow().can_collapse {
            self.set_folded(!self.is_folded());
            self.kit.game.play_sound(UISound::button_click());
        }
    }

    // ---- what is in it ----

    /// Makes everything anew that depends on the value.
    fn fill(&self) {
        self.is_stale.set(false);
        if let Some(value) = self.value() {
            self.shown.replace(value.value());
        }
        self.fill_inline();
        self.fill_rows();
        self.show_overridden();
    }

    fn weak_self(&self) -> impl Fn(&dyn Fn(&Self)) + 'static {
        let own = self.own.get().map(|own| own.downgrade());
        move |run| {
            let own = own.as_ref().and_then(|own| own.upgrade());
            if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                run(own);
            }
        }
    }

    fn fill_inline(&self) {
        self.inline.clear_children();
        match &self.described.kind {
            ConfiguratorKind::Group(_) => self.add_switches(),
            ConfiguratorKind::Value(value) => {
                let has_parts = matches!(value.editor, Editor::Row) && value.children.is_some();
                if has_parts || self.list().is_some() {
                    return;
                }
                let with = self.weak_self();
                let edit = move |next: Value| {
                    let is_edited = Cell::new(false);
                    with(&|own| is_edited.set(own.edit(next.clone(), true)));
                    is_edited.get()
                };
                self.inline
                    .add_child(&editor(&self.kit, value, Rc::new(edit)));
            }
            _ => {}
        }
    }

    /// `IToggleConfigurable.buildConfigurator`.
    fn add_switches(&self) {
        for (index, toggle) in self.state.borrow().toggles.iter().enumerate() {
            let is_on = toggle.get() == Value::Bool(true);
            let with = self.weak_self();
            let switch = bound(
                &self.kit,
                Switch::new(&self.kit),
                |switch| switch.set_value(is_on, false),
                move |is_on| with(&|own| own.flip(index, *is_on)),
            );
            self.inline.add_child(&switch);
        }
    }

    fn flip(&self, index: usize, is_on: bool) {
        let action = self.state.borrow_mut().set_enabled(index, is_on);
        self.show_folded();
        if let Some(action) = action {
            self.tell(&self.described, action);
        }
    }

    /// The `TICK` listener of such a switch: follows an object that was switched from elsewhere.
    fn sync_switches(&self) {
        let before = self.is_folded();
        self.state.borrow_mut().sync_toggles();
        if self.is_folded() != before {
            self.show_folded();
        }
        let toggles = self.state.borrow().toggles.clone();
        for (toggle, switch) in toggles.iter().zip(self.inline.children()) {
            if let Some(switch) = switch.widget::<Switch>() {
                switch.set_value(toggle.get() == Value::Bool(true), false);
            }
        }
    }

    /// The rows under it, or beside it for the parts of a vector.
    fn fill_rows(&self) {
        let children = match &self.described.kind {
            ConfiguratorKind::Group(group) => group.configurators.clone(),
            ConfiguratorKind::Value(value) => value.children(),
            _ => Vec::new(),
        };
        self.shape.replace(shape_of(&children));
        let is_row = self
            .value()
            .is_some_and(|value| matches!(value.editor, Editor::Row));
        let holder = if is_row && !children.is_empty() {
            self.inline.clear_children();
            &self.inline
        } else {
            &self.body
        };
        holder.clear_children();
        for (index, row) in rows(&self.kit, &children, &self.hooks_below())
            .into_iter()
            .enumerate()
        {
            if is_row {
                row.layout().flex(Some(1.0)).min_width(MIN_PART_WIDTH);
            }
            let row = if self.list().is_some() {
                self.item(index, &row)
            } else {
                row
            };
            holder.add_child(&row);
        }
        let count = children.len();
        self.selected
            .set(self.selected.get().filter(|index| *index < count));
        self.show_selected();
        self.show_folded();
    }

    /// Those of a value have this hear of it first, for they are a part of it.
    fn hooks_below(&self) -> RowHooks {
        if self.value().is_none() {
            return self.hooks.clone();
        }
        let with = self.weak_self();
        RowHooks {
            on_change: Some(Rc::new(move |row, action| {
                with(&|own| own.on_part_changed(row, action.clone()));
            })),
            ..self.hooks.clone()
        }
    }

    fn on_part_changed(&self, part: &Configurator, action: EditAction) {
        if let Some(value) = self.value() {
            self.shown.replace(value.value());
            // Another block has other properties, and what is in a set may be somewhere else now. The
            // rows are left to finish first.
            if shape_of(&value.children()) != *self.shape.borrow() || self.is_out_of_order() {
                self.is_stale.set(true);
            }
            if matches!(value.editor, Editor::Slot(_)) {
                self.fill_inline();
            }
        }
        let row = if self.list().is_some() {
            &self.described
        } else {
            part
        };
        self.tell(row, action);
    }

    /// `notifyChanges`.
    fn tell(&self, row: &Configurator, action: EditAction) {
        if let Some(on_change) = &self.hooks.on_change {
            on_change(row, action);
        }
        self.show_overridden();
    }

    /// `setValue(value, true)`, pasting and dropping — false when the editor refuses it, or it is that
    /// already.
    pub fn set_value(&self, value: Value) -> bool {
        self.edit(value, false)
    }

    /// `updateValueActively`. A widget that did it shows it already.
    fn edit(&self, next: Value, is_shown: bool) -> bool {
        let Some(value) = self.value() else {
            return false;
        };
        let Some(accepted) = value.editor.accept(&next) else {
            return false;
        };
        let action = value.edit(next);
        if is_shown {
            // As it was typed. If the field made something else of it, the next tick shows that.
            self.shown.replace(accepted);
            if value.children.is_some() {
                self.fill_rows();
            }
        } else {
            self.fill();
        }
        let is_edited = action.is_some();
        if let Some(action) = action {
            self.tell(&self.described, action);
        }
        is_edited
    }

    // ---- ticking ----

    fn on_tick(&self) {
        self.show_overridden();
        let Some(value) = self.value() else {
            if self.described.as_group().is_some() {
                self.sync_switches();
            }
            return;
        };
        if value.force_update && value.value() != *self.shown.borrow() {
            self.is_stale.set(true);
        }
        if self.is_stale.get() && !self.is_busy() {
            let selected = self.selected.get().and_then(|index| self.place_of(index));
            self.selected.set(selected);
            self.fill();
        }
    }

    /// Whether the user is in the middle of something in here, or in what is open for it.
    fn is_busy(&self) -> bool {
        let own = self.own.get();
        own.and_then(|own| Some((own.ui()?, own)))
            .is_some_and(|(ui, own)| {
                let is_mine = |element: &UIElement| own.is_ancestor_of(element);
                let drag = ui.drag().and_then(|drag| drag.source);
                let focused = ui.focused();
                let is_open = |part: &UIElement| {
                    let selector = part.widget::<Selector>();
                    part.has_class(OPEN_CLASS) || selector.is_some_and(Selector::is_open)
                };
                drag.as_ref().is_some_and(is_mine)
                    || focused.is_some_and(|it| is_mine(&it) && it.as_widget().is_text_input())
                    || own.flatten().iter().any(is_open)
            })
    }

    // ---- overridden ----

    fn show_overridden(&self) {
        let Some(is_overridden) = &self.hooks.is_overridden else {
            return;
        };
        self.draw_label(is_overridden(&self.described));
    }

    fn draw_label(&self, is_overridden: bool) {
        set_displayed(&self.mark, is_overridden);
        let is_header = matches!(self.described.kind, ConfiguratorKind::Header { .. });
        let mut text = Text::from(self.described.name.as_str());
        if is_overridden || is_header {
            text.0
                .iter_mut()
                .for_each(|run| run.style.bold = Some(true));
        }
        if let Some(label) = self.label.widget::<TextElement>() {
            label.set_text(text);
        }
    }

    // ---- the menu ----

    /// `onMouseDown` and `createMenu`.
    fn on_pressed(&self, event: &mut UIEvent) {
        if event.button != 1 {
            return;
        }
        let mut menu = MenuBuilder::default();
        if let Some(value) = self.value() {
            self.add_clipboard(value, &mut menu);
        }
        if let Some(contribute) = &self.hooks.menu {
            contribute(&self.described, &mut menu);
        }
        let ui = event.current.ui();
        let opened = ui.and_then(|ui| Menu::open(&self.kit, &ui, &menu.build(), event.position));
        if opened.is_some() {
            // The group around it would open a second one on top.
            event.stop_propagation();
        }
    }

    fn add_clipboard(&self, value: &ValueConfigurator, menu: &mut MenuBuilder) {
        let now = value.value();
        let (game, text) = (Rc::clone(&self.kit.game), to_clipboard(&value.editor, &now));
        let copy = (icon("copy"), "ldlib.gui.editor.menu.copy");
        menu.leaf(copy, move || game.set_clipboard(&text));
        let is_active = |own: UIElement| own.is_active_in_hierarchy();
        if !self.own.get().is_some_and(is_active) {
            return;
        }
        let set = |next: Value| {
            let with = self.weak_self();
            move || {
                with(&|own| {
                    own.set_value(next.clone());
                })
            }
        };
        if let Some(pasted) = from_clipboard(value, &self.kit.game.clipboard()) {
            let paste = (icon("paste"), "ldlib.gui.editor.menu.paste");
            menu.leaf(paste, set(pasted));
        }
        if matches!(value.editor, Editor::Texture | Editor::Renderer) && !now.is_null() {
            let remove = (icon("remove"), "ldlib.gui.editor.menu.remove");
            menu.leaf(remove, set(Value::Null));
        }
    }

    // ---- dropping something on it ----

    /// `canDropObject` — what would be in the field. Only a [`Value`] can be dropped.
    fn dropped(&self, event: &UIEvent) -> Option<Value> {
        let drag = event.drag.as_ref()?;
        let is_own = |source: &UIElement| self.inline.is_ancestor_of(source);
        if drag.source.as_ref().is_some_and(is_own) || !event.current.is_active_in_hierarchy() {
            return None;
        }
        accept_drop(self.value()?, drag.object::<Value>()?)
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let dropped = self.dropped(event);
        let is_over = event.kind == EventKind::DragEnter && dropped.is_some();
        let look = if is_over {
            texture(skin::T_BLUE)
        } else {
            Texture::default()
        };
        self.inline.style().set_overlay(look);
        if let (EventKind::DragPerform, Some(value)) = (event.kind, dropped) {
            event.stop_propagation();
            self.set_value(value);
        }
    }

    // ---- lists ----

    /// `ItemConfigurator` — something to grab it by, and its row.
    fn item(&self, index: usize, row: &UIElement) -> UIElement {
        let item = self.kit.part("__array-configurator_item__");
        let layout = item.layout();
        layout.flex_direction(FlexDirection::Row).gap_all(2.0);
        layout.padding_left(2.0);
        let grip = self.kit.text_row(Text::literal("="));
        grip.layout().width(6.0).height(LINE_HEIGHT);
        let tip = "ldlib.gui.editor.tips.drag_item".to_owned();
        grip.style().set_tooltips(vec![tip]);
        row.layout().flex(Some(1.0));
        item.add_child(&grip);
        item.add_child(row);
        if let Some(own) = self.own.get() {
            let select = move |own: &Self, event: &mut UIEvent| {
                if event.button == 0 {
                    own.select(Some(index));
                }
            };
            item.on_capture(EventKind::MouseDown, method(&own, select));
            grip.on(EventKind::MouseDown, method(&own, Self::on_grip_pressed));
        }
        item
    }

    /// The value one of the rows of a list has now, if it is about one.
    fn item_value(&self, index: usize) -> Option<Value> {
        let row = self.body.children().get(index)?.children().pop()?;
        Some(row.widget::<Self>()?.value()?.binding.get())
    }

    /// Whether the rows of a list are not in the order of what is in it.
    fn is_out_of_order(&self) -> bool {
        let list = self.list().and(self.value()).map(ValueConfigurator::value);
        let list = list.as_ref().and_then(Value::as_array);
        list.is_some_and(|items| {
            let mut each = items.iter().enumerate();
            each.any(|(index, item)| self.item_value(index).is_some_and(|own| own != *item))
        })
    }

    /// Where in the list what is in a row is. An edit may have moved it, and then the row stays until
    /// nobody is typing. `None` when it is not there any more, or nobody can tell.
    fn place_of(&self, index: usize) -> Option<usize> {
        let list = self.value()?.value();
        let items = list.as_array()?;
        let is_there = (index < items.len()).then_some(index);
        let Some(own) = self.item_value(index) else {
            return is_there;
        };
        if items.get(index) == Some(&own) {
            return is_there;
        }
        let found = items.iter().position(|item| *item == own);
        // A row that somebody made of a part of it. In the order they were made in, it is still right.
        found.or_else(|| is_there.filter(|_| !self.is_stale.get() && !own.is_null()))
    }

    /// `getSelected` — which one of a list the button that removes is about.
    pub fn selected(&self) -> Option<usize> {
        self.selected.get()
    }

    /// `setSelected`. One that is not there is none.
    pub fn select(&self, index: Option<usize>) -> &Self {
        let count = self.body.children().len();
        self.selected.set(index.filter(|index| *index < count));
        self.show_selected();
        self
    }

    fn show_selected(&self) {
        let Some(list) = self.list() else {
            return;
        };
        for (index, item) in self.body.children().iter().enumerate() {
            let is_selected = self.selected.get() == Some(index);
            let class = |is: bool| match is {
                true => "__array-configurator_item_selected__",
                false => "__array-configurator_item_unselected__",
            };
            item.remove_class(class(!is_selected))
                .add_class(class(is_selected));
            let look = if is_selected {
                texture(skin::RECT_DARK)
            } else {
                Texture::default()
            };
            item.style().set_background(look);
        }
        if let [add, remove] = &self.buttons.children()[..] {
            set_displayed(add, list.can_add);
            set_displayed(remove, list.can_remove && self.selected.get().is_some());
        }
    }

    /// Writes the list with something done to it.
    fn change_list(&self, change: impl FnOnce(&mut Vec<Value>)) -> bool {
        let Some(Value::Array(mut list)) = self.value().map(ValueConfigurator::value) else {
            return false;
        };
        change(&mut list);
        self.set_value(Value::Array(list))
    }

    /// `onAdd` — a new one after the one that is selected, or else at the end.
    pub fn add_item(&self) -> bool {
        let Some(list) = self.list().filter(|list| list.can_add) else {
            return false;
        };
        let new = (list.add_default)();
        let selected = self.selected.get().and_then(|index| self.place_of(index));
        self.selected.set(selected);
        self.change_list(|items| {
            let end = items.len();
            let at = selected.map_or(end, |index| index + 1).min(end);
            items.insert(at, new);
        })
    }

    /// `onRemove` — takes out the one that is selected.
    pub fn remove_selected(&self) -> bool {
        let selected = self.selected.get().and_then(|index| self.place_of(index));
        let Some(index) = selected.filter(|_| self.list().is_some_and(|list| list.can_remove))
        else {
            return false;
        };
        self.selected.set(None);
        self.change_list(|items| {
            if index < items.len() {
                items.remove(index);
            }
        })
    }

    /// `reorder` — moves one, which is then selected.
    pub fn move_item(&self, from: usize, to: usize) -> bool {
        let count = self.body.children().len();
        let can = self.list().is_some_and(|list| list.can_reorder);
        if !can || from == to || from.max(to) >= count {
            return false;
        }
        let Some(from) = self.place_of(from) else {
            return false;
        };
        self.selected.set(Some(to));
        self.change_list(|items| {
            if from < items.len() {
                let item = items.remove(from);
                items.insert(to.min(items.len()), item);
            }
        })
    }

    fn on_grip_pressed(&self, event: &mut UIEvent) {
        let can = self.list().is_some_and(|list| list.can_reorder);
        if let Some(own) = self.own.get()
            && can
            && event.button == 0
            && own.is_active_in_hierarchy()
        {
            // From the list and not from the item, whose row is another once it was moved.
            own.start_drag(Drag::new(ItemDrag, Texture::default()));
        }
    }

    /// `onDragSourceUpdate` — moves it after the last one whose middle is above the pointer.
    fn on_item_dragged(&self, event: &mut UIEvent) {
        let is_item = event
            .drag
            .as_ref()
            .is_some_and(|drag| drag.object::<ItemDrag>().is_some());
        let Some(from) = self.selected.get().filter(|_| is_item) else {
            return;
        };
        let items = self.body.children();
        // Just moved, and not laid out since.
        if items.iter().any(|item| item.size().y <= 0.0) {
            return;
        }
        let at = self.body.to_local(event.position).y;
        let others = items.iter().enumerate().filter(|(index, _)| *index != from);
        let is_above = |item: &UIElement| item.position().y + item.size().y / 2.0 < at;
        let to = others.take_while(|(_, item)| is_above(item)).count();
        self.move_item(from, to);
    }

    fn set_up_list(&self, element: &UIElement) {
        let layout = self.buttons.layout();
        layout.flex_direction(FlexDirection::Row).padding_all(3.0);
        layout.align_self(Some(AlignItems::FlexEnd));
        self.buttons
            .style()
            .set_background(texture(skin::BORDER_RT1));
        type Run = fn(&ConfiguratorRow) -> bool;
        let both: [(&str, Run); 2] = [("+", Self::add_item), ("-", Self::remove_selected)];
        for (text, run) in both {
            let button = self.kit.element(Button::new(&self.kit));
            button.layout().width(12.0).height(12.0);
            if let Some(button) = button.widget::<Button>() {
                button.set_text(Text::literal(text));
                button.on_click(method(element, move |own: &Self, _| {
                    run(own);
                }));
            }
            self.buttons.add_child(&button);
        }
        element.on(
            EventKind::DragSourceUpdate,
            method(element, Self::on_item_dragged),
        );
    }
}

impl Widget for ConfiguratorRow {
    fn element_name(&self) -> &str {
        "configurator"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let is_group = self.is_group();
        element.layout().gap_all(if is_group { 0.0 } else { 1.0 });

        let line = self.line.layout();
        line.flex_direction(FlexDirection::Row).gap_all(2.0);
        self.mark.layout().width(2.0).height(LINE_HEIGHT);
        self.mark
            .style()
            .set_background(Texture::fill(OVERRIDDEN_COLOR));
        self.arrow.layout().width(8.0).height(8.0).margin_all(3.0);
        set_displayed(&self.arrow, is_group);
        self.label.layout().height(LINE_HEIGHT);
        let vertical = crate::gui::ui::elements::keywords::Vertical::Center;
        self.label.style().set(P::ADAPTIVE_WIDTH, true);
        self.label.style().set(P::VERTICAL_ALIGN, vertical);
        set_displayed(&self.label, !self.described.name.is_empty());
        self.inline.layout().flex(Some(1.0));
        self.tip.layout().width(LINE_HEIGHT).height(LINE_HEIGHT);
        self.tip.style().set_background(icon("help"));
        self.tip.style().set_tooltips(self.described.tips.clone());
        set_displayed(&self.tip, !self.described.tips.is_empty());
        for part in [
            &self.mark,
            &self.arrow,
            &self.label,
            &self.inline,
            &self.tip,
        ] {
            self.line.add_child(part);
        }
        for part in [&self.line, &self.body, &self.buttons] {
            element.add_child(part);
        }
        self.draw_label(false);

        if is_group {
            element.add_class("__configurator-group__");
            line.padding_all(2.0);
            self.line
                .style()
                .set_background(texture(skin::RECT_RD_SOLID));
            self.body
                .layout()
                .margin_left(2.0)
                .gap_all(1.0)
                .padding_all(5.0);
            self.body.style().set_background(texture(skin::BORDER));
            self.line
                .on(EventKind::MouseDown, method(element, Self::on_line_pressed));
        }
        match &self.described.kind {
            ConfiguratorKind::Header { top_margin } => {
                element.layout().margin_top(*top_margin as f32);
            }
            ConfiguratorKind::Value(value) => {
                if matches!(value.editor, Editor::Row) {
                    let inline = self.inline.layout();
                    inline.flex_direction(FlexDirection::Row).gap_all(2.0);
                    inline.flex_wrap(FlexWrap::Wrap);
                }
                for kind in [EventKind::DragEnter, EventKind::DragLeave] {
                    self.inline.on_capture(kind, method(element, Self::on_drag));
                }
                self.inline
                    .on(EventKind::DragPerform, method(element, Self::on_drag));
            }
            _ => {}
        }
        if self.list().is_some() {
            self.set_up_list(element);
        }
        element.on(EventKind::MouseDown, method(element, Self::on_pressed));
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.on_tick()),
        );
        self.fill();
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use glam::Vec2;
    use serde_json::json;

    use super::super::super::core::{Binding, ConfigList, Configurable, NumberEditor, NumberType};
    use super::super::super::parser::ConfiguratorAccessors;
    use super::super::fixture::{Field, click_on, parts, type_into};
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, TestGame, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::util::ITreeNode;
    use crate::gui::ui::widget::ModularUI;
    use crate::syncdata::TypeDesc;

    /// The row an accessor describes for a field.
    fn typed(field: &Field, desc: TypeDesc, config: &Configurable) -> Configurator {
        let accessors = ConfiguratorAccessors::with_builtins();
        let accessor = accessors.find_by_type(&desc).expect("an accessor");
        accessor.create("field", field.binding(), config)
    }

    fn numbers() -> TypeDesc {
        TypeDesc::List(Box::new(TypeDesc::Named("Int")))
    }

    fn unfolded() -> Configurable {
        Configurable {
            collapse: false,
            ..Configurable::default()
        }
    }

    fn texts(row: &UIElement) -> Vec<String> {
        let fields = parts::<TextField>(row);
        fields
            .iter()
            .map(|field| of::<TextField>(field).raw_text())
            .collect()
    }

    fn row_of(element: &UIElement) -> &ConfiguratorRow {
        of(element)
    }

    /// Clicks with the right button, and gives the names in the menu.
    fn menu(ui: &ModularUI, on: &UIElement) -> Vec<(String, UIElement)> {
        let at = on.position() + on.size() / 2.0;
        ui.mouse_moved(at);
        ui.mouse_pressed(at, 1);
        ui.mouse_released(at, 1, Instant::now());
        ui.settle();
        let menus = parts::<Menu>(ui.root());
        assert!(menus.len() < 2, "one menu");
        let Some(menu) = menus.first() else {
            return Vec::new();
        };
        let entries = of::<Menu>(menu).entries().into_iter();
        let entry = |(node, element): (crate::gui::ui::util::MenuNode, UIElement)| match node.key()
        {
            crate::gui::ui::util::MenuKey::Entry { name, .. } => (name.clone(), element),
            crate::gui::ui::util::MenuKey::CrossLine => (String::new(), element),
        };
        entries.map(entry).collect()
    }

    #[test]
    fn a_list_is_added_to_removed_from_and_undone() {
        let bench = Bench::new();
        let field = Field::new(json!([1, 2, 3]));
        let config = Configurable {
            default: Some(json!(9)),
            ..Configurable::default()
        };
        let described = typed(&field, numbers(), &config);
        let (row, ui) = field.show(&bench, described);
        let own = row_of(&row);
        assert!(own.is_folded() && !own.body.is_displayed());
        click_on(&ui, &own.label);
        assert!(!own.is_folded() && own.body.is_displayed());
        assert_eq!(texts(&row), ["1", "2", "3"]);

        // Nothing is selected, so there is nothing to remove, and a new one goes last.
        let [add, remove] = &own.buttons.children()[..] else {
            panic!("two buttons");
        };
        assert!(!remove.is_displayed() && !own.remove_selected());
        click_on(&ui, add);
        assert_eq!(field.get(), json!([1, 2, 3, 9]));
        // After the one that is.
        click_on(&ui, &parts::<TextField>(&row)[0]);
        assert_eq!(own.selected(), Some(0));
        assert!(remove.is_displayed());
        click_on(&ui, add);
        assert_eq!(field.get(), json!([1, 9, 2, 3, 9]));
        ui.settle();
        click_on(&ui, remove);
        assert_eq!(field.get(), json!([9, 2, 3, 9]));
        assert_eq!((own.selected(), remove.is_displayed()), (None, false));
        assert_eq!(texts(&row), ["9", "2", "3", "9"]);

        assert_eq!(field.heard(), 3);
        for before in [
            json!([1, 9, 2, 3, 9]),
            json!([1, 2, 3, 9]),
            json!([1, 2, 3]),
        ] {
            field.undo();
            assert_eq!(field.get(), before);
        }
        ui.request_focus(None);
        ui.tick();
        assert_eq!(texts(&row), ["1", "2", "3"], "it follows");
    }

    #[test]
    fn what_is_removed_from_a_set_is_what_was_selected() {
        let bench = Bench::new();
        let field = Field::new(json!([1, 5, 9]));
        let set = TypeDesc::Set(Box::new(TypeDesc::Named("Int")));
        let (row, ui) = field.show(&bench, typed(&field, set, &unfolded()));
        let own = row_of(&row);
        own.select(Some(0));
        // It is the second now, and its row still the first.
        type_into(&parts::<TextField>(&row)[0], "7");
        assert_eq!(texts(&row), ["7", "5", "9"]);
        assert!(own.remove_selected());
        assert_eq!(field.get(), json!([5, 9]));
        // The selection goes along when the rows are put in order.
        own.select(Some(0));
        type_into(&parts::<TextField>(&row)[0], "20");
        ui.request_focus(None);
        ui.tick();
        assert_eq!(texts(&row), ["9", "20"]);
        assert_eq!(own.selected(), Some(1));
    }

    #[test]
    fn something_in_a_list_is_dragged_to_another_place() {
        let bench = Bench::new();
        let field = Field::new(json!([1, 2, 3]));
        let (row, ui) = field.show(&bench, typed(&field, numbers(), &unfolded()));
        let own = row_of(&row);
        let middle = |index: usize| {
            let item = &own.body.children()[index];
            let grip = &item.children()[0];
            grip.position() + grip.size() / 2.0
        };
        let (first, last) = (middle(0), middle(2));
        ui.mouse_moved(first);
        ui.mouse_pressed(first, 0);
        ui.mouse_moved(first + Vec2::ONE);
        assert_eq!(field.heard(), 0, "not far enough");
        ui.mouse_moved(last + Vec2::Y * 4.0);
        assert_eq!(field.get(), json!([2, 3, 1]));
        assert_eq!(own.selected(), Some(2));
        ui.settle();
        ui.mouse_moved(middle(0) - Vec2::Y * 4.0);
        assert_eq!(field.get(), json!([1, 2, 3]));
        ui.mouse_released(first, 0, Instant::now());
        ui.settle();
        assert_eq!((texts(&row).len(), field.heard()), (3, 2));

        // Not where it may not be.
        let fixed = Configurable {
            list: Some(ConfigList {
                can_add: false,
                can_remove: false,
                can_reorder: false,
                ..ConfigList::default()
            }),
            ..unfolded()
        };
        let (row, _ui) = field.show(&bench, typed(&field, numbers(), &fixed));
        let own = row_of(&row);
        own.select(Some(1));
        assert!(!own.add_item() && !own.remove_selected() && !own.move_item(0, 1));
        assert_eq!(own.select(Some(7)).selected(), None);
        assert!(own.buttons.children().iter().all(|it| !it.is_displayed()));
    }

    #[test]
    fn what_is_typed_stays_until_the_user_is_done() {
        let bench = Bench::new();
        // A field that takes no more than 8.
        let held = Rc::new(Cell::new(1));
        let (read, write) = (Rc::clone(&held), Rc::clone(&held));
        let binding = Binding::new(
            move || json!(read.get()),
            move |value| write.set(value.as_i64().unwrap_or(0).min(8)),
        );
        let field = Field::new(Value::Null);
        let number = Editor::Number(NumberEditor::new(NumberType::Integer, None));
        let mut described = field.describe(number);
        if let ConfiguratorKind::Value(value) = &mut described.kind {
            value.binding = binding;
        }
        let (row, ui) = field.show(&bench, described.clone());
        let text = parts::<TextField>(&row).remove(0);
        type_into(&text, "12");
        assert_eq!(held.get(), 8);
        ui.tick();
        assert_eq!(texts(&row), ["12"], "it is being typed");
        ui.request_focus(None);
        ui.tick();
        assert_eq!(texts(&row), ["8"], "and then says what is there");
        held.set(5);
        ui.tick();
        assert_eq!(texts(&row), ["5"]);
        assert_eq!(field.heard(), 1, "none of which is a change of the user's");

        // Unless it was said not to look.
        if let ConfiguratorKind::Value(value) = &mut described.kind {
            value.force_update = false;
        }
        let (row, ui) = field.show(&bench, described);
        held.set(6);
        ui.tick();
        assert_eq!(texts(&row), ["5"]);
    }

    #[test]
    fn a_choice_brings_rows_and_takes_them_away() {
        let bench = Bench::new();
        let field = Field::new(json!("slow"));
        let config = Configurable {
            selector: Some(super::super::super::core::ConfigSelector {
                candidates: vec![json!("slow"), json!("fast")],
                sub_configurator: Some(Rc::new(|mode, group| {
                    if mode == "fast" {
                        group.add(Configurator::new("boost", ConfiguratorKind::Blank));
                    }
                })),
                ..Default::default()
            }),
            ..Configurable::default()
        };
        let described = typed(&field, TypeDesc::Named("String"), &config);
        let (row, ui) = field.show(&bench, described);
        let own = row_of(&row);
        assert!(!own.body.is_displayed());
        let selector = parts::<Selector>(&row).remove(0);
        of::<Selector>(&selector).set_value(json!("fast"), true);
        assert_eq!((field.get(), own.body.children().len()), (json!("fast"), 1));
        ui.settle();
        assert!(own.body.is_displayed());
        field.undo();
        ui.tick();
        ui.settle();
        assert!(own.body.children().is_empty() && !own.body.is_displayed());
    }

    #[test]
    fn a_stack_shows_what_its_parts_make_of_it() {
        use crate::gui::ui::elements::stacks::ItemSlot;
        let bench = Bench::new();
        let field = Field::new(Value::Null);
        let described = typed(
            &field,
            TypeDesc::Named("ItemStack"),
            &Configurable::default(),
        );
        let (row, ui) = field.show(&bench, described);
        let own = row_of(&row);
        assert!(own.is_folded());
        own.set_folded(false);
        ui.settle();
        let slot = |row: &UIElement| of::<ItemSlot>(&parts::<ItemSlot>(row)[0]).value();
        assert_eq!(slot(&row), None);
        type_into(&parts::<TextField>(&row)[0], "minecraft:stone");
        assert_eq!(field.get(), json!({ "id": "minecraft:stone", "count": 1 }));
        assert_eq!(slot(&row).map(|stack| stack.count), Some(1));
        assert_eq!(field.log.borrow()[0].0, "configurator.item");

        // Another block has other rows.
        let field =
            Field::new(json!({ "Name": "minecraft:oak_log", "Properties": { "axis": "x" } }));
        let described = typed(
            &field,
            TypeDesc::Named("BlockState"),
            &Configurable::default(),
        );
        let (row, ui) = field.show(&bench, described);
        row_of(&row).set_folded(false);
        let count = |row: &UIElement| parts::<TextField>(row).len();
        assert_eq!(count(&row), 2);
        type_into(&parts::<TextField>(&row)[0], "minecraft:dirt");
        ui.request_focus(None);
        ui.tick();
        assert_eq!(field.get(), json!({ "Name": "minecraft:dirt" }));
        assert_eq!(count(&row), 1);
    }

    #[test]
    fn a_value_is_copied_pasted_and_dropped() {
        let bench = Bench::new();
        let field = Field::new(json!([1.0, 2.0, 3.0]));
        let vector = || TypeDesc::Named("Vec3");
        let (row, ui) = field.show(&bench, typed(&field, vector(), &Configurable::default()));
        assert_eq!(texts(&row), ["1", "2", "3"]);
        let own = row_of(&row);
        let names = |entries: &[(String, UIElement)]| {
            let name =
                |(name, _): &(String, UIElement)| name.rsplit('.').next().unwrap().to_owned();
            entries.iter().map(name).collect::<Vec<_>>()
        };
        let entries = menu(&ui, &own.label);
        assert_eq!(names(&entries), ["copy"], "nothing to paste");
        click_on(&ui, &entries[0].1);
        assert_eq!(*bench.game.clipboard.borrow(), "[1.0,2.0,3.0]");

        bench.game.clipboard.replace("[7, 8, 9]".to_owned());
        let entries = menu(&ui, &own.label);
        assert_eq!(names(&entries), ["copy", "paste"]);
        click_on(&ui, &entries[1].1);
        assert_eq!(field.get(), json!([7.0, 8.0, 9.0]));
        assert_eq!(texts(&row), ["7", "8", "9"]);
        // The menu of a part is the part's.
        let part = parts::<ConfiguratorRow>(&row).remove(1);
        let entries = menu(&ui, &row_of(&part).label);
        click_on(&ui, &entries[0].1);
        assert_eq!(*bench.game.clipboard.borrow(), "7.0");

        let source = bench.kit.element("source", "width: 10; height: 10");
        ui.root().add_child(&source);
        ui.settle();
        // Whether the vector and its first number light up, before it is let go there.
        let drop = |value: Value| {
            let first = parts::<ConfiguratorRow>(&row).remove(1);
            let both = [&own.inline, &row_of(&first).inline];
            let at = both[1].position() + both[1].size() / 2.0;
            let are_lit = || {
                ui.settle();
                both.map(|inline| inline.style().overlay() != Texture::default())
            };
            source.start_drag(Drag::new(value, Texture::default()));
            ui.mouse_moved(Vec2::splat(190.0));
            ui.mouse_moved(at);
            let lit = are_lit();
            ui.mouse_released(at, 0, Instant::now());
            assert_eq!(are_lit(), [false; 2]);
            lit
        };
        assert_eq!(drop(json!(5)), [false, true]);
        assert_eq!(field.get(), json!([5.0, 8.0, 9.0]));
        assert_eq!(drop(json!([1, 1, 1])), [true, false]);
        assert_eq!(field.get(), json!([1.0, 1.0, 1.0]));
        assert_eq!(drop(json!("no number")), [false, false]);
        assert_eq!(field.heard(), 3);
        row.set_active(false);
        assert_eq!(names(&menu(&ui, &own.label)), ["copy"]);
    }

    #[test]
    fn whoever_made_the_rows_adds_to_them() {
        let bench = Bench::with(TestGame::default());
        let field = Field::new(json!(1));
        let number = || Editor::Number(NumberEditor::new(NumberType::Integer, None));
        let mut group = ConfiguratorGroup {
            collapse: false,
            ..ConfiguratorGroup::default()
        };
        group.add(field.describe(number()));
        let described = Configurator {
            tips: vec!["a tip".to_owned()],
            ..Configurator::new("group", ConfiguratorKind::Group(group))
        };
        let reverted = Rc::new(Cell::new(0));
        let count = Rc::clone(&reverted);
        let held = Rc::clone(&field.held);
        let hooks = RowHooks {
            menu: Some(Rc::new(move |row, menu| {
                let count = Rc::clone(&count);
                menu.leaf(format!("revert {}", row.name).as_str(), move || {
                    count.set(count.get() + 1);
                });
            })),
            is_overridden: Some(Rc::new(move |row| {
                row.as_value().is_some() && *held.borrow() != 1
            })),
            ..field.hooks()
        };
        let element = bench
            .tools
            .element(ConfiguratorRow::new(&bench.tools, described, hooks));
        let ui = bench.show(&element);
        let own = row_of(&element);
        assert!(own.tip.is_displayed());
        let inner = parts::<ConfiguratorRow>(&element).remove(1);
        let is_marked = |row: &UIElement| {
            ui.settle();
            let own = row_of(row);
            let label = of::<TextElement>(&own.label).value();
            assert_eq!(label.0[0].style.bold.is_some(), own.mark.is_displayed());
            own.mark.is_displayed()
        };
        assert!(!is_marked(&inner) && !is_marked(&element));
        type_into(&parts::<TextField>(&inner)[0], "2");
        assert!(is_marked(&inner) && !is_marked(&element));
        field.undo();
        ui.tick();
        assert!(!is_marked(&inner));

        let entries = menu(&ui, &row_of(&inner).label);
        assert_eq!(entries.last().unwrap().0, "revert field");
        click_on(&ui, &entries.last().unwrap().1);
        assert_eq!(reverted.get(), 1);
        let entries = menu(&ui, &own.label);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].0, "revert group");
    }

    #[test]
    fn a_group_with_a_switch_folds_with_it() {
        let bench = Bench::new();
        let field = Field::new(json!(true));
        let mut group = ConfiguratorGroup {
            collapse: false,
            ..ConfiguratorGroup::default()
        };
        group.add_toggle(field.binding());
        group.add(Configurator::new("inner", ConfiguratorKind::Blank));
        let described = Configurator::new("group", ConfiguratorKind::Group(group));
        let (row, ui) = field.show(&bench, described);
        let own = row_of(&row);
        click_on(&ui, &own.inline.children()[0]);
        assert_eq!((field.get(), own.is_folded()), (json!(false), true));
        click_on(&ui, &own.label);
        assert!(own.is_folded(), "not while it is off");
        field.undo();
        ui.tick();
        let switch = parts::<Switch>(&row).remove(0);
        assert!(of::<Switch>(&switch).value());
        click_on(&ui, &own.label);
        assert!(!own.is_folded());
        // Switched off from elsewhere.
        field.held.replace(json!(false));
        ui.tick();
        assert!(own.is_folded());
    }

    #[test]
    fn a_heading_is_above_what_it_is_for() {
        let bench = Bench::new();
        let field = Field::new(Value::Null);
        let header = Configurator::new("Motion", ConfiguratorKind::Header { top_margin: 5 });
        let (row, _ui) = field.show(&bench, header);
        assert_eq!(row.position().y, 5.0);
        let own = row_of(&row);
        let label = of::<TextElement>(&own.label).value();
        assert_eq!(label.0[0].style.bold, Some(true));
        assert!(!own.arrow.is_displayed() && !own.tip.is_displayed());
        // And one without a name has no label.
        let (row, _ui) = field.show(&bench, Configurator::new("", ConfiguratorKind::Blank));
        assert!(!row_of(&row).label.is_displayed());
    }

    #[test]
    fn a_row_that_is_gone_is_not_held_by_what_was_in_it() {
        let bench = Bench::new();
        let field = Field::new(json!([[1.0, 2.0, 3.0]]));
        let vectors = TypeDesc::List(Box::new(TypeDesc::Named("Vec3")));
        let (row, ui) = field.show(&bench, typed(&field, vectors, &unfolded()));
        let gone: Vec<_> = row.flatten().iter().map(UIElement::downgrade).collect();
        assert!(gone.len() > 20);
        row.remove_self();
        drop((row, ui));
        assert!(gone.iter().all(|element| element.upgrade().is_none()));
    }
}
