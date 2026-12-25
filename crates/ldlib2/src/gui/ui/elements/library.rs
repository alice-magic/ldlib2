//! `ItemLibraryPanel` and `ILibraryItem` — a window to pick one thing from: trees of them, a field that
//! searches those, and beside it a description of what is selected.
//!
//! In Java it is there to be subclassed, with nine methods to override. Those are [`LibraryHooks`], given
//! to it when it is made. A closure that makes a new item is one that changes nothing.
//!
//! # Searching
//!
//! Is done at once, for every letter, as in Java. [`SearchEngine`](crate::utils::search::SearchEngine)
//! would do it on another thread, for which the items would have to go there, and they hold textures,
//! elements and nodes that cannot. What there is to do is to look into three short texts of each.
//!
//! What is found is a [`TreeList`] like the others, whose root is not shown.
//!
//! # Deviations
//!
//! - There is no `host`. [`ItemLibraryPanel::show`] is told which UI to open in.
//! - Only trees that are displayed are searched, and gone through with the arrow keys. `ItemLibrary`
//!   overrides two methods for just that.
//! - A row that is selected with the arrow keys is scrolled to.
//! - Opening it while it is open tells whoever opened it before that nothing was picked.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use taffy::{AlignItems, Display, FlexDirection, Position};

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, StyleValue, Texture, Transform2D};
use super::super::util::{ITreeNode, ResizeHandle, TreeBuilder, TreeNode, WindowDragHelper};
use super::super::widget::{Drag, EventKind, ModularUI, UIElement, UIEvent, Widget};
use super::controls::Button;
use super::edit::keys;
use super::keywords::{ScrollerMode, TextWrap, Vertical};
use super::scroll::ScrollerView;
use super::skin::{self, icon, texture};
use super::text::{Text, TextElement};
use super::text_field::TextField;
use super::tree_list::{TreeList, TreeOptions};
use super::{Bindable, Own, Plain, ReadStyle, Toolkit, method};
use crate::utils::color::ColorUtils;

const FULL: Length = Length::Percent(100.0);
/// The smallest the corner can make it.
const MIN_SIZE: Vec2 = Vec2::new(50.0, 70.0);
/// `DESCRIPTION_RESIZE_BORDER` — how near its outer edge the description can be grabbed.
const DESCRIPTION_BORDER: f32 = 3.0;
/// `descriptionMinWidth`.
const MIN_DESCRIPTION: f32 = 60.0;
/// `descriptionZoomStep` and `descriptionZoomMax`.
const ZOOM_STEP: f32 = 0.25;
const MAX_ZOOM: f32 = 2.0;

/// `ILibraryItem` — something to pick. Two are equal when they are the same one.
pub trait ILibraryItem: Clone + PartialEq + 'static {
    /// `getIcon`.
    fn icon(&self) -> Texture;

    /// `getDisplayName`. The search looks at it, and at its translation.
    fn display_name(&self) -> Text;

    /// `getSearchableName` — a plain name for the search to look at as well.
    fn searchable_name(&self) -> String;
}

/// `TreeNode<T, Void>` — an entry, or a folder of them, which has an item too.
pub type LibraryNode<T> = TreeNode<T, ()>;

/// The methods of `ItemLibraryPanel` that a subclass overrides.
pub trait LibraryHooks<T: ILibraryItem> {
    /// `groupItemFactory` — an item for what is found to be in. It is not shown.
    fn group(&self) -> T;

    /// `isDecidable` — whether a row can be clicked on and picked. Those with nothing in them can: a folder
    /// is a way through the list, and not an answer.
    fn is_decidable(&self, node: &LibraryNode<T>) -> bool {
        node.is_leaf()
    }

    /// `isEntryItem` — whether the search should offer it.
    fn is_entry(&self, _item: &T) -> bool {
        true
    }

    /// `isClickToExpand` — whether a click unfolds a row, or only selects it.
    fn expands_on_click(&self, _node: &LibraryNode<T>) -> bool {
        true
    }

    /// `onRowBuilt` — a row is made. For children that are only needed once it is shown.
    fn on_row(&self, _node: &LibraryNode<T>, _row: &UIElement) {}

    /// `createDescriptionUI` — what to show beside an entry while it is selected.
    fn describe(&self, _item: &T) -> Option<UIElement> {
        None
    }

    /// `decidedItem` — what picking an entry gives, where it stands for another.
    fn decided(&self, item: &T) -> T {
        item.clone()
    }

    /// `prepareSelectedItemData` — an entry is selected.
    fn on_select(&self, _item: &T) {}

    /// `clearSelectedItemData` — it is not any more.
    fn on_deselect(&self, _item: &T) {}

    /// `onHide`.
    fn on_hide(&self) {}
}

impl<T: ILibraryItem, F: Fn() -> T> LibraryHooks<T> for F {
    fn group(&self) -> T {
        self()
    }
}

/// `DragResize`.
struct PopupResize(Vec2);

/// `DragDescriptionResize`. The side stays the same while it is dragged.
struct DescriptionResize {
    width: f32,
    is_right: bool,
}

/// What is told once something was picked, or nothing was.
type Finished<T> = Box<dyn FnOnce(Option<T>)>;

/// How large a panel is, and what it says about things. Java has one panel for as long as its host lives.
/// Whoever makes a new one each time keeps this, for the next to open [as the last was
/// left](ItemLibraryPanel::with_look).
#[derive(Debug)]
pub struct LibraryLook {
    size: Cell<Vec2>,
    description_width: Cell<f32>,
    zoom: Cell<f32>,
}

impl Default for LibraryLook {
    fn default() -> Self {
        Self {
            size: Cell::new(Vec2::new(150.0, 200.0)),
            description_width: Cell::new(150.0),
            zoom: Cell::new(1.0),
        }
    }
}

