//! `GridMarqueeSelection`, `ResourceBottomBar`, and what `ResourceProviderContainer` and `AssetBrowser` both
//! have: cells with a picture and a name, of which some are selected.
//!
//! # Written once
//!
//! The two Java classes each have all of this, and nothing is shared: `selectRangeTo`, `toggleSelect…`,
//! `setSelected…`, the visible ones in order, the press that waits for the button to come up, the highlight,
//! the keys, and the drag. They were copied, for one is keyed by a path and the other by a file. Here that is
//! [`Grid`], over anything that is a [`GridItem`], and both panels have one.
//!
//! What is selected is decided without an element. [`Selection`] is what clicks do to a list, and [`Marquee`]
//! is a rectangle, a window and some boxes. The grid gives them the numbers.
//!
//! # Cells that stay
//!
//! In Java a change to a folder makes all of its cells anew. A picture may be a whole scene, so there is a
//! second way for the slider and a third for the search, and still a cell that is made anew at the wrong
//! moment loses the drag that was pressed on it. Here a grid is [shown](Grid::show) items, keeps the cell of
//! each that is as it was, and makes the others. The search hides cells, as there.
//!
//! # Deviations
//!
//! - A drag starts when the pointer leaves the cell, and not when it goes from the picture to the name.
//! - The marquee selects nothing that the search hides, wherever that was laid out before.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::rc::Rc;

use glam::Vec2;
use taffy::{AlignContent, AlignItems, FlexDirection, FlexWrap, Position};

use super::library::CELL_WIDTHS;
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::edit::keys;
use crate::gui::ui::elements::keywords::{
    Axis, Horizontal, ScrollDisplay, ScrollerMode, TextWrap, Vertical,
};
use crate::gui::ui::elements::range::RangeBar;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{icon, texture};
use crate::gui::ui::elements::text::{Text, TextElement};
use crate::gui::ui::elements::text_field::TextField;
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::widget::{Drag, EventKind, UIElement, UIEvent, Widget};

const FULL: Length = Length::Percent(100.0);
/// `defaultSelectedTexture` — a light blue wash over the cell.
pub const SELECTED: &str = "#554852ff";
/// `DRAG_THRESHOLD` — how far the pointer has to go before a press is a marquee.
const DRAG_THRESHOLD: f32 = 2.0;
/// `INLINE_RENAME_MIN_WIDTH`.
const MIN_RENAME_WIDTH: f32 = 90.0;
/// `SLIDER_WIDTH`.
const SLIDER_WIDTH: f32 = 44.0;
/// `LDLibFonts.JETBRAINS_MONO_BOLD`.
const NAME_FONT: &str = "ldlib2:jetbrains_mono_bold";
/// `GLFW_KEY_F2`.
const F2: i32 = 291;
/// `GridMarqueeSelection.CLASS_SELECTION_RECT`.
pub const MARQUEE_CLASS: &str = "__resource-drag-selection__";
/// `CLASS_RENAME_FIELD`.
pub const RENAME_CLASS: &str = "__resource-rename-field__";
/// On a cell that is selected.
pub const SELECTED_CLASS: &str = "__selected__";

/// Something for a menu, a dialog or a child to call that ends up in `owner`'s widget, and holds `owner`
/// weakly.
pub(in crate::editor) fn weakly<W: Widget, A, F: Fn(&W, A) + 'static>(
    owner: &UIElement,
    run: F,
) -> impl Fn(A) + 'static + use<W, A, F> {
    let owner = owner.downgrade();
    move |with| {
        let owner = owner.upgrade();
        if let Some(widget) = owner.as_ref().and_then(UIElement::widget::<W>) {
            run(widget, with);
        }
    }
}

/// `ResourceProviderContainer.createToolbarButton` and `AssetBrowser.iconButton` — a picture to press.
pub(in crate::editor) fn tool(
    kit: &Toolkit,
    picture: &str,
    tooltip: &str,
    run: impl Fn(&UIElement) + 'static,
) -> UIElement {
    let tool = kit.element(Button::new(kit));
    tool.add_class("__resource-toolbar_button__");
    let layout = tool.layout();
    layout.width(10.0).height(10.0).padding_all(0.0);
    layout.flex_shrink(Some(0.0));
    tool.style().set_tooltips(vec![tooltip.to_owned()]);
    if let Some(button) = tool.widget::<Button>() {
        button.show_text(false);
        button.on_click(move |event| {
            event.stop_propagation();
            run(&event.current);
        });
    }
    set_tool_icon(&tool, picture);
    tool
}

/// Gives a [`tool`] another picture, for one that shows what it is set to.
pub(in crate::editor) fn set_tool_icon(tool: &UIElement, picture: &str) {
    let base = icon(picture);
    let hover = Texture {
        color: Some(0xff66_6666_u32 as i32),
        ..base.clone()
    };
    let style = tool.style();
    style.set(P::BASE_BACKGROUND, base.clone());
    style.set(P::HOVER_BACKGROUND, hover);
    style.set(P::PRESSED_BACKGROUND, base);
}

// ---- what is selected ----

/// Each once, where it is first.
fn distinct<K: Clone + Eq + Hash>(keys: impl IntoIterator<Item = K>) -> Vec<K> {
    let mut seen = HashSet::new();
    let keys = keys.into_iter();
    keys.filter(|key| seen.insert(key.clone())).collect()
}

/// `selectedResources`, `selected` and `selectionAnchor` — what clicks make of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct Selection<K> {
    keys: Vec<K>,
    anchor: Option<K>,
}

impl<K> Default for Selection<K> {
    fn default() -> Self {
        Self {
            keys: Vec::new(),
            anchor: None,
        }
    }
}

impl<K: Clone + Eq + Hash> Selection<K> {
    /// `getSelectedResources`, the first selected first.
    pub fn keys(&self) -> &[K] {
        &self.keys
    }

    /// `getSelected` — the one that a click was last on.
    pub fn primary(&self) -> Option<&K> {
        self.keys.last()
    }

    /// `isSelected`.
    pub fn contains(&self, key: &K) -> bool {
        self.keys.contains(key)
    }

    /// `setSelectedResources`. The last of them is the primary one. False when they are those there were.
    pub fn set(&mut self, keys: impl IntoIterator<Item = K>) -> bool {
        let keys = distinct(keys);
        let is_new = keys != self.keys;
        self.keys = keys;
        let is_kept = |anchor: &K| self.keys.contains(anchor);
        if !self.anchor.as_ref().is_some_and(is_kept) {
            self.anchor = self.primary().cloned();
        }
        is_new
    }

    /// `selectResource` — a click.
    pub fn select(&mut self, key: K) -> bool {
        self.anchor = Some(key.clone());
        self.set([key])
    }

    /// `toggleSelectResource` — a click with ctrl. True when `key` is selected now.
    pub fn toggle(&mut self, key: K) -> bool {
        let is_added = !self.contains(&key);
        let mut keys = std::mem::take(&mut self.keys);
        if is_added {
            self.anchor = Some(key.clone());
            keys.push(key);
        } else {
            keys.retain(|other| *other != key);
        }
        self.set(keys);
        is_added
    }

