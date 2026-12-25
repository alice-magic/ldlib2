//! What `SplittableWindow`, `ViewContainer` and `View.createTab` show — the elements of a [`Dock`], and tabs
//! that are dragged from pane to pane.
//!
//! [`DockArea::edit`] changes the value and then has the elements follow it: a [`SplitView`] for each split
//! and a [`TabView`] for each pane, found again by their [`NodeId`], so what did not move stays as it is.
//! Before that it reads back what the user did to them, which is where the edges are. Tabs that are clicked
//! say so themselves.
//!
//! # Dropping
//!
//! Java has a listener on every window and one on every strip of tabs, each with its own idea of whether it
//! is meant, a texture that draws half a window, and an element that is put between the tabs and taken out
//! again as the pointer moves. Here [`DockArea::target`] says for a point where a tab would go and which box
//! to light up, and one element of the area is that box.
//!
//! # Deviations
//!
//! - The drop between two tabs is a line there and not a gap, so nothing moves under the pointer.
//! - A tab is dragged once the pointer left all of it. In Java leaving its text for its edge will do.
//! - What had the focus has it again after a pane moved. Shortcuts go by the focus.
//! - Of two panes beside each other that are both folded, the second keeps the room. In Java the first gets
//!   it, and has nothing to show in it.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use glam::Vec2;
use taffy::{AlignContent, AlignItems, FlexDirection, Position};

use super::dock::{Content, Dock, Edge, Node, NodeId, Pane, Split};
use super::{View, ViewId, Views};
use crate::gui::ui::elements::container::{SplitView, Tab, TabView};
use crate::gui::ui::elements::controls::Button;
use crate::gui::ui::elements::dialog::Dialog;
use crate::gui::ui::elements::keywords::Axis;
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::elements::{Own, Toolkit, bind_source, method, set_displayed};
use crate::gui::ui::style::engine::StyleOrigin;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, StyleValue, Texture};
use crate::gui::ui::util::MenuBuilder;
use crate::gui::ui::widget::{Drag, EventKind, Plain, UIElement, UIEvent, WeakUIElement, Widget};
use crate::nodegraph::gui::area::Area;

const FULL: Length = Length::Percent(100.0);
/// How thick a pane is that is folded.
const STRIP: f32 = 16.0;
/// `borderPercent` — how much of a pane is its edge, to drop something at.
const EDGE_SHARE: f32 = 0.2;
/// How thick the line between two tabs is.
const LINE: f32 = 2.0;
/// How often a listener may change the dock while the elements follow it.
const MAX_PASSES: usize = 10;

/// `draggingObject instanceof View` — a tab on its way.
pub struct ViewDrag {
    views: Rc<Views>,
    /// The area it comes from. The editor has one, and so has every window that floats.
    area: WeakUIElement,
    /// Whose tab it is.
    pub view: ViewId,
}

/// Where a tab would go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropTarget {
    /// `onTabHeaderDragPerform` — before the tab that is at that place now, and in front.
    Tab(NodeId, usize),
    /// `tryMoveToNewWindow`.
    Edge(NodeId, Edge),
    /// Into the pane, and in front.
    Into(NodeId),
}

/// `ViewContainer`.
#[derive(Clone)]
struct PaneParts {
    element: UIElement,
    /// `tabView`.
    tabs: UIElement,
    /// `collapseButton`.
    fold: UIElement,
    /// `buttonIcon`.
    arrow: UIElement,
    /// The tabs in it, in no order.
    held: Vec<(ViewId, UIElement)>,
}

impl PaneParts {
    fn tab_view(&self) -> Option<&TabView> {
        self.tabs.widget()
    }

    fn tab(&self, view: ViewId) -> Option<&UIElement> {
        let held = self.held.iter().find(|(other, _)| *other == view);
        held.map(|(_, tab)| tab)
    }

    /// Lets go of all but these.
    fn keep(&mut self, views: &[ViewId]) {
        let tabs = self.tabs.clone();
        self.held.retain(|(view, tab)| {
            let is_kept = views.contains(view);
            if let Some(tabs) = tabs.widget::<TabView>().filter(|_| !is_kept) {
                tabs.remove_tab(tab);
            }
            is_kept
        });
    }
}

type MenuHook = Rc<dyn Fn(ViewId, &mut MenuBuilder)>;

/// `rootWindow` — a [`Dock`] on screen. A widget.
pub struct DockArea {
    kit: Toolkit,
    own: Own,
    views: Rc<Views>,
    dock: RefCell<Dock>,
    splits: RefCell<HashMap<NodeId, UIElement>>,
    panes: RefCell<HashMap<NodeId, PaneParts>>,
    /// `drawOverlay` and `tabPlaceHolder` — where the tab would go that is being dragged.
    pub marker: UIElement,
    is_syncing: Cell<bool>,
    is_stale: Cell<bool>,
    on_menu: RefCell<Option<MenuHook>>,
    on_change: RefCell<Option<Rc<dyn Fn()>>>,
}