/// `ItemLibraryPanel`. In no UI until it is [shown](Self::show), and then in the root of one. Whoever opens
/// it holds it.
pub struct ItemLibraryPanel<T: ILibraryItem> {
    kit: Toolkit,
    own: Own,
    hooks: Rc<dyn LibraryHooks<T>>,
    /// `headBar`, by which it is moved.
    pub head: UIElement,
    /// `title`, a [`TextElement`].
    pub title: UIElement,
    /// `searchField`, a [`TextField`].
    pub field: UIElement,
    /// `resultContainer`, a [`ScrollerView`].
    pub results: UIElement,
    /// `treeContainer` — where the trees are.
    pub trees: UIElement,
    /// `searchTree` — what was found, a [`TreeList`].
    pub found: UIElement,
    /// `recommendationTree` — one above the others, for whatever should come first.
    pub recommended: UIElement,
    contents: RefCell<Vec<UIElement>>,
    /// `tailLabel`, a [`TextElement`].
    pub tail: UIElement,
    /// `resizeButton`.
    pub corner: UIElement,
    /// `descriptionPanel`, whose outer edge drags its width.
    pub description: UIElement,
    /// `descriptionZoomBar`, at its outer edge.
    pub zoom_bar: UIElement,
    zoom_in: UIElement,
    zoom_out: UIElement,
    /// `descriptionZoomFrame` and `descriptionZoomContent`: the second is drawn larger than it is laid out,
    /// and the first as high as that is drawn.
    zoom_frame: UIElement,
    zoomed: UIElement,
    look: Rc<LibraryLook>,
    is_on_right: Cell<bool>,
    /// `descriptionSidePinned`.
    is_pinned: Cell<bool>,
    /// `selectedTree` and `selectedNode`.
    selected: RefCell<Option<(UIElement, LibraryNode<T>)>>,
    finished: RefCell<Option<Finished<T>>>,
}

/// Shows or hides a part, over whatever a stylesheet says.
fn set_shown(element: &UIElement, is_shown: bool) {
    let display = if is_shown {
        Display::Flex
    } else {
        Display::None
    };
    element.layout().at(StyleOrigin::Important).display(display);
}

/// Whether it is shown, by its own style as of now.
fn is_shown(element: &UIElement) -> bool {
    element.read(P::DISPLAY) != Some(StyleValue::Keyword("none"))
}

impl<T: ILibraryItem> ItemLibraryPanel<T> {
    /// `new ItemLibraryPanel(host, groupItemFactory)`.
    pub fn new(kit: &Toolkit, hooks: impl LibraryHooks<T> + 'static) -> Self {
        let hooks: Rc<dyn LibraryHooks<T>> = Rc::new(hooks);
        let part = |name: &str| kit.part(&format!("__item-library_{name}__"));
        let label = |name: &str| {
            let label = kit.element(TextElement::label(kit));
            label.add_class(&format!("__item-library_{name}__"));
            label.layout().flex(Some(1.0));
            label.style().set(P::TEXT_WRAP, TextWrap::HoverRoll);
            label.style().set_overflow_visible(false);
            label
        };
        let field = kit.element(TextField::new(kit));
        field.add_class("__item-library_search-field__");
        let results = kit.element(ScrollerView::new(kit));
        results.add_class("__item-library_result-container__");
        results.layout().flex(Some(1.0));
        let zoom_button = |name: &str, text: &str, tooltip: &str| {
            let element = kit.element(Button::new(kit));
            element.add_class(&format!("__item-library_description-zoom-{name}__"));
            // As wide as it is high, whatever a stylesheet has it be.
            element.layout().height(12.0).aspect_ratio(Some(1.0));
            element.style().set_tooltips(vec![tooltip.to_owned()]);
            if let Some(button) = element.widget::<Button>() {
                button.set_text(Text::literal(text));
                button.text.style().set(P::TEXT_SHADOW, false);
            }
            element
        };
        let tree = |name: &str| {
            let tree = Self::make_tree(kit, &hooks);
            tree.add_class(&format!("__item-library_{name}__"));
            set_shown(&tree, false);
            tree
        };
        Self {
            head: part("head-bar"),
            title: label("title"),
            field,
            results,
            trees: part("tree-container"),
            found: tree("search-tree"),
            recommended: tree("recommend-tree"),
            contents: RefCell::default(),
            tail: label("tail-label"),
            corner: part("resize-button"),
            description: part("description-panel"),
            zoom_bar: part("description-zoom-bar"),
            zoom_in: zoom_button("in", "+", "ldlib.gui.item_library.description_zoom_in"),
            zoom_out: zoom_button("out", "-", "ldlib.gui.item_library.description_zoom_out"),
            zoom_frame: kit.element(Plain),
            zoomed: kit.element(Plain),
            look: Rc::default(),
            is_on_right: Cell::new(true),
            is_pinned: Cell::new(false),
            selected: RefCell::new(None),
            finished: RefCell::new(None),
            kit: kit.clone(),
            own: Own::default(),
            hooks,
        }
    }

    /// The same, as another with this `look` was left. What is changed about it is for the next one, too.
    pub fn with_look(self, look: &Rc<LibraryLook>) -> Self {
        Self {
            look: Rc::clone(look),
            ..self
        }
    }

    // ---- trees ----

    /// `initTreeList`, up to the listeners.
    fn make_tree(kit: &Toolkit, hooks: &Rc<dyn LibraryHooks<T>>) -> UIElement {
        let tools = kit.clone();
        let make = move |node: &LibraryNode<T>| {
            let item = node.key();
            tools.icon_row(Some(item.icon()), item.display_name())
        };
        let element = kit.element(TreeList::new(kit, make));
        if let Some(tree) = element.widget::<TreeList<LibraryNode<T>>>() {
            tree.set_options(TreeOptions {
                double_click_expands: false,
                right_click_expands: true,
                ..TreeOptions::default()
            });
            let own = Rc::clone(hooks);
            tree.on_row(move |node, row| own.on_row(node, row));
            let own = Rc::clone(hooks);
            tree.set_selectable(move |node| own.is_decidable(node));
            let own = Rc::clone(hooks);
            tree.set_click_expands(move |node| own.expands_on_click(node));
        }
        element
    }