    /// `selectRangeTo` — a click with shift: everything in `order` from the last one clicked without it to
    /// `key`. False when `key` is not in there.
    pub fn extend_to(&mut self, key: &K, order: &[K], is_additive: bool) -> bool {
        let place = |key: &K| order.iter().position(|other| other == key);
        let Some(to) = place(key) else {
            return false;
        };
        let anchor = self.anchor.as_ref().and_then(place);
        let from = anchor.or_else(|| place(self.primary()?)).unwrap_or(to);
        let range = &order[from.min(to)..=from.max(to)];
        let before = std::mem::take(&mut self.keys);
        let before = before.into_iter().filter(|_| is_additive);
        // The one that was clicked is the last.
        let keys = before
            .chain(range.iter().cloned())
            .filter(|other| other != key);
        let keys: Vec<_> = keys.chain([key.clone()]).collect();
        self.anchor = Some(order[from].clone());
        self.set(keys);
        true
    }
}

/// A box, by its corners up left and down right.
pub type Span = (Vec2, Vec2);

/// `GridMarqueeSelection.MarqueeDrag` — a rectangle that is drawn over cells to select them.
#[derive(Clone, Debug)]
pub struct Marquee<K> {
    start: Vec2,
    /// `baseSelection` — what was selected before, and stays so.
    base: Vec<K>,
    is_dragged: bool,
}

impl<K: Clone + Eq + Hash> Marquee<K> {
    /// `onMouseDown` — begins at `start`. `base` stays selected, whatever it is drawn over.
    pub fn new(start: Vec2, base: Vec<K>) -> Self {
        Self {
            start,
            base,
            is_dragged: false,
        }
    }

    /// The rectangle, with the pointer `at` its other corner.
    pub fn span(&self, at: Vec2) -> Span {
        (self.start.min(at), self.start.max(at))
    }

    /// `onDragSourceUpdate` — what is selected with the pointer `at` the other corner: every cell it touches
    /// of those in the `window`, for the others are scrolled out of sight. `None` until it was dragged at all.
    pub fn select(
        &mut self,
        at: Vec2,
        window: Span,
        cells: impl IntoIterator<Item = (K, Span)>,
    ) -> Option<Vec<K>> {
        let (start, end) = self.span(at);
        self.is_dragged |= (end - start).max_element() >= DRAG_THRESHOLD;
        if !self.is_dragged {
            return None;
        }
        let (start, end) = (start.max(window.0), end.min(window.1));
        let is_seen = start.cmple(end).all();
        let hits = cells
            .into_iter()
            .filter(|(_, (from, to))| is_seen && from.cmple(end).all() && to.cmpge(start).all());
        let hits = hits.map(|(key, _)| key);
        Some(distinct(self.base.iter().cloned().chain(hits)))
    }
}

/// What is dragged while a marquee is drawn.
struct MarqueeDrag;

// ---- the grid ----

/// Something with a cell. Its cell is made anew when it is not equal to what it was.
pub trait GridItem: Clone + PartialEq + 'static {
    /// What tells it from the others.
    type Key: Clone + Eq + Hash + 'static;

    /// Its own.
    fn key(&self) -> &Self::Key;

    /// What is written in the cell, as it is.
    fn name(&self) -> &str;
}

/// What [`Grid`] puts into a cell besides the name.
pub struct CellLook {
    /// `uiSupplier` — the picture.
    pub picture: UIElement,
    /// A class for the cell, if any.
    pub class: &'static str,
    /// What is said while the pointer is on it.
    pub tooltips: Vec<String>,
    /// `markReadOnly` — has a mark in its corner.
    pub is_locked: bool,
}

impl CellLook {
    /// Only a picture.
    pub fn new(picture: UIElement) -> Self {
        Self {
            picture,
            class: "",
            tooltips: Vec::new(),
            is_locked: false,
        }
    }
}

/// What a user did to a grid. The rest it does by itself.
#[derive(Clone, Debug, PartialEq)]
pub enum GridEvent<K> {
    /// Something else is selected, for whatever reason.
    Changed,
    /// `onResourceSelect` — this one was clicked, and is selected.
    Picked(K),
    /// It was clicked twice.
    Opened(K),
    /// The right button went down, on one that is selected now or on none.
    Menu {
        /// On which.
        on: Option<K>,
        /// Where in the UI.
        at: Vec2,
    },
    /// The key to delete what is selected.
    Delete,
    /// The key to rename this one.
    Rename(K),
    /// The slider has another cell width. `is_done` once it was let go.
    Resized {
        /// Whether it stays so.
        is_done: bool,
    },
}

struct Entry<T> {
    item: T,
    element: UIElement,
    is_shown: bool,
}

struct Renaming<K> {
    key: K,
    field: UIElement,
    done: Rc<dyn Fn(&str)>,
}

type Maker<T> = Rc<dyn Fn(&T) -> CellLook>;
type Filter<T> = Rc<dyn Fn(&T) -> bool>;
type Listener<K> = Rc<dyn Fn(GridEvent<K>)>;
type DragMaker<K> = Rc<dyn Fn(&[K]) -> Option<Drag>>;

/// The cells, and the strip below them. See the module header.
pub struct Grid<T: GridItem> {
    kit: Toolkit,
    own: Own,
    /// `scrollerView`, a [`ScrollerView`].
    pub scroller: UIElement,
    /// `bottomBar`.
    pub bar: UIElement,
    /// `pathLabel`, a [`TextElement`].
    pub info: UIElement,
    /// `slider`, a [`RangeBar`] — how large the cells are.
    pub slider: UIElement,
    /// The rectangle, while there is one.
    marquee_box: UIElement,
    /// Whether it is a list, and how large a cell is.
    look: Cell<(bool, i32)>,
    make: Maker<T>,
    entries: RefCell<Vec<Entry<T>>>,
    filter: RefCell<Option<Filter<T>>>,
    selection: RefCell<Selection<T::Key>>,
    marquee: RefCell<Option<Marquee<T::Key>>>,
    /// `lastClickPath` — the button went down on it.
    pressed: RefCell<Option<T::Key>>,
    /// `pendingCollapsePath` — it is one of several that are selected. It alone is once the button comes up,
    /// unless all of them were dragged away until then.
    is_collapsing: Cell<bool>,
    renaming: RefCell<Option<Renaming<T::Key>>>,
    listener: RefCell<Option<Listener<T::Key>>>,
    drag: RefCell<Option<DragMaker<T::Key>>>,
}