impl DockArea {
    /// `new SplittableWindow()`, for views out of `views`. What the dock holds already is shown.
    pub fn new(kit: &Toolkit, views: &Rc<Views>, dock: Dock) -> Self {
        let marker = kit.part("__dock_marker__");
        marker.layout().position_type(Position::Absolute);
        let style = marker.style();
        style.set_background(texture(skin::T_BLUE));
        style.set_z_index(1);
        marker.set_allow_hit_test(false);
        set_displayed(&marker, false);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            views: Rc::clone(views),
            dock: RefCell::new(dock),
            splits: RefCell::default(),
            panes: RefCell::default(),
            marker,
            is_syncing: Cell::new(false),
            is_stale: Cell::new(false),
            on_menu: RefCell::default(),
            on_change: RefCell::default(),
        }
    }

    /// Adds to the menu of a tab, after what is about its pane. `createTabMenu` of a subclass.
    pub fn on_menu(&self, add: impl Fn(ViewId, &mut MenuBuilder) + 'static) -> &Self {
        self.on_menu.replace(Some(Rc::new(add)));
        self
    }

    /// Called after every [`Self::edit`].
    pub fn on_change(&self, listener: impl Fn() + 'static) -> &Self {
        self.on_change.replace(Some(Rc::new(listener)));
        self
    }

    // ---- the value ----

    /// Which view is where, as of now.
    pub fn dock(&self) -> Dock {
        self.read_back();
        self.dock.borrow().clone()
    }

    /// Changes that, and shows it. `change` must not ask the area for anything.
    pub fn edit<R>(&self, change: impl FnOnce(&mut Dock) -> R) -> R {
        self.read_back();
        let result = change(&mut self.dock.borrow_mut());
        self.sync();
        result
    }

    /// The edges are where the user has dragged them to. What maximizing and folding lay over that is at
    /// another layer of the style.
    fn read_back(&self) {
        if self.is_syncing.get() {
            return;
        }
        let mut dock = self.dock.borrow_mut();
        for (id, element) in self.splits.borrow().iter() {
            let Some(split) = element.widget::<SplitView>() else {
                continue;
            };
            let layout = split.first.layout();
            for length in [P::WIDTH, P::HEIGHT] {
                // The other of the two is all there is, and at the layer of what a widget has by itself.
                if let Some(StyleValue::Length(Length::Percent(share))) = layout.own(length) {
                    dock.set_percentage(*id, share);
                }
            }
        }
    }

    // ---- the elements ----

    /// Has the elements be what the value says.
    fn sync(&self) {
        if self.is_syncing.replace(true) {
            self.is_stale.set(true);
            return;
        }
        let Some(own) = self.own.get() else {
            self.is_syncing.set(false);
            return;
        };
        let ui = own.ui();
        let focused = ui.as_ref().and_then(|ui| ui.focused());
        for _ in 0..MAX_PASSES {
            self.is_stale.set(false);
            let dock = self.dock.borrow().clone();
            self.follow(&own, &dock);
            if !self.is_stale.get() {
                break;
            }
        }
        self.is_syncing.set(false);
        if let (Some(ui), Some(focused)) = (ui, focused)
            && ui.focused().is_none()
        {
            ui.request_focus(Some(&focused));
        }
        let listener = self.on_change.borrow().clone();
        if let Some(listener) = listener {
            listener();
        }
    }

    fn follow(&self, own: &UIElement, dock: &Dock) {
        // First out of where they were: a view that is still in one tab view cannot be in another.
        let mut parts = self.panes.take();
        parts.retain(|id, parts| {
            let pane = dock.pane(*id);
            parts.keep(pane.map_or(&[], Pane::views));
            pane.is_some()
        });
        self.panes.replace(parts);
        let root = self.element_of(dock, dock.root(), None);
        if root.parent().as_ref() != Some(own) {
            for child in own.children() {
                if child != self.marker {
                    own.remove_child(&child);
                }
            }
            own.add_child_at(&root, 0);
        }
        let mut splits = self.splits.borrow_mut();
        splits.retain(|_, split| own.is_ancestor_of(split));
    }

    /// The element of a node with all that is in it. `around` is how it is split off from what is beside it.
    fn element_of(&self, dock: &Dock, node: &Node, around: Option<Axis>) -> UIElement {
        match &node.content {
            Content::Pane(pane) => self.pane_element(dock, pane, around),
            Content::Split(split) => self.split_element(dock, split),
        }
    }

    fn split_element(&self, dock: &Dock, split: &Split) -> UIElement {
        let known = self.splits.borrow().get(&split.id()).cloned();
        let element = known.unwrap_or_else(|| {
            let element = self.kit.element(SplitView::new(&self.kit, split.axis));
            let mut splits = self.splits.borrow_mut();
            splits.insert(split.id(), element.clone());
            element
        });
        let Some(view) = element.widget::<SplitView>() else {
            return element;
        };
        for (slot, node) in [(&view.first, &split.first), (&view.second, &split.second)] {
            let child = self.element_of(dock, node, Some(split.axis));
            if slot.children() != [child.clone()] {
                slot.clear_children();
                slot.add_child(&child);
            }
        }
        view.set_percentage(split.percentage);

        // `maximize` and `collapse`.
        let maximized = dock.maximized();
        let is_shown = |node: &Node| {
            maximized.is_none_or(|id| node.panes().iter().any(|pane| pane.id() == id))
        };
        let shown = (is_shown(&split.first), is_shown(&split.second));
        set_displayed(&view.first, shown.0);
        set_displayed(&view.second, shown.1);
        let length = match split.axis {
            Axis::Horizontal => P::WIDTH,
            Axis::Vertical => P::HEIGHT,
        };
        let is_folded =
            |node: &Node| matches!(&node.content, Content::Pane(pane) if pane.is_folded());
        let [first, second] = [&view.first, &view.second].map(|half| {
            let style = half.layout().at(StyleOrigin::Important);
            style.unset(length);
            style.unset(P::FLEX);
            style
        });
        match shown {
            (true, false) => {
                first.set(length, FULL);
            }
            (true, true) if is_folded(&split.first) => {
                first.set(length, Length::Px(STRIP));
            }
            (true, true) if is_folded(&split.second) => {
                first.flex(Some(1.0));
                second.flex(None).set(length, Length::Px(STRIP));
            }
            _ => {}
        }
        element
    }

    fn pane_element(&self, dock: &Dock, pane: &Pane, around: Option<Axis>) -> UIElement {
        let known = self.panes.borrow().get(&pane.id()).cloned();
        let mut parts = known.unwrap_or_else(|| self.make_pane(pane.id()));
        if let Some(tabs) = parts.tabs.widget::<TabView>() {
            for id in pane.views() {
                let view = self.views.get(*id).filter(|_| parts.tab(*id).is_none());
                let Some(view) = view else {
                    continue;
                };
                let tab = self.make_tab(*id, &view);
                if tabs.add_tab(&tab, &view.element, None) {
                    parts.held.push((*id, tab));
                }
            }
            let order = pane.views().iter().filter_map(|view| parts.tab(*view));
            let order: Vec<_> = order.cloned().collect();
            if let Some(strip) = tabs.scroller.widget::<ScrollerView>() {
                strip.container.reorder_children(&order);
            }
            if let Some(tab) = pane.selected().and_then(|view| parts.tab(view)) {
                tabs.select_tab(tab);
            }
        }
        let is_folded = pane.is_folded() && dock.maximized() != Some(pane.id());
        self.fold(&parts, around, is_folded);
        let element = parts.element.clone();
        self.panes.borrow_mut().insert(pane.id(), parts);
        element
    }

    /// `new ViewContainer()`.
    fn make_pane(&self, id: NodeId) -> PaneParts {
        let element = self.kit.part("__view-container__");
        element.layout().flex(Some(1.0)).padding_all(1.0);
        element.layout().width(FULL).height(FULL);
        element.style().set_background(texture(skin::RECT_SOLID));
        // So that a press anywhere in it says which pane the user is in.
        element.set_focusable(true);

        let tabs = self.kit.element(TabView::new(&self.kit));
        tabs.add_class("__view-container_tab-view__");
        tabs.layout().width(FULL).height(FULL);
        let fold = self.kit.element(Button::new(&self.kit));
        fold.add_class("__view-container_collapse-button__");
        let layout = fold.layout();
        layout.width(14.0).height(14.0).padding_all(0.0);
        layout.align_items(Some(AlignItems::Center));
        layout.justify_content(Some(AlignContent::Center));
        let arrow = self.kit.part("__white_icon__");
        arrow.layout().width(10.0).height(10.0);
        let tip = "collapse_or_expand".to_owned();
        arrow.style().set_tooltips(vec![tip]);
        fold.add_child(&arrow);
        if let (Some(button), Some(own)) = (fold.widget::<Button>(), self.own.get()) {
            button
                .show_text(false)
                .on_click(method(&own, move |area: &Self, _| {
                    area.edit(|dock| {
                        let is_folded = dock.pane(id).is_some_and(Pane::is_folded);
                        dock.set_folded(id, !is_folded);
                    });
                }));
        }
        if let (Some(view), Some(own)) = (tabs.widget::<TabView>(), self.own.get()) {
            view.content.layout().flex(Some(1.0));
            view.scroller.layout().flex(Some(1.0));
            view.header.add_child(&fold);
            let own = own.downgrade();
            view.on_select(move |tab| {
                let own = own.upgrade();
                if let Some(area) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    area.on_select(tab);
                }
            });
        }
        element.add_child(&tabs);
        PaneParts {
            element,
            tabs,
            fold,
            arrow,
            held: Vec::new(),
        }
    }

    /// `collapse` and `expand`, for the pane itself.
    fn fold(&self, parts: &PaneParts, around: Option<Axis>, is_folded: bool) {
        let Some(tabs) = parts.tab_view() else {
            return;
        };
        set_displayed(&parts.fold, around.is_some());
        set_displayed(&tabs.scroller, !is_folded);
        set_displayed(&tabs.content, !is_folded);
        let (way, along, across) = match around {
            Some(Axis::Vertical) => ("vertical", P::WIDTH, P::HEIGHT),
            _ => ("horizontal", P::HEIGHT, P::WIDTH),
        };
        let verb = if is_folded { "expand" } else { "collapse" };
        let arrow = icon(&format!("{verb}_{way}"));
        parts.arrow.style().set_background(arrow);
        // The button is all of the strip then.
        for part in [&parts.fold, &tabs.header] {
            let style = part.layout().at(StyleOrigin::Important);
            for property in [along, across, P::PADDING_HORIZONTAL] {
                style.unset(property);
            }
            if is_folded {
                style.set(along, FULL);
                style.set(P::PADDING_HORIZONTAL, Length::ZERO);
            }
        }
    }

    // ---- tabs ----

    /// `View.createTab`.
    fn make_tab(&self, id: ViewId, view: &View) -> UIElement {
        let tab = self.kit.element(Tab::new(&self.kit));
        tab.layout().gap_all(2.0);
        if let Some(widget) = tab.widget::<Tab>() {
            widget.set_text(view.title());
            if let Some(title) = view.title.clone() {
                bind_source::<TextElement>(&widget.text, move || title());
            }
        }
        let square = |part: &UIElement| {
            part.layout().height(FULL).aspect_ratio(Some(1.0));
        };
        if view.icon != Texture::default() {
            let picture = self.kit.element(Plain);
            square(&picture);
            picture.style().set_background(view.icon.clone());
            tab.add_child_at(&picture, 0);
        }
        let Some(own) = self.own.get() else {
            return tab;
        };
        if view.can_close {
            let cross = self.kit.element(Button::new(&self.kit));
            cross.add_class("__view_close-button__");
            square(&cross);
            let tinted = |color| Texture {
                color: Some(color),
                ..icon("close")
            };
            let style = cross.style();
            style.set(P::BASE_BACKGROUND, icon("close"));
            style.set(P::HOVER_BACKGROUND, tinted(0xffaa_aaaa_u32 as i32));
            style.set(P::PRESSED_BACKGROUND, tinted(0xff66_6666_u32 as i32));
            if let Some(button) = cross.widget::<Button>() {
                button.show_text(false);
                button.on_click(method(&own, move |area: &Self, event| {
                    // It is no press on the tab.
                    event.stop_propagation();
                    area.ask_to_close(vec![id]);
                }));
            }
            tab.add_child(&cross);
        }

        tab.on(
            EventKind::MouseDown,
            method(&own, move |area: &Self, event| {
                if event.button == 1 {
                    area.open_menu(id, event.position);
                }
            }),
        );
        tab.on(
            EventKind::DoubleClick,
            method(&own, move |area: &Self, event| {
                if event.button == 0 {
                    area.toggle_maximized(id);
                }
            }),
        );
        let area = own.downgrade();
        let pull = move |tab: &UIElement| {
            let area = area.upgrade();
            if let Some(area) = area.as_ref().and_then(UIElement::widget::<Self>) {
                area.start_drag(id, tab);
            }
        };
        on_press(&tab, |_| {}, pull);
        tab.on(
            EventKind::DragEnd,
            method(&own, |area: &Self, event| {
                set_displayed(&event.current, true);
                set_displayed(&area.marker, false);
            }),
        );
        tab
    }

    /// The tab of a view, if it is here.
    pub fn tab(&self, view: ViewId) -> Option<UIElement> {
        let panes = self.panes.borrow();
        panes.values().find_map(|parts| parts.tab(view).cloned())
    }

    /// The element of a pane: `ViewContainer`.
    pub fn pane(&self, id: NodeId) -> Option<UIElement> {
        let panes = self.panes.borrow();
        panes.get(&id).map(|parts| parts.element.clone())
    }

    /// `getFirstAncestorOfType(ViewContainer.class)` — the pane something is in.
    pub fn pane_around(&self, element: &UIElement) -> Option<NodeId> {
        let panes = self.panes.borrow();
        let mut panes = panes.iter();
        let around = panes.find(|(_, parts)| parts.element.is_ancestor_of(element));
        around.map(|(id, _)| *id)
    }

    /// A tab was clicked, or another one closed.
    fn on_select(&self, tab: &UIElement) {
        if self.is_syncing.get() {
            return;
        }
        let view = {
            let panes = self.panes.borrow();
            let mut held = panes.values().flat_map(|parts| &parts.held);
            held.find(|(_, other)| other == tab).map(|(view, _)| *view)
        };
        if let Some(view) = view {
            self.dock.borrow_mut().select(view);
        }
    }

    /// `toggleMaximize` — for the pane of a view.
    pub fn toggle_maximized(&self, view: ViewId) -> bool {
        self.edit(|dock| {
            let pane = dock.pane_of(view).map(Pane::id);
            pane.is_some_and(|pane| dock.toggle_maximized(pane))
        })
    }

    // ---- closing ----

    /// `onClose` and `closeBatch` — asks once, and then closes those of them that can be. When something in
    /// them is not saved the question is whether to do that first, and one that cannot be saved stays.
    pub fn ask_to_close(&self, views: Vec<ViewId>) {
        let can_close = |id: &ViewId| self.views.get(*id).is_some_and(|view| view.can_close);
        let views: Vec<_> = views.into_iter().filter(can_close).collect();
        let Some((own, ui)) = self
            .own
            .get()
            .and_then(|own| Some((own.clone(), own.ui()?)))
        else {
            return;
        };
        let seen: Vec<_> = views.iter().filter_map(|id| self.views.get(*id)).collect();
        let is_dirty = seen.iter().any(View::is_dirty);
        if !is_dirty && seen.iter().all(|view| view.unsaved.is_some()) {
            for view in views {
                self.close(view);
            }
            return;
        }
        let own = own.downgrade();
        let result = move |is_yes: bool| {
            let own = own.upgrade();
            let area = own.as_ref().and_then(UIElement::widget::<Self>);
            if let Some(area) = area.filter(|_| is_yes || is_dirty) {
                for view in &views {
                    if !is_dirty || !is_yes || area.save(*view) {
                        area.close(*view);
                    }
                }
            }
        };
        let info = if is_dirty {
            "view.save_before_close.info"
        } else {
            "view.close.info"
        };
        let dialog = Dialog::check(&self.kit, "Dialog.notify", info, result);
        if let Some(dialog) = dialog.widget::<Dialog>() {
            dialog.add_cancel();
            dialog.show(ui.root());
        }
    }

    /// Saves what is not saved in a view. False when that fails.
    fn save(&self, view: ViewId) -> bool {
        let unsaved = self.views.get(view).filter(View::is_dirty);
        let unsaved = unsaved.and_then(|view| view.unsaved);
        unsaved.is_none_or(|own| (own.save)())
    }

    /// `closeImmediately`. False when it cannot be closed, or is not here.
    pub fn close(&self, view: ViewId) -> bool {
        let seen = self.views.get(view).filter(|view| view.can_close);
        let Some(seen) = seen.filter(|_| self.tab(view).is_some()) else {
            return false;
        };
        if let Some(on_close) = seen.on_close {
            on_close();
        }
        self.edit(|dock| dock.remove(view));
        self.views.remove(view);
        true
    }

    /// `createTabMenu`.
    pub(super) fn tab_menu(&self, view: ViewId) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let (Some(own), dock) = (self.own.get(), self.dock()) else {
            return menu;
        };
        let Some(pane) = dock.pane_of(view) else {
            return menu;
        };
        let own = own.downgrade();
        let run = |action: Rc<dyn Fn(&Self)>| {
            let own = own.clone();
            move || {
                let own = own.upgrade();
                if let Some(area) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    action(area);
                }
            }
        };
        if dock.is_split() {
            let (icon_name, name) = if dock.maximized() == Some(pane.id()) {
                ("window_restore", "editor.tab.restore")
            } else {
                ("window_maximize", "editor.tab.maximize")
            };
            let toggle = run(Rc::new(move |area| {
                area.toggle_maximized(view);
            }));
            menu.leaf((icon(icon_name), name), toggle);
        }
        let hook = self.on_menu.borrow().clone();
        if let Some(hook) = hook {
            hook(view, &mut menu);
        }
        let can_close = |id: &ViewId| self.views.get(*id).is_some_and(|view| view.can_close);
        let closable: Vec<_> = pane.views().iter().copied().filter(can_close).collect();
        let others: Vec<_> = closable.iter().copied().filter(|id| *id != view).collect();
        let close = |views: Vec<ViewId>| run(Rc::new(move |area| area.ask_to_close(views.clone())));
        if closable.contains(&view) {
            menu.cross_line();
            menu.leaf((icon("close"), "editor.tab.close"), close(vec![view]));
        }
        if !others.is_empty() {
            menu.leaf("editor.tab.close_others", close(others));
        }
        if !closable.is_empty() {
            menu.leaf("editor.tab.close_all", close(closable));
        }
        menu
    }

    /// Opens the menu of a tab, at a point of the UI. `None` when there is nothing in it.
    pub fn open_menu(&self, view: ViewId, at: Vec2) -> Option<UIElement> {
        let ui = self.own.get()?.ui()?;
        Menu::open(&self.kit, &ui, &self.tab_menu(view).build(), at)
    }

    // ---- dragging ----

    fn start_drag(&self, view: ViewId, tab: &UIElement) {
        // Into a pane nobody sees nothing can be dropped.
        self.edit(Dock::restore);
        let area = self.own.get().map(|own| own.downgrade());
        let drag = ViewDrag {
            views: Rc::clone(&self.views),
            area: area.unwrap_or_default(),
            view,
        };
        let drag = Drag::new(drag, texture(skin::T_WHITE)).sized(tab.size());
        if tab.start_drag(drag) {
            set_displayed(tab, false);
        }
    }

    /// Where a tab goes that is dropped at `point` of the UI, and which box to light up, in the space the
    /// area is laid out in. `None` when it is over no pane.
    pub fn target(&self, point: Vec2, view: ViewId) -> Option<(DropTarget, Area)> {
        let own = self.own.get()?;
        let at = own.to_local(point);
        let dock = self.dock.borrow();
        let panes = self.panes.borrow();
        let area = |element: &UIElement| Area::new(element.position(), element.size());
        let is_on = |area: Area| at.cmpge(area.min).all() && at.cmplt(area.max).all();
        dock.panes().into_iter().find_map(|pane| {
            let parts = panes.get(&pane.id())?;
            let tabs = parts.tab_view()?;
            let (strip, inside) = (area(&tabs.header), area(&tabs.content));
            if is_on(strip) && tabs.scroller.size().x > 0.0 {
                let mut line = strip.min.x;
                let mut place = pane.views().len();
                // One that is being dragged is not displayed.
                for (index, view) in pane.views().iter().enumerate() {
                    let tab = area(parts.tab(*view)?);
                    if tab.size().x == 0.0 {
                        continue;
                    }
                    line = tab.max.x;
                    if is_on(tab) {
                        let is_before = at.x <= tab.center().x;
                        place = if is_before { index } else { index + 1 };
                        line = if is_before { tab.min.x } else { tab.max.x };
                        break;
                    }
                }
                let corner = Vec2::new(line - LINE / 2.0, strip.min.y);
                let marker = Area::new(corner, Vec2::new(LINE, strip.size().y));
                return Some((DropTarget::Tab(pane.id(), place), marker));
            }
            if !is_on(inside) {
                return None;
            }
            // There is nothing to split where there is nothing else.
            if pane.views().iter().all(|other| *other == view) {
                return Some((DropTarget::Into(pane.id()), inside));
            }
            let share = (at - inside.min) / inside.size();
            let (half, middle) = (inside.size() / 2.0, inside.center());
            let edge = if share.y < EDGE_SHARE {
                Some((Edge::Top, Vec2::ZERO))
            } else if share.y > 1.0 - EDGE_SHARE {
                Some((Edge::Bottom, Vec2::Y))
            } else if share.x < EDGE_SHARE {
                Some((Edge::Left, Vec2::ZERO))
            } else if share.x > 1.0 - EDGE_SHARE {
                Some((Edge::Right, Vec2::X))
            } else {
                None
            };
            let Some((edge, side)) = edge else {
                return Some((DropTarget::Into(pane.id()), inside));
            };
            let lit = match edge {
                Edge::Top | Edge::Bottom => Vec2::new(inside.size().x, half.y),
                Edge::Left | Edge::Right => Vec2::new(half.x, inside.size().y),
            };
            let corner = inside.min + side * (middle - inside.min);
            Some((DropTarget::Edge(pane.id(), edge), Area::new(corner, lit)))
        })
    }

    /// `onDragPerform` and `onTabHeaderDragPerform`. False when it does not go there.
    pub fn drop_view(&self, view: ViewId, target: DropTarget) -> bool {
        self.edit(|dock| match target {
            DropTarget::Edge(pane, edge) => dock.split(view, pane, edge),
            DropTarget::Tab(pane, place) => {
                dock.insert(view, pane, Some(place)) && dock.select(view)
            }
            DropTarget::Into(pane) => {
                let is_here = dock.pane_of(view).map(Pane::id) == Some(pane);
                !is_here && dock.insert(view, pane, None) && dock.select(view)
            }
        })
    }

    /// The view an event drags, if it can go here: it is one of the same editor, and stays in its dock when it
    /// must not float.
    fn dragged(&self, event: &UIEvent) -> Option<ViewId> {
        let drag = event.drag.as_ref()?.object::<ViewDrag>()?;
        let view = Rc::ptr_eq(&drag.views, &self.views).then_some(drag.view)?;
        let is_own = drag.area.upgrade() == self.own.get();
        (is_own || self.views.get(view)?.can_float).then_some(view)
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let Some(view) = self.dragged(event) else {
            return;
        };
        let target = self.target(event.position, view);
        set_displayed(&self.marker, target.is_some());
        if let Some((_, lit)) = target {
            let corner = lit.min - event.current.position();
            let layout = self.marker.layout();
            layout.left(corner.x).top(corner.y);
            layout.width(lit.size().x).height(lit.size().y);
        }
    }

    fn on_drag_leave(&self, event: &mut UIEvent) {
        let is_in = |over: &UIElement| event.current.is_ancestor_of(over);
        if !event.related.as_ref().is_some_and(is_in) {
            set_displayed(&self.marker, false);
        }
    }

    fn on_drop(&self, event: &mut UIEvent) {
        let view = self.dragged(event);
        let target = view.and_then(|view| Some((view, self.target(event.position, view)?.0)));
        set_displayed(&self.marker, false);
        if let Some((view, target)) = target {
            let drag = event.drag.as_ref().and_then(Drag::object::<ViewDrag>);
            let from = drag.and_then(|drag| drag.area.upgrade());
            let from = from.filter(|from| *from != event.current);
            if let Some(from) = from.as_ref().and_then(UIElement::widget::<Self>) {
                from.edit(|dock| dock.remove(view));
            }
            self.drop_view(view, target);
            // Nor for a dock this one is in a view of.
            event.stop_propagation();
        }
    }
}