    fn list(tree: &UIElement) -> Option<&TreeList<LibraryNode<T>>> {
        tree.widget()
    }

    /// The listeners of a tree.
    fn watch_tree(&self, own: &UIElement, element: &UIElement) {
        let Some(tree) = Self::list(element) else {
            return;
        };
        let (panel, of) = (own.downgrade(), element.downgrade());
        tree.on_select(move |nodes| {
            let (Some(panel), Some(of)) = (panel.upgrade(), of.upgrade()) else {
                return;
            };
            if let (Some(panel), Some(node)) = (panel.widget::<Self>(), nodes.first()) {
                panel.on_selected(&of, node);
            }
        });
        let panel = own.downgrade();
        tree.on_double_click(move |node| {
            let panel = panel.upgrade();
            let panel = panel.as_ref().and_then(UIElement::widget::<Self>);
            if let Some(panel) = panel.filter(|panel| panel.hooks.is_decidable(node)) {
                panel.decide(node.key());
            }
        });
    }

    /// `addContentTree` — another tree of entries, below the ones there are. It is a [`TreeList`] without a
    /// root yet. One that is not displayed is not searched either.
    pub fn add_tree(&self) -> UIElement {
        let tree = Self::make_tree(&self.kit, &self.hooks);
        self.trees.add_child(&tree);
        if let Some(own) = self.own.get() {
            self.watch_tree(&own, &tree);
        }
        self.contents.borrow_mut().push(tree.clone());
        tree
    }

    /// `getAllItems` — everything the search may find.
    pub fn items(&self) -> Vec<T> {
        let trees = self.contents.borrow().clone();
        let trees = trees.iter().filter(|tree| is_shown(tree));
        let roots = trees.filter_map(|tree| Self::list(tree)?.root());
        let nodes = roots.flat_map(|root| root.flatten().into_iter().skip(1));
        let entries = nodes.filter(|node| self.hooks.is_decidable(node));
        let items = entries.map(|node| node.key().clone());
        items.filter(|item| self.hooks.is_entry(item)).collect()
    }

    /// `setRecommendationRoot` — shows a tree above the others, unfolded, or none.
    pub fn recommend(&self, root: Option<LibraryNode<T>>) -> &Self {
        set_shown(&self.recommended, root.is_some());
        if let Some(tree) = Self::list(&self.recommended) {
            tree.set_root(root.clone());
            if let Some(root) = root {
                tree.set_expanded(&root, true);
                if let Some(view) = self.results.widget::<ScrollerView>() {
                    view.scroll_to_offset(Vec2::ZERO);
                }
            }
        }
        self
    }

    // ---- selecting ----

    /// `selectedItem`.
    pub fn selected(&self) -> Option<T> {
        let selected = self.selected.borrow();
        selected.as_ref().map(|(_, node)| node.key().clone())
    }

    /// `onSelectedChanged`.
    fn on_selected(&self, tree: &UIElement, node: &LibraryNode<T>) {
        let before = self.selected.replace(Some((tree.clone(), node.clone())));
        if let Some((other, before)) = before {
            if other != *tree
                && let Some(other) = Self::list(&other)
            {
                other.set_selected([], false);
            }
            self.hooks.on_deselect(before.key());
        }
        self.hooks.on_select(node.key());
        self.describe(Some(node.key()));
    }

    /// `clearKeyboardSelection`.
    fn deselect(&self) {
        let before = self.selected.take();
        if let Some((tree, node)) = before {
            if let Some(tree) = Self::list(&tree) {
                tree.set_selected([], false);
            }
            self.hooks.on_deselect(node.key());
        }
        self.describe(None);
    }

    /// `moveKeyboardSelection` — goes to the row before or after, whatever tree that is in.
    fn step(&self, is_down: bool) {
        let trees = if is_shown(&self.found) {
            vec![self.found.clone()]
        } else {
            let contents = self.contents.borrow();
            std::iter::once(&self.recommended)
                .chain(contents.iter())
                .cloned()
                .collect()
        };
        let mut rows = Vec::new();
        for tree in trees.iter().filter(|tree| is_shown(tree)) {
            let shown = Self::list(tree).map(TreeList::rows).unwrap_or_default();
            rows.extend(shown.into_iter().map(|(node, row)| (tree, node, row)));
        }
        let selected = self.selected.borrow().clone();
        let at = selected.and_then(|(tree, node)| {
            rows.iter()
                .position(|(own, other, _)| **own == tree && *other == node)
        });
        let next = match (at, is_down) {
            (None, true) => 0,
            (None, false) => rows.len().saturating_sub(1),
            (Some(at), true) => (at + 1).min(rows.len() - 1),
            (Some(at), false) => at.saturating_sub(1),
        };
        let Some((tree, node, row)) = rows.get(next) else {
            return;
        };
        if let Some(tree) = Self::list(tree) {
            tree.set_selected([node.clone()], true);
        }
        if let Some(view) = self.results.widget::<ScrollerView>() {
            view.scroll_to(row);
        }
    }

    // ---- searching ----

    /// `onSearchWordChanged` — shows what has `word` in one of its names, in place of the trees. With
    /// nothing in it, the trees.
    fn search(&self, word: &str) {
        self.deselect();
        let word = word.to_lowercase();
        let is_searching = !word.trim().is_empty();
        let root = is_searching.then(|| {
            let lang = self.kit.game.localization();
            let has_word = |text: &str| text.to_lowercase().contains(&word);
            let mut found = TreeBuilder::new(self.hooks.group());
            for item in self.items() {
                let name = item.display_name();
                let key: String = name.0.iter().map(|run| run.content.as_str()).collect();
                let read = name.resolve(&lang, "").into_iter();
                let read: String = read.map(|(text, _)| text).collect();
                if has_word(&item.searchable_name()) || has_word(&key) || has_word(&read) {
                    found.leaf(item, ());
                }
            }
            found.build()
        });
        if let Some(tree) = Self::list(&self.found) {
            tree.set_root(root);
        }
        set_shown(&self.found, is_searching);
        set_shown(&self.trees, !is_searching);
    }