impl<T: GridItem> Grid<T> {
    /// With nothing in it. `make` is what each item looks like.
    pub fn new(kit: &Toolkit, make: impl Fn(&T) -> CellLook + 'static) -> Self {
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.layout().width(FULL).flex(Some(1.0));
        let style = scroller.style();
        style.set(P::SCROLLER_VIEW_MODE, ScrollerMode::Vertical);
        style.set(P::SCROLLER_VERTICAL_DISPLAY, ScrollDisplay::Always);

        let bar = kit.part("__resource-bottom-bar__");
        let layout = bar.layout();
        layout.width(FULL).height(11.0).gap_all(4.0);
        layout.padding_horizontal(3.0);
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        let info = kit.text_row(Text::default());
        info.add_class("__resource-bottom-bar_path__");
        info.layout().flex(Some(1.0)).height(FULL);
        info.style().set(P::FONT_SIZE, 6.0);
        let slider = kit.element(RangeBar::slider(kit, Axis::Horizontal));
        slider.add_class("__resource-bottom-bar_slider__");
        slider.layout().width(SLIDER_WIDTH);
        let tooltip = "editor.resource.preview_size".to_owned();
        slider.style().set_tooltips(vec![tooltip]);
        bar.add_child(&info);
        bar.add_child(&slider);

        let marquee_box = kit.part(MARQUEE_CLASS);
        marquee_box.layout().position_type(Position::Absolute);
        let look = "sdf(#8844aaff, 0 0 0 0, 0.5, #ff44aaff)";
        marquee_box.style().set_background(texture(look));
        marquee_box.set_allow_hit_test(false);
        marquee_box.mark_as_internal();
        Self {
            kit: kit.clone(),
            own: Own::default(),
            scroller,
            bar,
            info,
            slider,
            marquee_box,
            look: Cell::new((false, 30)),
            make: Rc::new(make),
            entries: RefCell::default(),
            filter: RefCell::default(),
            selection: RefCell::default(),
            marquee: RefCell::default(),
            pressed: RefCell::default(),
            is_collapsing: Cell::new(false),
            renaming: RefCell::default(),
            listener: RefCell::default(),
            drag: RefCell::default(),
        }
    }

    /// Called with everything a user does, in place of whoever was.
    pub fn on_event(&self, listener: impl Fn(GridEvent<T::Key>) + 'static) -> &Self {
        self.listener.replace(Some(Rc::new(listener)));
        self
    }

    /// `onDragProvider` — what is dragged when those are: the one under the pointer, or all that are
    /// selected if it is one of them. Without it nothing is.
    pub fn set_drag(&self, make: impl Fn(&[T::Key]) -> Option<Drag> + 'static) -> &Self {
        self.drag.replace(Some(Rc::new(make)));
        self
    }

    fn tell(&self, event: GridEvent<T::Key>) {
        let listener = self.listener.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
    }

    fn view(&self) -> Option<&ScrollerView> {
        self.scroller.widget()
    }

    /// `viewPort` — what has the focus while the keys are for the grid.
    pub fn port(&self) -> Option<&UIElement> {
        self.view().map(|view| &view.port)
    }

    // ---- cells ----

    /// `reloadResourceContainer` — has a cell for each of `items`, in that order. What is not there any more
    /// is not selected either.
    pub fn show(&self, items: impl IntoIterator<Item = T>) {
        let Some(view) = self.view() else {
            return;
        };
        let before = self.entries.take().into_iter();
        let mut before: HashMap<_, _> = before
            .map(|entry| (entry.item.key().clone(), entry))
            .collect();
        let mut entries: Vec<Entry<T>> = Vec::new();
        for item in items {
            let known = before.remove(item.key());
            let entry = match known {
                Some(entry) if entry.item == item => entry,
                gone => {
                    if let Some(gone) = gone {
                        gone.element.remove_self();
                    }
                    let element = self.make_cell(&item);
                    Entry {
                        item,
                        element,
                        is_shown: true,
                    }
                }
            };
            entries.push(entry);
        }
        for gone in before.into_values() {
            gone.element.remove_self();
        }
        for (index, entry) in entries.iter().enumerate() {
            if entry.element.parent().is_none() {
                view.container.add_child_at(&entry.element, index);
            }
        }
        let order: Vec<_> = entries.iter().map(|entry| entry.element.clone()).collect();
        if view.container.children() != order {
            view.container.reorder_children(&order);
        }
        self.entries.replace(entries);
        let key = self.renaming.borrow().as_ref().map(|own| own.key.clone());
        if key.is_some_and(|key| self.cell(&key).is_none()) {
            self.stop_renaming(false);
        }
        self.refilter();
    }

    /// `applySearchFilter` — hides the cells `is_shown` is false for. They are not selected either, or a menu
    /// would be about something nobody can see.
    pub fn set_filter(&self, is_shown: impl Fn(&T) -> bool + 'static) {
        self.filter.replace(Some(Rc::new(is_shown)));
        self.refilter();
    }

    fn refilter(&self) {
        let filter = self.filter.borrow().clone();
        for entry in self.entries.borrow_mut().iter_mut() {
            let is_shown = filter.as_ref().is_none_or(|filter| filter(&entry.item));
            if entry.is_shown != is_shown {
                entry.is_shown = is_shown;
                set_displayed(&entry.element, is_shown);
            }
        }
        let shown: HashSet<_> = self.order().into_iter().collect();
        let selected = self.selected().into_iter();
        let selected: Vec<_> = selected.filter(|key| shown.contains(key)).collect();
        if !self.select_all_of(selected) {
            // The cells may be new all the same.
            self.repaint();
        }
    }

    /// `visiblePathsInOrder`.
    pub fn order(&self) -> Vec<T::Key> {
        let entries = self.entries.borrow();
        let shown = entries.iter().filter(|entry| entry.is_shown);
        shown.map(|entry| entry.item.key().clone()).collect()
    }

    /// The item with that key, hidden or not.
    pub fn item(&self, key: &T::Key) -> Option<T> {
        let entries = self.entries.borrow();
        let entry = entries.iter().find(|entry| entry.item.key() == key)?;
        Some(entry.item.clone())
    }

    /// The cell of that key, hidden or not.
    pub fn cell(&self, key: &T::Key) -> Option<UIElement> {
        let entries = self.entries.borrow();
        let entry = entries.iter().find(|entry| entry.item.key() == key)?;
        Some(entry.element.clone())
    }

    /// `keyAt` — of the cell that `element` is, or is in.
    pub fn key_at(&self, element: &UIElement) -> Option<T::Key> {
        let path = element.path();
        let entries = self.entries.borrow();
        let entry = entries.iter().find(|entry| path.contains(&entry.element))?;
        Some(entry.item.key().clone())
    }