/// Tells a click on a tab from the start of a drag: `click` is for the left button going up again, and
/// `pull` for the pointer leaving with it down.
pub(super) fn on_press(
    tab: &UIElement,
    click: impl Fn(&UIElement) + 'static,
    pull: impl Fn(&UIElement) + 'static,
) {
    let pressed = Rc::new(Cell::new(false));
    let press = Rc::clone(&pressed);
    tab.on(EventKind::MouseDown, move |event| {
        press.set(event.button == 0);
    });
    let release = Rc::clone(&pressed);
    tab.on(EventKind::MouseUp, move |event| {
        if release.replace(false) {
            click(&event.current);
        }
    });
    tab.on_capture(EventKind::MouseLeave, move |event| {
        let is_out = !event.current.is_mouse_over(event.position);
        if is_out && pressed.replace(false) {
            pull(&event.current);
        }
    });
}

impl Widget for DockArea {
    fn element_name(&self) -> &str {
        "dock-area"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.width(FULL).height(FULL);
        layout.flex_direction(FlexDirection::Column);
        element.add_child(&self.marker);
        for kind in [EventKind::DragEnter, EventKind::DragUpdate] {
            element.on_capture(kind, method(element, Self::on_drag));
        }
        element.on_capture(EventKind::DragLeave, method(element, Self::on_drag_leave));
        element.on(EventKind::DragPerform, method(element, Self::on_drop));
        self.sync();
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::time::Instant;

    use super::super::dock::{CENTER, LayoutNode, Place, RIGHT};
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, click, drag, of};
    use crate::gui::ui::elements::text_field::TextField;
    use crate::gui::ui::util::{ITreeNode, MenuKey};
    use crate::gui::ui::widget::ModularUI;