    // ---- opening and closing ----

    /// `show` — opens it in `ui`, at a point of it. `finished` is given what the user picks, or `None` once
    /// it closes without. False when it cannot go there.
    pub fn show(
        &self,
        ui: &ModularUI,
        at: Vec2,
        finished: impl FnOnce(Option<T>) + 'static,
    ) -> bool {
        let before = self.finished.take();
        self.put_away();
        let root = ui.root();
        let own = self.own.get().filter(|own| root.add_child(own));
        if let Some(own) = &own {
            let at = root.to_local(at) - root.position();
            own.layout().left(at.x).top(at.y);
            self.finished.replace(Some(Box::new(finished)));
            self.field.focus();
        }
        // Only now, for it may be to open this again, and then that is what counts.
        if let Some(before) = before {
            before(None);
        }
        own.is_some()
    }

    /// `hide`. Nothing was picked, unless something was.
    pub fn hide(&self) {
        self.close(None);
    }

    /// `onNodeDecided`.
    fn decide(&self, item: &T) {
        self.close(Some(self.hooks.decided(item)));
    }

    fn close(&self, decided: Option<T>) {
        // What that does may be to open this again, so it is the last thing.
        let finished = self.finished.take();
        self.put_away();
        if let Some(finished) = finished {
            finished(decided);
        }
    }

    /// Takes it out of the UI, and forgets what was done in it.
    fn put_away(&self) {
        if let Some(own) = self.own.get()
            && own.remove_self()
        {
            if let Some(field) = self.field.widget::<TextField>() {
                field.set_value(String::new(), false);
            }
            self.search("");
            self.recommend(None);
            self.is_pinned.set(false);
            self.hooks.on_hide();
        }
    }

    /// `setPopupSize`.
    pub fn set_size(&self, size: Vec2) -> &Self {
        self.look.size.set(size);
        if let Some(own) = self.own.get() {
            let layout = own.layout().at(StyleOrigin::Important);
            layout.width(size.x).height(size.y);
        }
        self
    }

    // ---- the description ----

    /// `updateDescription` — shows what there is to say about an item, or takes the panel away.
    fn describe(&self, item: Option<&T>) {
        self.zoomed.clear_children();
        let description = item.and_then(|item| self.hooks.describe(item));
        set_shown(&self.description, description.is_some());
        set_shown(&self.zoom_bar, description.is_some());
        if let Some(description) = description {
            self.zoomed.add_child(&description);
            self.place_description();
        }
    }

    /// `updateDescriptionPanelBounds` — puts the panel to the right, or to the left where that has no room
    /// for it, and the buttons at its outer edge.
    fn place_description(&self) {
        let Some((own, ui)) = self
            .own
            .get()
            .and_then(|own| Some((own.clone(), own.ui()?)))
        else {
            return;
        };
        let (size, width) = (own.size(), self.look.description_width.get());
        let bar = self.zoom_bar.size().x;
        if !self.is_pinned.get() {
            let end = own.position().x + size.x + width + bar;
            self.is_on_right.set(end <= ui.screen().width as f32);
        }
        let (left, bar) = if self.is_on_right.get() {
            (size.x, size.x + width)
        } else {
            (-width, -width - bar)
        };
        let layout = self.description.layout().at(StyleOrigin::Important);
        layout.left(left).top(0.0).width(width).height(size.y);
        let layout = self.zoom_bar.layout().at(StyleOrigin::Important);
        layout.left(bar).top(0.0);
    }

    /// `setDescriptionWidth`.
    pub fn set_description_width(&self, width: f32) -> &Self {
        self.look.description_width.set(width);
        self.place_description();
        self
    }

    /// `getDescriptionZoom`.
    pub fn description_zoom(&self) -> f32 {
        self.look.zoom.get()
    }

    /// `setDescriptionZoom` — how much larger a description is drawn than it was made, up to twice. Its text
    /// wraps earlier for it. That stays for the next one.
    pub fn set_description_zoom(&self, zoom: f32) -> &Self {
        let zoom = zoom.clamp(1.0, MAX_ZOOM);
        self.look.zoom.set(zoom);
        let width = Length::Percent(100.0 / zoom);
        let important = StyleOrigin::Important;
        self.zoomed.layout().at(important).width(width);
        self.zoomed
            .style()
            .at(important)
            .set_transform(Transform2D {
                scale: Vec2::splat(zoom),
                pivot: Vec2::ZERO,
                ..Transform2D::IDENTITY
            });
        self.zoom_out.set_active(zoom > 1.0);
        self.zoom_in.set_active(zoom < MAX_ZOOM);
        self.fit_zoom_frame();
        self
    }

    /// `updateDescriptionZoomFrame`.
    fn fit_zoom_frame(&self) {
        let height = self.zoomed.size().y * self.look.zoom.get();
        let layout = self.zoom_frame.layout().at(StyleOrigin::Important);
        layout.min_height(height);
    }

    fn description_handle(&self) -> ResizeHandle {
        if self.is_on_right.get() {
            ResizeHandle::Right
        } else {
            ResizeHandle::Left
        }
    }

    /// `drawBackgroundAdditional` — the arrows to draw at the pointer while it is where the description could
    /// be made wider, and their size.
    pub fn resize_icon(&self) -> Option<(Texture, Vec2)> {
        let ui = self.own.get()?.ui()?;
        let is_there = is_shown(&self.description) && self.description.is_self_or_child_hovered();
        let handle = WindowDragHelper::detect_resize_handle(
            &self.description,
            ui.pointer(),
            DESCRIPTION_BORDER,
            &[self.description_handle()],
        );
        let handle = handle.filter(|_| is_there && !self.is_pinned.get());
        handle.map(ResizeHandle::icon)
    }