    /// `createResourceCell` — a box for the picture, and the name below or beside it.
    fn make_cell(&self, item: &T) -> UIElement {
        let look = (self.make)(item);
        let (is_list, _) = self.look.get();
        let cell = self.kit.part("__resource-cell__");
        let layout = cell.layout();
        layout.gap_all(2.0);
        if is_list {
            layout.width(FULL).margin_vertical(1.0);
            layout.flex_direction(FlexDirection::Row);
        } else {
            layout.margin_all(3.0);
        }
        cell.add_class(if is_list {
            "__resource-cell_list__"
        } else {
            "__resource-cell_grid__"
        });
        if !look.class.is_empty() {
            cell.add_class(look.class);
        }
        cell.style().set_tooltips(look.tooltips);

        let thumbnail = self.kit.part("__resource-cell_thumbnail__");
        let layout = thumbnail.layout();
        layout.align_items(Some(AlignItems::Center));
        layout.justify_content(Some(AlignContent::Center));
        layout.flex_shrink(Some(0.0));
        thumbnail.add_child(&look.picture);
        if look.is_locked {
            let mark = self.kit.part("__resource-cell_read-only__");
            let layout = mark.layout();
            layout.position_type(Position::Absolute).right(0.0).top(0.0);
            layout.width(Length::Percent(35.0)).aspect_ratio(Some(1.0));
            mark.style().set_background(icon("edit_off"));
            mark.set_allow_hit_test(false);
            thumbnail.add_child(&mark);
        }

        let label = self.kit.element(TextElement::label(&self.kit));
        label.add_class("__resource-cell_label__");
        let style = label.style();
        style.lss("font", NAME_FONT);
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::TEXT_WRAP, TextWrap::HoverRoll);
        style.set_overflow_visible(false);
        if is_list {
            style.set(P::HORIZONTAL_ALIGN, Horizontal::Left);
            style.set(P::FONT_SIZE, 9.0);
            label.layout().flex(Some(1.0)).height(FULL);
        } else {
            style.set(P::HORIZONTAL_ALIGN, Horizontal::Center);
            style.set(P::FONT_SIZE, 5.0);
            label.layout().height(14.0);
        }
        if let Some(label) = label.widget::<TextElement>() {
            label.set_text(Text::literal(item.name()));
        }
        cell.add_child(&thumbnail);
        cell.add_child(&label);
        self.resize(&cell);
        cell
    }

    /// `resizeResourceCell`.
    fn resize(&self, cell: &UIElement) {
        let (is_list, width) = self.look.get();
        let width = width as f32;
        if let Some(thumbnail) = cell.children().first() {
            thumbnail.layout().width(width).height(width);
        }
        if !is_list {
            cell.layout().width(width);
        }
    }

    /// `setDisplayMode` and `setUiWidth`. Another width keeps the cells there are.
    pub fn set_look(&self, is_list: bool, width: i32) {
        let before = self.look.replace((is_list, width));
        if let Some(slider) = self.slider.widget::<RangeBar>() {
            slider.set_value(width as f32, false);
        }
        if before == (is_list, width) {
            return;
        }
        if before.0 == is_list {
            for entry in &*self.entries.borrow() {
                self.resize(&entry.element);
            }
            return;
        }
        let entries = self.entries.take();
        for entry in &entries {
            entry.element.remove_self();
        }
        self.show(entries.into_iter().map(|entry| entry.item));
    }

    /// Whether it is a list, and how large a cell is.
    pub fn look(&self) -> (bool, i32) {
        self.look.get()
    }

    /// `scrollToResource`.
    pub fn scroll_to(&self, key: &T::Key) {
        if let (Some(view), Some(cell)) = (self.view(), self.cell(key)) {
            view.scroll_to_when_laid_out(&cell);
        }
    }

    /// `ResourceBottomBar.setText` — as it is, for it is a path.
    pub fn set_info(&self, info: impl Into<String>) {
        if let Some(label) = self.info.widget::<TextElement>() {
            label.set_text(Text::literal(info));
        }
    }

    // ---- selecting ----

    /// The keys that are selected, the first selected first.
    pub fn selected(&self) -> Vec<T::Key> {
        self.selection.borrow().keys().to_vec()
    }

    /// The one that a click was last on.
    pub fn primary(&self) -> Option<T::Key> {
        self.selection.borrow().primary().cloned()
    }

    /// `isSelected`.
    pub fn is_selected(&self, key: &T::Key) -> bool {
        self.selection.borrow().contains(key)
    }

    /// `selectResource(null)`.
    pub fn select_none(&self) -> bool {
        self.select_all_of([])
    }

    /// `selectAll`, of those that can be seen.
    pub fn select_all(&self) -> bool {
        self.select_all_of(self.order())
    }

    /// `setSelectedResources`, of those that can be seen. False when they are selected already.
    pub fn select_all_of(&self, keys: impl IntoIterator<Item = T::Key>) -> bool {
        let shown: HashSet<_> = self.order().into_iter().collect();
        let keys = keys.into_iter().filter(|key| shown.contains(key));
        let is_new = self.selection.borrow_mut().set(keys);
        if is_new {
            self.on_selected();
        }
        is_new
    }

    fn on_selected(&self) {
        self.repaint();
        self.tell(GridEvent::Changed);
    }

    /// `applySelectionHighlight`, of all of them.
    fn repaint(&self) {
        let selected: HashSet<_> = self.selected().into_iter().collect();
        for entry in &*self.entries.borrow() {
            let (cell, is_selected) = (&entry.element, selected.contains(entry.item.key()));
            if cell.has_class(SELECTED_CLASS) == is_selected {
                continue;
            }
            if is_selected {
                cell.add_class(SELECTED_CLASS);
                cell.style().set_overlay(texture(SELECTED));
            } else {
                cell.remove_class(SELECTED_CLASS);
                cell.style().set_overlay(Texture::default());
            }
        }
    }

    /// Selects one, as a click does.
    fn pick(&self, key: T::Key) {
        let is_new = self.selection.borrow_mut().select(key.clone());
        if is_new {
            self.on_selected();
        }
        self.tell(GridEvent::Picked(key));
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        let key = self.key_at(&event.target);
        match (event.button, key) {
            (0, Some(key)) => self.on_press(key, event),
            (0, None) => self.start_marquee(event),
            (1, on) => {
                match &on {
                    Some(key) if !self.is_selected(key) => self.pick(key.clone()),
                    Some(_) => {}
                    None => {
                        self.select_none();
                    }
                }
                let at = event.position;
                self.tell(GridEvent::Menu { on, at });
            }
            _ => {}
        }
    }

    fn on_press(&self, key: T::Key, event: &UIEvent) {
        self.pressed.replace(Some(key.clone()));
        self.is_collapsing.set(false);
        let modifiers = event.modifiers;
        if modifiers.shift {
            let order = self.order();
            let mut selection = self.selection.borrow_mut();
            selection.extend_to(&key, &order, modifiers.ctrl);
            drop(selection);
            self.on_selected();
            self.tell(GridEvent::Picked(key));
        } else if modifiers.ctrl {
            let is_added = self.selection.borrow_mut().toggle(key.clone());
            self.on_selected();
            if is_added {
                self.tell(GridEvent::Picked(key));
            }
        } else if self.is_selected(&key) && self.selection.borrow().keys().len() > 1 {
            self.is_collapsing.set(true);
        } else {
            self.pick(key);
        }
    }

    fn on_mouse_up(&self, event: &mut UIEvent) {
        let pressed = self.pressed.take();
        let is_collapsing = self.is_collapsing.take() && event.button == 0;
        let key = self.key_at(&event.target).filter(|_| is_collapsing);
        if let Some(key) = key.filter(|key| pressed.as_ref() == Some(key)) {
            self.pick(key);
        }
    }

    /// The pointer left something. If that was the cell the button went down on, it takes it along.
    fn on_leave(&self, _: &mut UIEvent) {
        let pressed = self.pressed.borrow().clone();
        let cell = pressed.as_ref().and_then(|key| self.cell(key));
        let Some((key, cell)) = pressed.zip(cell) else {
            return;
        };
        if cell.is_self_or_child_hovered() {
            return;
        }
        self.pressed.take();
        self.is_collapsing.set(false);
        let dragged = if self.is_selected(&key) {
            self.selected()
        } else {
            vec![key]
        };
        let make = self.drag.borrow().clone();
        if let Some(drag) = make.and_then(|make| make(&dragged)) {
            cell.start_drag(drag);
        }
    }

    // ---- the marquee ----

    fn start_marquee(&self, event: &UIEvent) {
        let Some(port) = self.port() else {
            return;
        };
        let is_additive = event.modifiers.ctrl || event.modifiers.shift;
        let base = if is_additive {
            self.selected()
        } else {
            self.select_none();
            Vec::new()
        };
        let marquee = Marquee::new(event.position, base);
        self.marquee.replace(Some(marquee));
        self.marquee_box.layout().width(0.0).height(0.0);
        port.add_child(&self.marquee_box);
        port.start_drag(Drag::new(MarqueeDrag, Texture::default()));
    }

    fn on_marquee_moved(&self, event: &mut UIEvent) {
        let drag = event.drag.as_ref().and_then(Drag::object::<MarqueeDrag>);
        let (Some(port), Some(_)) = (self.port(), drag) else {
            return;
        };
        let window = port.content_position();
        let window = (window, window + port.content_size());
        let cells: Vec<_> = {
            let entries = self.entries.borrow();
            let shown = entries.iter().filter(|entry| entry.is_shown);
            let cells = shown.map(|entry| {
                let start = entry.element.position();
                let span = (start, start + entry.element.size());
                (entry.item.key().clone(), span)
            });
            cells.collect()
        };
        let mut marquee = self.marquee.borrow_mut();
        let Some(marquee) = marquee.as_mut() else {
            return;
        };
        let (start, end) = marquee.span(event.position);
        let selected = marquee.select(event.position, window, cells);
        let at = port.to_local(start) - port.position();
        let size = port.to_local_distance(end - start);
        let layout = self.marquee_box.layout();
        layout.left(at.x).top(at.y).width(size.x).height(size.y);
        if let Some(selected) = selected {
            self.select_all_of(selected);
        }
    }

    fn stop_marquee(&self) {
        self.marquee.take();
        self.marquee_box.remove_self();
    }

    // ---- keys ----

    fn on_key_down(&self, event: &mut UIEvent) {
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        match (event.key_code, &selected[..]) {
            (keys::ESCAPE, _) => {
                self.select_none();
            }
            (keys::DELETE, _) => self.tell(GridEvent::Delete),
            (F2, [key]) => self.tell(GridEvent::Rename(key.clone())),
            _ => return,
        }
        event.stop_propagation();
    }

    fn on_command(&self, event: &mut UIEvent) {
        if event.command.as_deref() == Some("select-all") {
            event.stop_propagation();
            if event.kind == EventKind::ExecuteCommand {
                self.select_all();
            }
        }
    }

    // ---- renaming ----

    /// `startInlineRename` — puts a field over the name of a cell, and calls `done` with what is in it once
    /// it is left or enter is pressed. Escape calls it off, and so does the cell going away. False when there
    /// is no such cell to be seen.
    ///
    /// The field is in the root and not in the cell, for a small cell has no room for one.
    pub fn rename(
        &self,
        key: &T::Key,
        initial: &str,
        can_type: impl Fn(char) -> bool + 'static,
        done: impl Fn(&str) + 'static,
    ) -> bool {
        self.stop_renaming(false);
        let label = self.cell(key).and_then(|cell| cell.children().pop());
        let (Some(own), Some(label)) = (self.own.get(), label) else {
            return false;
        };
        let Some(ui) = own.ui() else {
            return false;
        };
        let root = ui.root();
        let field = self.kit.element(TextField::new(&self.kit));
        field.add_class(RENAME_CLASS);
        let size = Vec2::new(
            label.size().x.max(MIN_RENAME_WIDTH).min(root.size().x),
            label.size().y.clamp(14.0, 16.0),
        );
        let (is_list, _) = self.look.get();
        let side = if is_list { Vec2::Y } else { Vec2::ONE };
        let at = label.position() + (label.size() - size) / 2.0 * side;
        let at = root.to_local(at) - root.position();
        let at = at.min(root.size() - size).max(Vec2::ZERO);
        let layout = field.layout();
        layout.position_type(Position::Absolute);
        layout.left(at.x).top(at.y).width(size.x).height(size.y);
        field.style().set_z_index(1);
        self.renaming.replace(Some(Renaming {
            key: key.clone(),
            field: field.clone(),
            done: Rc::new(done),
        }));
        root.add_child(&field);
        field.on(
            EventKind::Blur,
            method(&own, |grid: &Self, _| grid.stop_renaming(true)),
        );
        field.on_capture(
            EventKind::KeyDown,
            method(&own, |grid: &Self, event| {
                let is_committed = match event.key_code {
                    keys::ENTER | keys::KEYPAD_ENTER => true,
                    keys::ESCAPE => false,
                    _ => return,
                };
                event.stop_immediate_propagation();
                grid.stop_renaming(is_committed);
            }),
        );
        field.focus();
        if let Some(field) = field.widget::<TextField>() {
            field.set_char_validator(can_type);
            field.set_value(initial.to_owned(), false);
            field.select(0, initial.chars().count());
        }
        true
    }

    fn stop_renaming(&self, is_committed: bool) {
        let Some(renaming) = self.renaming.take() else {
            return;
        };
        let field = &renaming.field;
        let text = field.widget::<TextField>().map(TextField::raw_text);
        let was_focused = field.is_focused();
        field.remove_self();
        // Back to the grid, so that its keys work without a click.
        if let Some(port) = self.port().filter(|_| was_focused) {
            port.focus();
        }
        if let Some(text) = text.filter(|_| is_committed) {
            (renaming.done)(text.trim());
        }
    }
}