    /// The names in a menu, `-` for a line, with those in a branch after it.
    pub fn entries(menu: MenuBuilder) -> Vec<String> {
        let nodes = menu.build().flatten();
        let name = |key: &MenuKey| match key {
            MenuKey::Entry { name, .. } => name.clone(),
            MenuKey::CrossLine => "-".to_owned(),
        };
        nodes[1..].iter().map(|node| name(node.key())).collect()
    }

    /// Clicks the first element with that class.
    #[track_caller]
    pub fn press(ui: &ModularUI, class: &str) {
        ui.settle();
        let found = ui.select(class);
        let element = found.first().expect("something to press");
        let at = element.position() + element.size() / 2.0;
        click(ui, at.x, at.y);
    }

    struct Fixture {
        bench: Bench,
        views: Rc<Views>,
        area: UIElement,
        ui: ModularUI,
    }

    impl Fixture {
        /// An area of 400 by 300 that is one pane, with these views in it.
        fn new(names: &[&str]) -> (Self, Vec<ViewId>) {
            let bench = Bench::new();
            let views = Rc::new(Views::default());
            let area = DockArea::new(&bench.tools, &views, Dock::default());
            let area = bench.tools.element(area);
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            root.add_child(&area);
            let ui = bench.kit.run(&root, 400, 300, "");
            let own = Self {
                bench,
                views,
                area,
                ui,
            };
            let ids = names.iter().map(|name| own.add(name)).collect();
            (own, ids)
        }