    fn on_edge_pressed(&self, event: &mut UIEvent) {
        let handle = WindowDragHelper::detect_resize_handle(
            &self.description,
            event.position,
            DESCRIPTION_BORDER,
            &[self.description_handle()],
        );
        let Some(handle) = handle.filter(|_| event.button == 0) else {
            return;
        };
        let (icon, size) = handle.icon();
        let drag = DescriptionResize {
            width: self.look.description_width.get(),
            is_right: self.is_on_right.get(),
        };
        event.current.start_drag(Drag::new(drag, icon).sized(size));
        self.is_pinned.set(true);
        event.stop_propagation();
    }

    fn on_edge_dragged(&self, event: &mut UIEvent) {
        let drag = event.drag.as_ref();
        let drag = drag.and_then(Drag::object::<DescriptionResize>);
        let own = self.own.get();
        let own = own.and_then(|own| Some((own.clone(), own.ui()?)));
        let (Some(drag), Some((own, ui))) = (drag, own) else {
            return;
        };
        let moved = event.position - event.drag_start;
        let moved = event.current.to_local_distance(moved).x;
        // Not off the screen, and neither the buttons.
        let (start, end) = (own.position().x, own.position().x + own.size().x);
        let (room, moved) = if drag.is_right {
            (ui.screen().width as f32 - end, moved)
        } else {
            (start, -moved)
        };
        let room = room - self.zoom_bar.size().x;
        let width = (drag.width + moved).min(room).max(MIN_DESCRIPTION);
        self.set_description_width(width);
    }

    // ---- events ----

    fn on_key_down(&self, event: &mut UIEvent) {
        let selected = self.selected.borrow().clone();
        let is_done = match event.key_code {
            keys::UP | keys::DOWN => {
                self.step(event.key_code == keys::DOWN);
                true
            }
            keys::LEFT | keys::RIGHT => selected.is_some_and(|(tree, node)| {
                if let Some(tree) = Self::list(&tree) {
                    tree.set_expanded(&node, event.key_code == keys::RIGHT);
                }
                !node.is_leaf()
            }),
            keys::ENTER | keys::KEYPAD_ENTER => {
                let node = selected.map(|(_, node)| node);
                let node = node.filter(|node| self.hooks.is_decidable(node));
                if let Some(node) = &node {
                    self.decide(node.key());
                }
                node.is_some()
            }
            _ => false,
        };
        if is_done {
            event.stop_propagation();
        }
    }

    /// `resizeButton.isHover() ? …`.
    fn paint_corner(&self) {
        let mut look = icon("resize_bottom_right");
        if !self.corner.is_hovered() {
            look.color = ColorUtils::parse_color(skin::LIGHT_GRAY);
        }
        self.corner.style().set_background(look);
    }
}

impl<T: ILibraryItem> Widget for ItemLibraryPanel<T> {
    fn element_name(&self) -> &str {
        "item-library"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__item-library__");
        let layout = element.layout();
        layout.gap_all(2.0).padding_all(5.0);
        layout
            .at(StyleOrigin::Important)
            .position_type(Position::Absolute);
        self.set_size(self.look.size.get());
        element.style().set_background(texture(skin::BORDER1_RT1));
        // On the root, as a menu is, and so above a dialog it is opened from.
        element.style().set_z_index(100);

        let tail_bar = self.kit.part("__item-library_tail-bar__");
        for bar in [&self.head, &tail_bar] {
            let layout = bar.layout();
            layout.flex_direction(FlexDirection::Row).gap_all(2.0);
            layout.align_items(Some(AlignItems::Center));
        }
        self.head.add_child(&self.title);
        if let Some(view) = self.results.widget::<ScrollerView>() {
            for part in [&self.found, &self.trees] {
                view.container.add_child(part);
            }
        }
        self.trees.add_child(&self.recommended);
        for part in [&self.found, &self.trees, &self.zoom_frame] {
            part.mark_as_internal();
        }
        if let Some(tree) = Self::list(&self.found) {
            tree.set_options(TreeOptions {
                hides_root: true,
                ..tree.options()
            });
        }
        for tree in [&self.found, &self.recommended] {
            self.watch_tree(element, tree);
        }
        let style = self.tail.style();
        style.set(P::VERTICAL_ALIGN, Vertical::Center);
        style.set(P::FONT_SIZE, 4.5);
        if let Some(label) = self.tail.widget::<TextElement>() {
            label.set_text("Double click to add a node");
        }
        self.corner.layout().width(9.0).height(9.0);
        self.paint_corner();
        tail_bar.add_child(&self.tail);
        tail_bar.add_child(&self.corner);

        // In here, and beside it: what the pointer does there is done in this.
        self.description.layout().padding_all(5.0);
        self.description
            .style()
            .set_background(texture(skin::BORDER1_RT1));
        let view = self.kit.element(ScrollerView::new(&self.kit));
        view.add_class("__item-library_description-view__");
        view.layout().width(FULL).flex(Some(1.0));
        view.style()
            .set(P::SCROLLER_VIEW_MODE, ScrollerMode::Vertical);
        self.zoom_frame.layout().width(FULL);
        self.zoom_frame.add_child(&self.zoomed);
        if let Some(view) = view.widget::<ScrollerView>() {
            view.container.add_child(&self.zoom_frame);
        }
        self.description.add_child(&view);
        let layout = self.zoom_bar.layout();
        layout.align_items(Some(AlignItems::Center));
        layout.gap_all(2.0).padding_all(3.0);
        self.zoom_bar
            .style()
            .set_background(texture(skin::BORDER_RT1));
        self.zoom_bar.add_child(&self.zoom_in);
        self.zoom_bar.add_child(&self.zoom_out);
        for part in [&self.description, &self.zoom_bar] {
            let layout = part.layout().at(StyleOrigin::Important);
            layout.position_type(Position::Absolute);
            set_shown(part, false);
        }
        self.set_description_zoom(self.look.zoom.get());
        for part in [
            &self.head,
            &self.field,
            &self.results,
            &tail_bar,
            &self.description,
            &self.zoom_bar,
        ] {
            element.add_child(part);
        }
        self.listen(element, &view);
    }
}