impl<T: GridItem> Widget for Grid<T> {
    fn element_name(&self) -> &str {
        "resource-grid"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().width(FULL).flex(Some(1.0));
        element.add_child(&self.scroller);
        element.add_child(&self.bar);
        if let Some(view) = self.view() {
            let layout = view.container.layout();
            layout.width(FULL).flex_direction(FlexDirection::Row);
            layout.flex_wrap(FlexWrap::Wrap);
            let port = &view.port;
            port.set_focusable(true);
            port.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
            port.on(EventKind::MouseUp, method(element, Self::on_mouse_up));
            port.on_capture(EventKind::MouseLeave, method(element, Self::on_leave));
            port.on(
                EventKind::DoubleClick,
                method(element, |grid: &Self, event| {
                    let is_plain = !event.modifiers.ctrl && !event.modifiers.shift;
                    let key = grid.key_at(&event.target);
                    if let Some(key) = key.filter(|_| is_plain && event.button == 0) {
                        grid.tell(GridEvent::Opened(key));
                    }
                }),
            );
            port.on(
                EventKind::DragSourceUpdate,
                method(element, Self::on_marquee_moved),
            );
            port.on(
                EventKind::DragEnd,
                method(element, |grid: &Self, _| grid.stop_marquee()),
            );
            port.on(EventKind::KeyDown, method(element, Self::on_key_down));
            for kind in [EventKind::ValidateCommand, EventKind::ExecuteCommand] {
                port.on(kind, method(element, Self::on_command));
            }
        }
        element.on(
            EventKind::Removed,
            method(element, |grid: &Self, _| {
                grid.stop_marquee();
                grid.stop_renaming(false);
                grid.pressed.take();
            }),
        );
        let resized = weakly(element, |grid: &Self, is_done| {
            let bar = grid.slider.widget::<RangeBar>();
            let Some(bar) = bar else {
                return;
            };
            let (is_list, _) = grid.look.get();
            grid.set_look(is_list, bar.value().round() as i32);
            grid.tell(GridEvent::Resized { is_done });
        });
        let turned = Rc::new(resized);
        if let Some(bar) = self.slider.widget::<RangeBar>() {
            let (least, most) = CELL_WIDTHS;
            bar.set_range(least as f32, most as f32);
            bar.set_value(self.look.get().1 as f32, false);
            let (own, resized) = (self.slider.downgrade(), Rc::clone(&turned));
            bar.on_change(move |_| {
                let own = own.upgrade();
                let bar = own.as_ref().and_then(UIElement::widget::<RangeBar>);
                // The wheel has no end to wait for.
                resized(!bar.is_some_and(RangeBar::is_dragging));
            });
            bar.handle.on(EventKind::DragEnd, move |_| turned(true));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, CTRL, NONE, SHIFT, click, drag, of};
    use crate::gui::ui::widget::{Modifiers, ModularUI, Plain};

    #[test]
    fn clicks_select_one_several_or_a_range() {
        let order = [0, 1, 2, 3, 4, 5];
        let mut selection = Selection::default();
        assert!(selection.select(2) && !selection.select(2));
        assert!(selection.toggle(4) && !selection.toggle(2));
        assert_eq!(
            (selection.keys(), selection.primary()),
            (&[4][..], Some(&4))
        );
        // From where the last click was, and not from the end of the last range.
        assert!(selection.extend_to(&2, &order, false));
        assert_eq!(selection.keys(), [3, 4, 2]);
        assert!(selection.extend_to(&5, &order, false));
        assert_eq!(selection.keys(), [4, 5]);
        selection.select(0);
        assert!(selection.extend_to(&1, &order, false) && selection.toggle(5));
        assert!(selection.extend_to(&3, &order, true));
        assert_eq!(selection.keys(), [0, 1, 5, 4, 3]);
        assert!(!selection.extend_to(&9, &order, false), "there is no such");
        assert_eq!(selection.primary(), Some(&3));
        assert!(selection.set([]) && !selection.set([]));
        assert_eq!(selection, Selection::default());
        // Without anything to begin at it is only that one.
        selection.extend_to(&3, &order, false);
        assert_eq!(selection.keys(), [3]);
    }

    /// Three by three cells of 10, with 10 between them, of which the last row is out of the window.
    fn cells() -> Vec<(i32, Span)> {
        let cell = |index: i32| {
            let start = Vec2::new((index % 3) as f32, (index / 3) as f32) * 20.0;
            (index, (start, start + 10.0))
        };
        (0..9).map(cell).collect()
    }

    const WINDOW: Span = (Vec2::ZERO, Vec2::new(60.0, 35.0));

    #[test]
    fn a_marquee_selects_what_it_touches() {
        let hits = |from: (f32, f32), to: (f32, f32)| {
            let mut marquee = Marquee::new(from.into(), Vec::new());
            marquee.select(to.into(), WINDOW, cells())
        };
        assert_eq!(hits((15.0, 15.0), (16.0, 16.0)), None, "that is a click");
        assert_eq!(
            hits((12.0, 12.0), (18.0, 18.0)),
            Some(vec![]),
            "between them"
        );
        assert_eq!(hits((15.0, 15.0), (25.0, 25.0)), Some(vec![4]));
        assert_eq!(
            hits((25.0, 25.0), (5.0, 5.0)),
            Some(vec![0, 1, 3, 4]),
            "either way"
        );
        assert_eq!(hits((15.0, 5.0), (15.0, 9.0)), Some(vec![]));
        assert_eq!(
            hits((10.0, 5.0), (10.0, 9.0)),
            Some(vec![0]),
            "an edge is enough"
        );
        // What is out of sight is not selected, however far it is drawn.
        assert_eq!(hits((15.0, 30.0), (900.0, 900.0)), Some(vec![4, 5]));
        assert_eq!(hits((15.0, 36.0), (900.0, 900.0)), Some(vec![]));
        assert_eq!(hits((-5.0, -5.0), (-1.0, -1.0)), Some(vec![]));
    }

    #[test]
    fn a_marquee_adds_to_what_there_was_and_can_shrink_again() {
        let mut marquee = Marquee::new(Vec2::splat(15.0), vec![8, 4]);
        let mut to = |at: f32| marquee.select(Vec2::splat(at), WINDOW, cells());
        assert_eq!(to(15.5), None);
        assert_eq!(to(45.0), Some(vec![8, 4, 5]));
        assert_eq!(to(15.5), Some(vec![8, 4]), "it is one now, however small");
        assert_eq!(marquee.span(Vec2::new(5.0, 25.0)).0, Vec2::new(5.0, 15.0));
        let empty: [(i32, Span); 0] = [];
        let mut marquee = Marquee::new(Vec2::ZERO, Vec::new());
        assert_eq!(
            marquee.select(Vec2::splat(9.0), WINDOW, empty),
            Some(vec![])
        );
    }

    #[derive(Clone, Debug, PartialEq)]
    struct Thing(String, u32);

    impl GridItem for Thing {
        type Key = String;

        fn key(&self) -> &String {
            &self.0
        }

        fn name(&self) -> &str {
            &self.0
        }
    }

    type Log = Rc<RefCell<Vec<GridEvent<String>>>>;

    /// A grid of a, b, c and so on, each 20 wide, on a screen of 200 by 100.
    fn grid(bench: &Bench, names: &str) -> (UIElement, ModularUI, Log) {
        let kit = bench.tools.clone();
        let grid = Grid::new(&bench.tools, move |_: &Thing| {
            CellLook::new(kit.element(Plain))
        });
        let element = bench.tools.element(grid);
        let own = of::<Grid<Thing>>(&element);
        own.set_look(false, 20);
        own.show(things(names));
        let log = Log::default();
        let heard = Rc::clone(&log);
        own.on_event(move |event| heard.borrow_mut().push(event));
        own.set_drag(|keys| Some(Drag::new(keys.join(""), Texture::default())));
        let ui = bench.show(&element);
        ui.settle();
        (element, ui, log)
    }

    fn things(names: &str) -> Vec<Thing> {
        let names = names.chars();
        names.map(|name| Thing(name.to_string(), 0)).collect()
    }

    fn middle(grid: &Grid<Thing>, name: &str) -> (f32, f32) {
        let cell = grid.cell(&name.to_owned()).unwrap();
        (cell.position() + cell.size() / 2.0).into()
    }

    fn click_with(ui: &ModularUI, grid: &Grid<Thing>, name: &str, modifiers: Modifiers) {
        ui.set_modifiers(modifiers);
        let (x, y) = middle(grid, name);
        click(ui, x, y);
        ui.set_modifiers(NONE);
    }

    fn picked(name: &str) -> GridEvent<String> {
        GridEvent::Picked(name.to_owned())
    }

    #[test]
    fn cells_are_clicked() {
        let bench = Bench::new();
        let (element, ui, log) = grid(&bench, "abcd");
        let own = of::<Grid<Thing>>(&element);
        assert!(middle(own, "a").0 < middle(own, "b").0);
        click_with(&ui, own, "b", NONE);
        assert_eq!(log.take(), [GridEvent::Changed, picked("b")]);
        click_with(&ui, own, "d", SHIFT);
        assert_eq!(own.selected().concat(), "bcd");
        assert!(own.cell(&"c".to_owned()).unwrap().has_class(SELECTED_CLASS));
        click_with(&ui, own, "c", CTRL);
        assert_eq!(own.selected().concat(), "bd");
        log.take();
        // One of several is alone once the button comes up.
        ui.mouse_pressed(middle(own, "b").into(), 0);
        assert_eq!(own.selected().concat(), "bd");
        ui.mouse_released(middle(own, "b").into(), 0, Instant::now());
        assert_eq!(own.selected().concat(), "b");
        assert_eq!(log.take(), [GridEvent::Changed, picked("b")]);

        // The second click so soon after opens it.
        ui.mouse_pressed(middle(own, "b").into(), 0);
        ui.mouse_released(middle(own, "b").into(), 0, Instant::now());
        assert_eq!(log.take(), [picked("b"), GridEvent::Opened("b".to_owned())]);

        // The right button selects what it is on, and nothing where there is nothing.
        let at = Vec2::from(middle(own, "a"));
        ui.mouse_pressed(at, 1);
        let on = Some("a".to_owned());
        let menu = GridEvent::Menu { on, at };
        assert_eq!(log.take(), [GridEvent::Changed, picked("a"), menu]);
        let at = Vec2::new(150.0, 70.0);
        ui.mouse_pressed(at, 1);
        let menu = GridEvent::Menu { on: None, at };
        assert_eq!(log.take(), [GridEvent::Changed, menu]);
    }

    #[test]
    fn a_rectangle_is_drawn_over_cells() {
        let bench = Bench::new();
        let (element, ui, log) = grid(&bench, "abcd");
        let own = of::<Grid<Thing>>(&element);
        let (_, row) = middle(own, "a");
        let right = Vec2::new(150.0, row);
        ui.mouse_pressed(right, 0);
        ui.mouse_moved(middle(own, "c").into());
        ui.settle();
        assert_eq!(own.selected().concat(), "cd");
        let boxes = ui.select(&format!(".{MARQUEE_CLASS}"));
        assert_eq!(boxes.len(), 1);
        let (start, end) = (boxes[0].position(), boxes[0].position() + boxes[0].size());
        assert!((start - Vec2::from(middle(own, "c"))).abs().max_element() < 0.01);
        assert!((end - right).abs().max_element() < 0.01, "{end}");
        ui.mouse_moved(middle(own, "d").into());
        assert_eq!(own.selected().concat(), "d");
        ui.mouse_released(middle(own, "d").into(), 0, Instant::now());
        assert!(ui.select(&format!(".{MARQUEE_CLASS}")).is_empty());
        assert_eq!(
            own.selected().concat(),
            "d",
            "the button coming up is no click"
        );
        assert!(log.take().iter().all(|event| *event == GridEvent::Changed));

        // With ctrl it adds to them, and one that touches none selects none.
        ui.set_modifiers(CTRL);
        drag(
            &ui,
            (150.0, row + 20.0),
            (middle(own, "a").0 + 14.0, row + 20.0),
        );
        assert_eq!(own.selected().concat(), "d");
        ui.mouse_pressed(Vec2::new(5.5, 70.0), 0);
        ui.mouse_moved(middle(own, "a").into());
        ui.mouse_released(middle(own, "a").into(), 0, Instant::now());
        assert_eq!(own.selected().concat(), "da");
        ui.set_modifiers(NONE);
        drag(&ui, (150.0, 60.0), (160.0, 70.0));
        assert_eq!(own.selected(), Vec::<String>::new());
    }

    #[test]
    fn a_cell_is_dragged_with_all_that_are_selected() {
        let bench = Bench::new();
        let (element, ui, _) = grid(&bench, "abcd");
        let own = of::<Grid<Thing>>(&element);
        let dragged = |ui: &ModularUI| {
            let drag = ui.drag()?;
            drag.object::<String>().cloned()
        };
        click_with(&ui, own, "a", NONE);
        click_with(&ui, own, "b", CTRL);
        ui.mouse_pressed(middle(own, "a").into(), 0);
        let (x, y) = middle(own, "a");
        ui.mouse_moved(Vec2::new(x, y + 12.0));
        assert_eq!(dragged(&ui), None, "still on the cell");
        ui.mouse_moved(middle(own, "d").into());
        assert_eq!(dragged(&ui).as_deref(), Some("ab"));
        ui.mouse_released(middle(own, "d").into(), 0, Instant::now());
        assert_eq!(own.selected().concat(), "ab");
        ui.mouse_moved(middle(own, "c").into());
        ui.mouse_pressed(middle(own, "c").into(), 0);
        ui.mouse_moved(middle(own, "d").into());
        assert_eq!(dragged(&ui).as_deref(), Some("c"));
        ui.mouse_released(middle(own, "d").into(), 0, Instant::now());
        // Without the button nothing is dragged.
        ui.mouse_moved(middle(own, "a").into());
        ui.mouse_moved(middle(own, "d").into());
        assert_eq!(dragged(&ui), None);
    }

    #[test]
    fn keys_are_for_what_is_selected() {
        let bench = Bench::new();
        let (element, ui, log) = grid(&bench, "abc");
        let own = of::<Grid<Thing>>(&element);
        click_with(&ui, own, "b", NONE);
        log.take();
        ui.key_pressed(F2, 0, NONE);
        ui.key_pressed(keys::DELETE, 0, NONE);
        assert_eq!(
            log.take(),
            [GridEvent::Rename("b".to_owned()), GridEvent::Delete]
        );
        ui.key_pressed(i32::from(b'A'), 0, CTRL);
        assert_eq!(own.selected().concat(), "abc");
        log.take();
        ui.key_pressed(F2, 0, NONE);
        assert_eq!(log.take(), [], "one at a time");
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!(
            (own.selected().len(), log.take()),
            (0, vec![GridEvent::Changed])
        );
        ui.key_pressed(keys::DELETE, 0, NONE);
        assert_eq!(log.take(), []);
    }

    #[test]
    fn cells_stay_while_their_items_do() {
        let bench = Bench::new();
        let (element, ui, _) = grid(&bench, "abcd");
        let own = of::<Grid<Thing>>(&element);
        let cell = |name: &str| own.cell(&name.to_owned());
        click_with(&ui, own, "b", NONE);
        click_with(&ui, own, "c", CTRL);
        let (a, b, c) = (cell("a"), cell("b"), cell("c"));
        let mut items = things("cbae");
        items[1].1 = 7;
        own.show(items);
        assert_eq!(own.order().concat(), "cbae");
        assert_eq!((cell("a"), cell("c")), (a, c));
        assert_ne!(cell("b"), b);
        assert!(
            cell("b").unwrap().has_class(SELECTED_CLASS),
            "though it is another"
        );
        let view = of::<ScrollerView>(&own.scroller);
        assert_eq!(view.container.children().len(), 4);
        own.show(things("ae"));
        assert_eq!((own.selected().len(), own.primary()), (0, None));
        own.show([]);
        assert!(own.order().is_empty() && view.container.children().is_empty());
        assert!(!own.select_all());
    }

    #[test]
    fn what_is_hidden_is_not_selected() {
        let bench = Bench::new();
        let (element, ui, _) = grid(&bench, "abcd");
        let own = of::<Grid<Thing>>(&element);
        own.select_all();
        let b = own.cell(&"b".to_owned());
        own.set_filter(|thing| thing.0 != "b");
        ui.settle();
        assert_eq!(
            (own.order().concat(), own.selected().concat()),
            ("acd".into(), "acd".into())
        );
        assert!(!own.select_all_of(["b".to_owned(), "a".into(), "c".into(), "d".into()]));
        own.show(things("bcf"));
        assert_eq!(own.order().concat(), "cf", "it holds for new ones");
        own.set_filter(|_| true);
        assert_eq!(
            (own.order().concat(), own.cell(&"b".to_owned())),
            ("bcf".into(), b)
        );
        own.set_filter(|_| false);
        assert!(own.order().is_empty() && own.selected().is_empty());
    }

    #[test]
    fn a_name_is_changed_in_its_place() {
        let bench = Bench::new();
        let (element, ui, _) = grid(&bench, "abc");
        let own = of::<Grid<Thing>>(&element);
        let named: Rc<RefCell<Vec<String>>> = Rc::default();
        let start = |name: &str| {
            let named = Rc::clone(&named);
            let done = move |name: &str| named.borrow_mut().push(name.to_owned());
            own.rename(&name.to_owned(), name, |c| c != '/', done)
        };
        let fields = || ui.select(&format!(".{RENAME_CLASS}"));
        let type_in = |text: &str| {
            for c in text.chars() {
                ui.char_typed(c);
            }
        };
        assert!(start("b"));
        ui.settle();
        let field = fields().remove(0);
        assert!(field.is_focused() && field.size().x >= MIN_RENAME_WIDTH);
        assert!(field.position().x >= 0.0);
        type_in(" x/y ");
        ui.key_pressed(keys::ENTER, 0, NONE);
        assert_eq!((named.take(), fields().len()), (vec!["xy".to_owned()], 0));
        assert!(
            own.port().unwrap().is_focused(),
            "the keys are the grid's again"
        );

        assert!(start("a"));
        type_in("z");
        ui.key_pressed(keys::ESCAPE, 0, NONE);
        assert_eq!((named.take().len(), fields().len()), (0, 0));
        assert!(start("a"));
        type_in("w");
        ui.settle();
        click(&ui, 150.0, 70.0);
        assert_eq!((named.take(), fields().len()), (vec!["w".to_owned()], 0));
        // The cell goes, and the field with it.
        assert!(start("c") && !start("nobody") && start("c"));
        own.show(things("ab"));
        assert_eq!((named.take().len(), fields().len()), (0, 0));
        assert!(start("a"));
        element.remove_self();
        assert_eq!((named.take().len(), fields().len()), (0, 0));
        assert!(!start("a"), "it is nowhere to be seen");
    }

    #[test]
    fn the_slider_makes_cells_larger_and_a_list_has_them_below_each_other() {
        let bench = Bench::new();
        let (element, ui, log) = grid(&bench, "abc");
        let own = of::<Grid<Thing>>(&element);
        let cell = own.cell(&"a".to_owned()).unwrap();
        let slider = of::<RangeBar>(&own.slider);
        assert_eq!((slider.value(), slider.ends()), (20.0, (10.0, 100.0)));
        slider.set_value(33.4, true);
        ui.settle();
        assert_eq!(log.take(), [GridEvent::Resized { is_done: true }]);
        assert_eq!((own.look(), cell.size().x), ((false, 33), 33.0));
        let handle = slider.handle.position() + slider.handle.size() / 2.0;
        ui.mouse_moved(handle);
        ui.mouse_pressed(handle, 0);
        ui.mouse_moved(handle + Vec2::new(12.0, 0.0));
        assert_eq!(
            log.take().last(),
            Some(&GridEvent::Resized { is_done: false })
        );
        ui.mouse_released(handle + Vec2::new(12.0, 0.0), 0, Instant::now());
        assert_eq!(
            log.take().last(),
            Some(&GridEvent::Resized { is_done: true })
        );
        assert!(own.look().1 > 33);

        own.select_all();
        own.set_look(true, 15);
        ui.settle();
        assert_ne!(own.cell(&"a".to_owned()), Some(cell));
        let (a, b) = (middle(own, "a"), middle(own, "b"));
        assert_eq!((a.0, own.selected().len()), (b.0, 3));
        assert!(b.1 >= a.1 + 15.0);
    }

    #[test]
    fn a_cell_far_down_is_scrolled_to() {
        let bench = Bench::new();
        let (element, ui, _) = grid(&bench, "abcdefghijklmnopqrstuvwxyz");
        let own = of::<Grid<Thing>>(&element);
        let port = own.port().unwrap();
        let is_seen = |name: &str| {
            let cell = own.cell(&name.to_owned()).unwrap();
            let (start, size) = (port.content_position(), port.content_size());
            let (at, end) = (cell.position(), cell.position() + cell.size());
            at.y >= start.y - 0.01 && end.y <= start.y + size.y + 0.01
        };
        assert!(is_seen("a") && !is_seen("z"));
        own.scroll_to(&"z".to_owned());
        ui.settle();
        assert!(!is_seen("a") && is_seen("z"));
        // The marquee does not reach what was scrolled away.
        drag(&ui, (6.0, port.content_position().y + 0.5), (199.0, 99.0));
        assert!(
            own.selected()
                .iter()
                .all(|name| is_seen(name) || name.as_str() > "f")
        );
        assert!(!own.is_selected(&"a".to_owned()));
        own.set_info("file(100%)");
        let info = of::<TextElement>(&own.info).value();
        assert_eq!(info, Text::literal("file(100%)"));
    }
}