        fn area(&self) -> &DockArea {
            of(&self.area)
        }

        /// A view with a text field in it, that can be closed.
        fn add(&self, name: &str) -> ViewId {
            let element = self.bench.kit.element(name, "");
            element.add_child(&self.bench.load("<text-field/>"));
            let id = self.views.add(View {
                can_close: true,
                ..View::new(name, icon("file"), &element)
            });
            self.area().edit(|dock| {
                let pane = dock.at(&Place::new(""));
                dock.insert(id, pane, None);
            });
            self.ui.settle();
            id
        }

        fn split(&self, view: ViewId, beside: ViewId, edge: Edge) {
            self.area().edit(|dock| {
                let pane = dock.pane_of(beside).unwrap().id();
                assert!(dock.split(view, pane, edge));
            });
            self.ui.settle();
        }

        /// Position and size of a view, in whole pixels, or `None` when it is not seen.
        fn seen(&self, view: ViewId) -> Option<[i32; 4]> {
            self.ui.settle();
            let element = self.views.get(view).unwrap().element;
            let rect = element.rect();
            let is_there = element.ui().is_some() && rect.width() > 0;
            is_there.then(|| [rect.left, rect.up, rect.width(), rect.height()])
        }

        fn middle_of_tab(&self, view: ViewId) -> (f32, f32) {
            self.ui.settle();
            let tab = self.area().tab(view).unwrap();
            (tab.position() + tab.size() / 2.0).into()
        }