impl<T: ILibraryItem> ItemLibraryPanel<T> {
    /// The listeners of the constructor.
    fn listen(&self, element: &UIElement, view: &UIElement) {
        element.set_enforce_focus(method(element, |own: &Self, _| own.hide()));
        element.on(EventKind::KeyDown, method(element, Self::on_key_down));
        element.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, event| {
                event.current.adapt_position_to_screen();
                if is_shown(&own.description) {
                    own.place_description();
                }
            }),
        );
        if let Some(field) = self.field.widget::<TextField>() {
            let own = element.downgrade();
            field.on_change(move |word| {
                let own = own.upgrade();
                if let Some(own) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    own.search(word);
                }
            });
        }
        WindowDragHelper::set_drag_move(&self.head, element, |_| true, |_| {});
        self.corner.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if let Some(size) = own.own.get().map(|own| own.size()) {
                    let drag = Drag::new(PopupResize(size), icon("move"));
                    event.current.start_drag(drag.sized(Vec2::splat(12.0)));
                }
            }),
        );
        self.corner.on(
            EventKind::DragSourceUpdate,
            method(element, |own: &Self, event| {
                let drag = event.drag.as_ref().and_then(Drag::object::<PopupResize>);
                if let Some(PopupResize(size)) = drag {
                    let moved = event.position - event.drag_start;
                    let moved = event.current.to_local_distance(moved);
                    own.set_size((*size + moved).max(MIN_SIZE));
                }
            }),
        );
        for kind in [EventKind::MouseEnter, EventKind::MouseLeave] {
            let paint = method(element, |own: &Self, _| own.paint_corner());
            self.corner.on(kind, paint);
        }

        let edge = &self.description;
        edge.on(EventKind::MouseDown, method(element, Self::on_edge_pressed));
        edge.on(
            EventKind::DragSourceUpdate,
            method(element, Self::on_edge_dragged),
        );
        edge.on(
            EventKind::DragEnd,
            method(element, |own: &Self, _| {
                own.is_pinned.set(false);
                own.place_description();
            }),
        );
        for (button, step) in [(&self.zoom_in, ZOOM_STEP), (&self.zoom_out, -ZOOM_STEP)] {
            if let Some(button) = button.widget::<Button>() {
                button.on_click(method(element, move |own: &Self, _| {
                    own.set_description_zoom(own.description_zoom() + step);
                }));
            }
        }
        // How large something is is known once it is laid out, and other things go by it.
        self.zoomed.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| own.fit_zoom_frame()),
        );
        for part in [&self.zoom_bar, view] {
            part.on(
                EventKind::LayoutChanged,
                method(element, |own: &Self, _| {
                    if is_shown(&own.description) {
                        own.place_description();
                    }
                }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::super::fixture::{Bench, NONE, TestGame, click, drag, of};
    use super::*;
    use crate::utils::text::Localization;

    #[derive(Clone, Debug, PartialEq)]
    struct Item(&'static str);

    impl ILibraryItem for Item {
        fn icon(&self) -> Texture {
            Texture::fill(1)
        }

        fn display_name(&self) -> Text {
            format!("item.{}", self.0).as_str().into()
        }

        fn searchable_name(&self) -> String {
            self.0.to_owned()
        }
    }

    /// Writes down what is asked and told, and describes what starts with an `s`.
    struct Hooks {
        bench: Toolkit,
        log: Rc<RefCell<Vec<String>>>,
    }

    impl LibraryHooks<Item> for Hooks {
        fn group(&self) -> Item {
            Item("group")
        }

        fn is_entry(&self, item: &Item) -> bool {
            item.0 != "secret"
        }

        fn describe(&self, item: &Item) -> Option<UIElement> {
            item.0.starts_with('s').then(|| {
                let description = self.bench.element(Plain);
                description.add_class("description");
                description.layout().height(40.0);
                description
            })
        }

        fn on_select(&self, item: &Item) {
            self.log.borrow_mut().push(format!("+{}", item.0));
        }

        fn on_deselect(&self, item: &Item) {
            self.log.borrow_mut().push(format!("-{}", item.0));
        }

        fn on_hide(&self) {
            self.log.borrow_mut().push("hide".to_owned());
        }
    }

    type Panel = ItemLibraryPanel<Item>;

    struct Fixture {
        ui: ModularUI,
        panel: UIElement,
        tree: UIElement,
        log: Rc<RefCell<Vec<String>>>,
        picked: Rc<RefCell<Vec<Option<Item>>>>,
    }

    impl Fixture {
        /// On a screen of 600 by 400, with `tools` (`saw`, `hammer`) and `stone`, and `secret`.
        fn new() -> Self {
            let mut lang = Localization::default();
            let names = [("saw", "Säge"), ("hammer", "Hammer"), ("stone", "Rock")];
            lang.append(names.map(|(key, name)| (format!("item.{key}"), name.to_owned())));
            let bench = Bench::with(TestGame {
                lang: Rc::new(lang),
                ..TestGame::default()
            });
            let log: Rc<RefCell<Vec<String>>> = Rc::default();
            let hooks = Hooks {
                bench: bench.tools.clone(),
                log: Rc::clone(&log),
            };
            let panel = bench.tools.element(Panel::new(&bench.tools, hooks));
            let tree = of::<Panel>(&panel).add_tree();
            let mut items = TreeBuilder::new(Item("all"));
            items
                .branch(Item("tools"), |tools| {
                    tools.leaf(Item("saw"), ()).leaf(Item("hammer"), ());
                })
                .leaf(Item("stone"), ())
                .leaf(Item("secret"), ());
            let root = items.build();
            let list = Panel::list(&tree).unwrap();
            list.set_options(TreeOptions {
                hides_root: true,
                ..list.options()
            });
            list.set_root(Some(root));
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            let ui = bench.kit.run(&root, 600, 400, "");
            Self {
                ui,
                panel,
                tree,
                log,
                picked: Rc::default(),
            }
        }

        fn show(&self, x: f32, y: f32) -> &Panel {
            let picked = Rc::clone(&self.picked);
            let own = of::<Panel>(&self.panel);
            let is_shown = own.show(&self.ui, Vec2::new(x, y), move |item| {
                picked.borrow_mut().push(item)
            });
            assert!(is_shown);
            self.ui.settle();
            own
        }

        fn type_in(&self, text: &str) {
            for c in text.chars() {
                self.ui.char_typed(c);
            }
            self.ui.settle();
        }

        fn press(&self, key: i32) {
            self.ui.key_pressed(key, 0, NONE);
            self.ui.settle();
        }

        fn names(&self, tree: &UIElement) -> Vec<&'static str> {
            let rows = Panel::list(tree).unwrap().rows();
            rows.iter().map(|(node, _)| node.key().0).collect()
        }

        fn row(&self, tree: &UIElement, name: &str) -> Vec2 {
            let rows = Panel::list(tree).unwrap().rows();
            let row = rows.into_iter().find(|(node, _)| node.key().0 == name);
            let row = row.unwrap().1;
            row.position() + Vec2::new(40.0, 5.0)
        }
    }

    #[test]
    fn typing_shows_what_has_that_in_one_of_its_names() {
        let test = Fixture::new();
        let own = test.show(10.0, 10.0);
        assert!(own.field.is_focused());
        assert_eq!(test.names(&test.tree), ["tools", "stone", "secret"]);
        assert!(!own.found.is_displayed());

        test.type_in("A");
        assert_eq!(test.names(&own.found), ["saw", "hammer"], "not the folder");
        assert!(own.found.is_displayed() && !own.trees.is_displayed());
        test.type_in("m");
        assert_eq!(test.names(&own.found), ["hammer"]);
        let search = |text: &str| {
            of::<TextField>(&own.field).set_value(text.to_owned(), true);
            test.ui.settle();
            test.names(&own.found)
        };
        assert_eq!(search("säg"), ["saw"], "translated");
        assert_eq!(search("item.st"), ["stone"], "by its key");
        assert_eq!(search("secret"), [""; 0], "it is no entry");
        assert_eq!(search("nothing"), [""; 0]);
        assert!(own.found.is_displayed(), "nothing was found");
        test.press(keys::DOWN);
        test.press(keys::ENTER);
        assert!(test.panel.parent().is_some() && test.picked.borrow().is_empty());
        search("  ");
        assert!(!own.found.is_displayed() && own.trees.is_displayed());
    }

    #[test]
    fn an_empty_library_finds_nothing() {
        let bench = Bench::new();
        let hooks = || Item("group");
        let panel = bench.tools.element(Panel::new(&bench.tools, hooks));
        let own = of::<Panel>(&panel);
        let root = bench.kit.element("root", "width: 100%; height: 100%");
        let ui = bench.kit.run(&root, 300, 300, "");
        for has_tree in [false, true] {
            if has_tree {
                own.add_tree();
            }
            assert!(own.items().is_empty());
            own.show(&ui, Vec2::ZERO, |picked| assert_eq!(picked, None));
            assert!(ui.settle());
            for key in [keys::UP, keys::DOWN, keys::LEFT, keys::RIGHT, keys::ENTER] {
                ui.key_pressed(key, 0, NONE);
            }
            ui.char_typed('a');
            assert!(ui.settle());
            assert!(own.found.is_displayed() && own.found.children().is_empty());
            assert_eq!(own.selected(), None);
            own.hide();
            assert_eq!(panel.parent(), None);
        }
    }

    #[test]
    fn an_entry_is_picked_with_the_mouse_or_the_keys() {
        let test = Fixture::new();
        let own = test.show(10.0, 10.0);
        let at = test.row(&test.tree, "tools");
        click(&test.ui, at.x, at.y);
        assert_eq!(
            test.names(&test.tree),
            ["tools", "saw", "hammer", "stone", "secret"]
        );
        assert_eq!(own.selected(), None, "a folder is no answer");
        let at = test.row(&test.tree, "saw");
        click(&test.ui, at.x, at.y);
        assert_eq!(own.selected(), Some(Item("saw")));
        click(&test.ui, at.x, at.y);
        assert_eq!(test.picked.take(), [Some(Item("saw"))]);
        assert_eq!(test.panel.parent(), None);
        assert_eq!(test.log.take(), ["+saw", "-saw", "hide"]);

        let own = test.show(10.0, 10.0);
        test.press(keys::UP);
        assert_eq!(own.selected(), Some(Item("secret")), "from the end");
        for _ in 0..9 {
            test.press(keys::UP);
        }
        assert_eq!(own.selected(), Some(Item("tools")));
        test.press(keys::ENTER);
        assert!(test.panel.parent().is_some(), "a folder");
        test.panel.focus();
        test.press(keys::LEFT);
        assert_eq!(test.names(&test.tree), ["tools", "stone", "secret"]);
        test.press(keys::RIGHT);
        test.press(keys::DOWN);
        test.press(keys::DOWN);
        test.press(keys::ENTER);
        assert_eq!(test.picked.take(), [Some(Item("hammer"))]);
    }

    #[test]
    fn what_is_found_can_be_picked_and_the_next_time_is_a_new_one() {
        let test = Fixture::new();
        let own = test.show(10.0, 10.0);
        test.type_in("ham");
        test.press(keys::DOWN);
        test.press(keys::ENTER);
        assert_eq!(test.picked.take(), [Some(Item("hammer"))]);
        test.show(10.0, 10.0);
        assert_eq!(of::<TextField>(&own.field).raw_text(), "");
        assert!(own.trees.is_displayed() && own.selected().is_none());

        // Elsewhere, and opened again.
        test.show(20.0, 10.0);
        assert_eq!(test.picked.take(), [None]);
        click(&test.ui, 500.0, 300.0);
        assert_eq!(
            (test.picked.take(), test.panel.parent()),
            (vec![None], None)
        );
        own.hide();
        assert_eq!(test.picked.take(), []);

        // One that opens it again when nothing was picked has it, and nobody waits for nothing.
        let (panel, ui, picked) = (test.panel.clone(), test.ui.clone(), Rc::clone(&test.picked));
        own.show(&test.ui, Vec2::ZERO, move |_| {
            let log = Rc::clone(&picked);
            of::<Panel>(&panel).show(&ui, Vec2::ZERO, move |_| log.borrow_mut().push(None));
        });
        test.show(20.0, 10.0);
        assert_eq!(test.picked.take(), [None], "the one that was just opened");
        assert!(test.panel.parent().is_some());
        own.hide();
        assert_eq!(test.picked.take(), [None]);
    }

    #[test]
    fn a_recommendation_comes_first() {
        let test = Fixture::new();
        let own = test.show(10.0, 10.0);
        let mut first = TreeBuilder::new(Item("best"));
        first.leaf(Item("stone"), ());
        own.recommend(Some(first.build()));
        test.ui.settle();
        assert_eq!(test.names(&own.recommended), ["best", "stone"]);
        assert!(own.recommended.position().y < test.tree.position().y);
        test.press(keys::DOWN);
        test.press(keys::DOWN);
        assert_eq!(own.selected(), Some(Item("stone")));
        test.press(keys::DOWN);
        assert_eq!(own.selected(), Some(Item("tools")), "on into the next tree");
        assert!(Panel::list(&own.recommended).unwrap().selected().is_empty());
        // A tree that is not shown is not searched, and neither gone through.
        set_shown(&test.tree, false);
        assert!(own.items().is_empty());
        own.recommend(None);
        assert!(!is_shown(&own.recommended));
    }

    #[test]
    fn a_description_is_beside_it_on_the_side_with_room() {
        let test = Fixture::new();
        let own = test.show(100.0, 10.0);
        let select = |name: &str| {
            let at = test.row(&test.tree, name);
            click(&test.ui, at.x, at.y);
        };
        select("stone");
        let (panel, bar) = (&own.description, &own.zoom_bar);
        assert_eq!(panel.position(), Vec2::new(250.0, 10.0));
        assert_eq!(panel.size(), Vec2::new(150.0, 200.0));
        assert_eq!(bar.position().x, 400.0);
        assert_eq!(panel.select(".description").len(), 1);

        // Its outer edge makes it wider, up to the edge of the screen.
        test.ui.mouse_moved(Vec2::new(399.0, 100.0));
        assert!(own.resize_icon().is_some());
        drag(&test.ui, (399.0, 100.0), (429.0, 100.0));
        assert_eq!(panel.size().x, 180.0);
        drag(&test.ui, (429.0, 100.0), (999.0, 100.0));
        assert_eq!(bar.position().x + bar.size().x, 600.0);
        drag(
            &test.ui,
            (panel.position().x + panel.size().x - 1.0, 100.0),
            (0.0, 100.0),
        );
        assert_eq!(panel.size().x, MIN_DESCRIPTION);
        assert!(test.panel.parent().is_some(), "it is a part of it");

        own.set_description_width(150.0);
        drag(&test.ui, (150.0, 17.0), (450.0, 17.0));
        assert_eq!(test.panel.position().x, 400.0);
        assert_eq!(panel.position().x, 250.0, "on the other side");
        assert_eq!(bar.position().x + bar.size().x, 250.0);

        test.press(keys::DOWN);
        assert_eq!(own.selected(), Some(Item("secret")));
        assert!(panel.is_displayed());
        test.press(keys::UP);
        test.press(keys::UP);
        assert_eq!(own.selected(), Some(Item("tools")));
        assert!(!panel.is_displayed() && !bar.is_displayed());
    }

    #[test]
    fn a_description_is_magnified_as_a_whole() {
        let test = Fixture::new();
        let own = test.show(100.0, 10.0);
        let at = test.row(&test.tree, "stone");
        click(&test.ui, at.x, at.y);
        let whole = own.zoom_frame.size();
        assert_eq!((whole.y, own.zoom_out.is_active()), (40.0, false));
        let press = |button: &UIElement| {
            let at = button.position() + button.size() / 2.0;
            click(&test.ui, at.x, at.y);
        };
        press(&own.zoom_in);
        press(&own.zoom_in);
        assert_eq!(own.description_zoom(), 1.5);
        assert_eq!(own.zoom_frame.size(), Vec2::new(whole.x, 60.0));
        assert!((own.zoomed.size().x - whole.x / 1.5).abs() < 0.01);
        for _ in 0..5 {
            press(&own.zoom_in);
        }
        assert_eq!(own.description_zoom(), MAX_ZOOM);
        assert!(!own.zoom_in.is_active() && own.zoom_out.is_active());
        assert_eq!(own.set_description_zoom(0.1).description_zoom(), 1.0);
    }

    #[test]
    fn the_window_is_moved_and_resized_and_stays_on_the_screen() {
        let test = Fixture::new();
        let own = test.show(590.0, 390.0);
        assert_eq!(test.panel.position(), Vec2::new(450.0, 200.0));
        drag(&test.ui, (500.0, 207.0), (400.0, 107.0));
        assert_eq!(test.panel.position(), Vec2::new(350.0, 100.0));
        let corner = own.corner.position() + own.corner.size() / 2.0;
        test.ui.mouse_moved(corner);
        test.ui.mouse_pressed(corner, 0);
        test.ui.mouse_moved(corner + Vec2::new(30.0, 20.0));
        test.ui.settle();
        assert_eq!(test.panel.size(), Vec2::new(180.0, 220.0));
        test.ui.mouse_moved(Vec2::ZERO);
        test.ui.settle();
        assert_eq!(test.panel.size(), MIN_SIZE);
        test.ui.mouse_released(Vec2::ZERO, 0, Instant::now());
        assert!(test.panel.parent().is_some());
    }
}