        fn names(&self) -> LayoutNode {
            self.area().dock().layout(|view| self.views.name(view))
        }
    }

    #[test]
    fn an_area_without_views_is_an_empty_pane() {
        let (test, _) = Fixture::new(&[]);
        assert!(test.area().dock().is_empty());
        assert_eq!(test.ui.select(".__view-container__").len(), 1);
        assert_eq!(
            test.ui.select(".__view-container__")[0].size(),
            Vec2::new(400.0, 300.0)
        );
        assert!(!test.area().close(ViewId(7)));
        assert_eq!(test.area().tab(ViewId(7)), None);
        assert_eq!(test.area().open_menu(ViewId(7), Vec2::ZERO), None);
        // Nothing here holds itself.
        let weak = test.area.downgrade();
        drop(test);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn panes_are_where_the_dock_has_them() {
        let (test, ids) = Fixture::new(&["a", "b", "c"]);
        let [a, b, c] = ids[..] else { panic!() };
        assert!(test.seen(a).is_some() && test.seen(b).is_none());
        test.split(b, a, Edge::Right);
        test.split(c, b, Edge::Bottom);
        let [left, right, below] = [a, b, c].map(|view| test.seen(view).unwrap());
        assert!(left[0] < 200 && left[2] < 200 && left[3] > 250, "{left:?}");
        assert!(right[0] >= 200 && right[1] < 150 && right[3] < 150);
        assert!(below[0] >= 200 && below[1] >= 150, "{below:?}");

        // What did not move is the same element.
        let pane = |view| {
            let id = test.area().dock().pane_of(view).unwrap().id();
            test.area().pane(id).unwrap()
        };
        let (kept, moved) = (pane(a), pane(c));
        test.area().edit(|dock| dock.remove(b));
        assert_eq!((pane(a), pane(c)), (kept, moved));
        let below = test.seen(c).unwrap();
        assert!(below[1] < 50 && below[3] > 250, "it has the room now");
        assert_eq!(test.ui.select(".__view-container__").len(), 2);
    }

    #[test]
    fn an_edge_is_dragged_and_the_layout_knows() {
        let (test, ids) = Fixture::new(&["a", "b"]);
        test.split(ids[1], ids[0], Edge::Right);
        assert_eq!(test.names().percentage, 50.0);
        drag(&test.ui, (199.0, 200.0), (100.0, 200.0));
        assert_eq!(test.names().percentage, 25.0);
        assert!(test.seen(ids[0]).unwrap()[2] <= 100);
        // Another change does not put it back.
        test.add("c");
        assert_eq!(test.names().percentage, 25.0);
        drag(&test.ui, (99.0, 200.0), (0.0, 200.0));
        assert_eq!(test.names().percentage, 5.0, "it can be dragged back");
        drag(&test.ui, (19.0, 200.0), (9000.0, 200.0));
        assert_eq!(test.names().percentage, 95.0);
    }

    #[test]
    fn a_tab_is_dragged_to_an_edge_and_back() {
        let (test, ids) = Fixture::new(&["a", "b"]);
        let (a, b) = (ids[0], ids[1]);
        let from = test.middle_of_tab(b);
        let marker = &test.area().marker;
        test.ui.mouse_moved(from.into());
        test.ui.mouse_pressed(from.into(), 0);
        for (point, corner, size) in [
            ((200.0, 290.0), [0, 150], [398, 150]),
            ((390.0, 150.0), [200, 14], [199, 280]),
            ((200.0, 150.0), [0, 14], [398, 280]),
        ] {
            test.ui.mouse_moved(point.into());
            test.ui.settle();
            assert!(marker.is_displayed());
            let rect = marker.rect();
            let near = |a: i32, b: i32| (a - b).abs() <= 8;
            assert!(
                near(rect.left, corner[0]) && near(rect.up, corner[1]),
                "{rect:?}"
            );
            assert!(
                near(rect.width(), size[0]) && near(rect.height(), size[1]),
                "{rect:?}"
            );
        }
        assert!(!test.area().tab(b).unwrap().is_displayed());
        test.ui.mouse_moved(Vec2::new(390.0, 150.0));
        test.ui
            .mouse_released(Vec2::new(390.0, 150.0), 0, Instant::now());
        test.ui.settle();
        assert!(!marker.is_displayed() && test.area().tab(b).unwrap().is_displayed());
        let layout = test.names();
        assert_eq!(layout.view_names(), ["a", "b"]);
        assert!(!layout.vertical && layout.first.is_some());

        // Back onto the tabs of the other, before the one that is there.
        let (x, y) = test.middle_of_tab(a);
        drag(&test.ui, test.middle_of_tab(b), (x - 5.0, y));
        let layout = test.names();
        assert_eq!(
            (layout.views, layout.selected),
            (vec!["b".into(), "a".into()], Some("b".into()))
        );

        // Let go over nothing, it is where it was.
        drag(&test.ui, test.middle_of_tab(b), (-50.0, 900.0));
        assert_eq!(test.names().views, ["b", "a"]);
        assert!(test.area().tab(b).unwrap().is_displayed());
    }

    #[test]
    fn a_click_brings_a_tab_to_the_front() {
        let (test, ids) = Fixture::new(&["a", "b", "c"]);
        let (x, y) = test.middle_of_tab(ids[1]);
        click(&test.ui, x, y);
        assert_eq!(test.names().selected.as_deref(), Some("b"));
        assert!(test.seen(ids[1]).is_some() && test.seen(ids[0]).is_none());
        // Reordering the tabs leaves the elements in the UI.
        let field = test.views.get(ids[1]).unwrap().element.children()[0].clone();
        field.focus();
        assert!(test.area().drop_view(ids[1], DropTarget::Tab(NodeId(0), 0)));
        assert_eq!(test.names().views, ["b", "a", "c"]);
        assert!(field.is_focused());
        let strip = [1, 0, 2].map(|index: usize| test.middle_of_tab(ids[index]).0);
        assert!(strip.is_sorted(), "{strip:?}");
        // A pane that moves takes the focus along.
        test.split(ids[1], ids[0], Edge::Left);
        assert!(field.is_focused());
        assert!(!of::<TextField>(&field).raw_text().contains('x'));
    }

    #[test]
    fn a_pane_is_maximized_and_put_back() {
        let (test, ids) = Fixture::new(&["a", "b", "c"]);
        let [a, b, c] = ids[..] else { panic!() };
        test.split(b, a, Edge::Right);
        test.split(c, b, Edge::Bottom);
        drag(&test.ui, (199.0, 200.0), (120.0, 200.0));
        let before = ids.iter().map(|view| test.seen(*view)).collect::<Vec<_>>();
        for view in [a, b, c] {
            // By a double click on its tab.
            let (x, y) = test.middle_of_tab(view);
            click(&test.ui, x, y);
            click(&test.ui, x, y);
            let all = test.seen(view).unwrap();
            assert!(all[2] > 380 && all[3] > 270, "{all:?}");
            let others = ids.iter().filter(|other| **other != view);
            assert!(others.clone().all(|other| test.seen(*other).is_none()));
            assert_eq!(test.names().percentage, 30.0, "what is saved is the layout");
            assert!(test.area().toggle_maximized(view));
        }
        let after = ids.iter().map(|view| test.seen(*view)).collect::<Vec<_>>();
        assert_eq!(after, before);

        // Dragging its tab ends it, for there is nowhere to drop it.
        test.area().toggle_maximized(a);
        let from = test.middle_of_tab(a);
        test.ui.mouse_moved(from.into());
        test.ui.mouse_pressed(from.into(), 0);
        test.ui.mouse_moved(Vec2::new(200.0, 200.0));
        assert_eq!(test.area().dock().maximized(), None);
    }

    #[test]
    fn a_pane_folds_to_a_strip() {
        for (edge, side) in [(Edge::Right, 2), (Edge::Bottom, 3)] {
            let (test, ids) = Fixture::new(&["a", "b"]);
            test.split(ids[1], ids[0], edge);
            for folded in [0, 1] {
                let (own, other) = (ids[folded], ids[1 - folded]);
                let before = test.seen(own).unwrap();
                let id = test.area().dock().pane_of(own).unwrap().id();
                let pane = test.area().pane(id).unwrap();
                let button = || pane.select(".__view-container_collapse-button__").remove(0);
                let press = || {
                    test.ui.settle();
                    let at = button().position() + button().size() / 2.0;
                    click(&test.ui, at.x, at.y);
                };
                press();
                assert_eq!(test.seen(own), None, "{edge:?} {folded}");
                let thickness = [pane.size().x, pane.size().y][side - 2];
                assert_eq!(thickness, STRIP, "{edge:?} {folded}");
                let room = test.seen(other).unwrap()[side];
                assert!(room > [350, 250][side - 2], "{edge:?} {folded} {room}");
                press();
                assert_eq!(test.seen(own), Some(before));
            }
        }
    }

    #[test]
    fn closing_a_tab_is_asked_about() {
        let (test, ids) = Fixture::new(&["a", "b", "c"]);
        let closed = Rc::new(Cell::new(0));
        let count = Rc::clone(&closed);
        let element = test.bench.kit.element("d", "");
        let d = test.views.add(View {
            can_close: true,
            on_close: Some(Rc::new(move || count.set(count.get() + 1))),
            ..View::new("d", Texture::default(), &element)
        });
        let fixed = test.views.add(View::new(
            "e",
            Texture::default(),
            &test.bench.kit.element("e", ""),
        ));
        test.area().edit(|dock| {
            dock.insert(d, NodeId(0), None);
            dock.insert(fixed, NodeId(0), None);
        });
        let press_cross = |view| {
            test.ui.settle();
            let tab = test.area().tab(view).unwrap();
            let cross = tab.select(".__view_close-button__").remove(0);
            let at = cross.position() + cross.size() / 2.0;
            click(&test.ui, at.x, at.y);
        };
        press_cross(d);
        press(&test.ui, ".__cancel-button__");
        assert_eq!((closed.get(), test.names().views.len()), (0, 5));
        press_cross(d);
        press(&test.ui, ".__confirm-button__");
        assert_eq!((closed.get(), test.names().views.len()), (1, 4));
        assert!(test.views.get(d).is_none());
        assert_eq!(
            test.names().selected.as_deref(),
            Some("a"),
            "it was no click on the tab"
        );

        let menu = |view| entries(test.area().tab_menu(view));
        let all = [
            "editor.tab.close",
            "editor.tab.close_others",
            "editor.tab.close_all",
        ];
        assert_eq!(menu(ids[0]), all);
        assert_eq!(menu(fixed), all[1..]);
        // What cannot be closed stays, whoever asks.
        test.area()
            .ask_to_close(vec![ids[0], ids[1], ids[2], fixed]);
        press(&test.ui, ".__confirm-button__");
        assert_eq!(test.names().views, ["e"]);
        assert!(!test.area().close(fixed));
        assert_eq!(menu(fixed), [""; 0]);
        test.split(test.add("f"), fixed, Edge::Left);
        assert_eq!(menu(fixed), ["editor.tab.maximize"]);
        test.area().toggle_maximized(fixed);
        assert_eq!(menu(fixed), ["editor.tab.restore"]);
    }

    #[test]
    fn a_title_is_followed() {
        let (test, _) = Fixture::new(&[]);
        let title = Rc::new(RefCell::new("one".to_owned()));
        let read = Rc::clone(&title);
        let element = test.bench.kit.element("a", "");
        let view = test.views.add(View {
            title: Some(Rc::new(move || read.borrow().as_str().into())),
            ..View::new("a", Texture::default(), &element)
        });
        test.area().edit(|dock| dock.insert(view, NodeId(0), None));
        let tab = test.area().tab(view).unwrap();
        let text = || {
            of::<TextElement>(&of::<Tab>(&tab).text).drawn(0)[0].text[0]
                .0
                .clone()
        };
        test.ui.settle();
        assert_eq!(text(), "one");
        title.replace("two".to_owned());
        test.ui.tick();
        test.ui.settle();
        assert_eq!(text(), "two");
    }

    #[test]
    fn neither_of_two_docks_takes_the_views_of_the_other() {
        // A document in a view, with panes of its own.
        let (outer, ids) = Fixture::new(&["a", "b"]);
        let views = Rc::new(Views::default());
        let layout = Dock::from_layout(&LayoutNode::editor(), |_| None);
        let inner = DockArea::new(&outer.bench.tools, &views, layout);
        let inner = outer.bench.tools.element(inner);
        outer.views.get(ids[0]).unwrap().element.add_child(&inner);
        let own = |name: &str| {
            let element = outer.bench.kit.element(name, "");
            views.add(View::new(name, Texture::default(), &element))
        };
        let (c, d) = (own("c"), own("d"));
        of::<DockArea>(&inner).edit(|dock| {
            dock.insert(c, dock.at(&Place::new(CENTER)), None);
            dock.insert(d, dock.at(&Place::new(RIGHT)), None);
        });
        outer.ui.settle();
        let tab = of::<DockArea>(&inner).tab(c).unwrap();
        let from = tab.position() + tab.size() / 2.0;
        // Onto the tabs of the outer one, which are not for it.
        drag(&outer.ui, from.into(), outer.middle_of_tab(ids[1]));
        assert_eq!(outer.names().views, ["a", "b"]);
        assert_eq!(of::<DockArea>(&inner).dock().views(), [c, d]);
        // One of the outer goes to the outer, though the inner one is under the pointer.
        drag(&outer.ui, outer.middle_of_tab(ids[1]), (395.0, 150.0));
        assert_eq!(outer.area().dock().panes().len(), 2);
        assert_eq!(of::<DockArea>(&inner).dock().views(), [c, d]);
    }

    #[test]
    fn a_listener_may_change_the_dock_while_it_is_shown() {
        let (test, ids) = Fixture::new(&["a", "b"]);
        // `b` leaves as soon as `a` is taken out.
        let (area, b) = (test.area.downgrade(), ids[1]);
        let a = test.views.get(ids[0]).unwrap().element;
        a.on(EventKind::Removed, move |_| {
            if let Some(area) = area.upgrade() {
                of::<DockArea>(&area).edit(|dock| dock.remove(b));
            }
        });
        test.area().edit(|dock| dock.remove(ids[0]));
        assert!(test.area().dock().is_empty());
        assert_eq!(test.area().tab(b), None);
    }
}
