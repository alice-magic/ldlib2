//! `ResourceView` and `ResourceTabLayout` — a strip with a tab for each kind of resource, and one for the
//! files.
//!
//! # The seam
//!
//! What is *in* a tab is not made here. Java's view makes a `ResourceContainer` for every `ResourceInstance`
//! and an `AssetBrowser`, and never looks into either. So it is handed them:
//!
//! - A [`ResourceTab`] is what the strip needs to know of a kind — name, icon, title, group — and the element
//!   to show for it. Whoever has the resources of a project makes one for each, with the container in it, and
//!   calls [`ResourceView::load`].
//! - A [`Browser`] is the element for the files, and the four things the shell asks of it: where it is,
//!   to go somewhere, to start over, and to do its work in every tick, also while another tab is in front.
//!   The one of [`editor::browser`](crate::editor::browser) is one, as the element it is. `()` is one with
//!   nothing in it.
//!
//! `getResourceInstance` is not here, for whoever made the tab has the instance.
//!
//! # The strip
//!
//! Its 70 KB of Java are about the strip: which side it is on, how thick, in what order the tabs are, which
//! are hidden, which share one tab as a group. [`TabLayout`] is what the user chose of that, and is saved. A
//! list of [`Slot`]s is what comes of it for the tabs there are. Moving a tab changes the list, and the
//! elements are put in that order. In Java the elements are the list, and the order is read off them.
//!
//! # Deviations
//!
//! - Where a dragged tab would go is a line, and not a gap between the others, as in
//!   [`DockArea`](super::area::DockArea).
//! - The menu of the strip closes when something is picked. In Java it stays, so that several tabs can be
//!   hidden in a row, and its ticks are textures that are asked anew in every frame. There are none of those.
//! - A group's tab shows the first resource again when the one it showed is hidden. In Java as well, but only
//!   once the texture is asked for.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Vec2;
use serde::{Deserialize, Serialize};
use taffy::{AlignItems, FlexDirection, FlexWrap, Position};

use super::area::on_press;
use super::store::or_default;
use crate::editor::browser::AssetBrowser;
use crate::editor::resource::Resources;
use crate::gui::ui::elements::container::{Tab, TabView};
use crate::gui::ui::elements::keywords::{Horizontal, ScrollDisplay, ScrollerMode};
use crate::gui::ui::elements::menu::Menu;
use crate::gui::ui::elements::scroll::ScrollerView;
use crate::gui::ui::elements::skin::{self, icon, texture};
use crate::gui::ui::elements::text::TextElement;
use crate::gui::ui::elements::{Bindable, Own, Toolkit, method, set_displayed};
use crate::gui::ui::style::engine::StyleOrigin;
use crate::gui::ui::style::properties::PropertyRegistry as P;
use crate::gui::ui::style::values::{Length, Texture};
use crate::gui::ui::util::{MenuBuilder, ResizeHandle, UISound};
use crate::gui::ui::widget::{Drag, EventKind, Plain, UIElement, UIEvent, Widget};
use crate::nodegraph::gui::area::Area;

const FULL: Length = Length::Percent(100.0);
/// `DEFAULT_STRIP_SIZE` — as thick as one tab.
const STRIP_SIZE: f32 = 18.0;
/// `MAX_STRIP_SIZE`.
pub const MAX_STRIP_SIZE: f32 = 160.0;
/// `RESIZE_GRAB_INSIDE` and `RESIZE_GRAB_OUTSIDE` — how far from its edge the strip can be grabbed. Less on
/// its own side, for there it is taken from the tabs.
const GRAB: (f32, f32) = (1.0, 3.0);
/// `GROUP_ORDER_PREFIX` — how a group is told from a resource in the saved order.
const GROUP: &str = "group:";
/// How thick the line is where a tab would go.
const LINE: f32 = 2.0;

// ---- what is in it ----

/// `AssetBrowser`, as far as the shell knows it. There is one for each editor.
pub trait Browser {
    /// The element for its tab. Asked for once.
    fn element(&self, kit: &Toolkit) -> UIElement;

    /// `getCurrentDirectory`.
    fn folder(&self) -> Option<PathBuf> {
        None
    }

    /// `openDirectory`.
    fn open_folder(&self, _folder: &Path) {}

    /// Which kinds of resources there are now, those of the project that was opened.
    fn set_resources(&self, _resources: &Resources) {}

    /// `reset` — the project was closed.
    fn reset(&self) {}

    /// `tickBehaviors` — in every tick, whether it is in front or not.
    fn tick(&self) {}
}

impl Browser for () {
    fn element(&self, kit: &Toolkit) -> UIElement {
        kit.element(Plain)
    }
}

/// An element that is an [`AssetBrowser`].
impl Browser for UIElement {
    fn element(&self, _: &Toolkit) -> UIElement {
        self.clone()
    }

    fn folder(&self) -> Option<PathBuf> {
        self.widget::<AssetBrowser>().map(AssetBrowser::folder)
    }

    fn open_folder(&self, folder: &Path) {
        if let Some(browser) = self.widget::<AssetBrowser>() {
            browser.open(folder);
        }
    }

    fn set_resources(&self, resources: &Resources) {
        if let Some(browser) = self.widget::<AssetBrowser>() {
            browser.set_resources(resources.clone());
        }
    }

    fn reset(&self) {
        self.set_resources(&Resources::default());
    }
}

/// `ResourceGroup` — resources that share one tab. It is its id, and the first of that id says the title.
#[derive(Clone, Debug, Eq)]
pub struct ResourceGroup {
    /// `getId`.
    pub id: String,
    /// `getDisplayName`, a translation key.
    pub title: String,
}

impl PartialEq for ResourceGroup {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

/// A `Resource` with its `ResourceContainer`: a tab, and what is shown for it.
#[derive(Clone)]
pub struct ResourceTab {
    /// `getName`, by which it is found and saved. A second of the same name takes the place of the first.
    pub name: String,
    /// `getIcon`.
    pub icon: Texture,
    /// `getDisplayName`, a translation key.
    pub title: String,
    /// `Resources.getGroup`.
    pub group: Option<ResourceGroup>,
    /// `new ResourceContainer(instance, editor)`.
    pub content: UIElement,
}

// ---- what the user chose ----

/// `ResourceTabLayout.Placement` — the side the strip is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum StripSide {
    /// `LEFT`.
    #[default]
    Left,
    /// `RIGHT`.
    Right,
    /// `TOP`.
    Top,
    /// `BOTTOM`.
    Bottom,
}

impl StripSide {
    /// `values()`.
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    /// `isColumn` — the tabs are over each other, and how thick it is is a width.
    pub fn is_column(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    /// `isLeading` — it is before what is shown.
    pub fn is_leading(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }

    /// `styleName`.
    pub fn name(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Top => "top",
            Self::Bottom => "bottom",
        }
    }
}

/// `ResourceTabLayout`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TabLayout {
    /// `placement`.
    #[serde(rename = "placement", deserialize_with = "or_default")]
    pub side: StripSide,
    /// `columnStripWidth`. Zero is as the theme has it.
    #[serde(deserialize_with = "or_default")]
    strip_width: f32,
    /// `rowStripHeight`, for the other two sides.
    #[serde(deserialize_with = "or_default")]
    strip_height: f32,
    /// `order` — the names of the tabs. Those of a group come after it, and those that are not there now keep
    /// their place.
    #[serde(deserialize_with = "or_default")]
    pub order: Vec<String>,
    /// `hidden`.
    #[serde(deserialize_with = "or_default")]
    pub hidden: BTreeSet<String>,
}

impl TabLayout {
    /// `getStripSize` — how thick the user made it on this side, if they did.
    pub fn strip_size(&self) -> Option<f32> {
        let size = if self.side.is_column() {
            self.strip_width
        } else {
            self.strip_height
        };
        (size > 0.0).then_some(size.min(MAX_STRIP_SIZE))
    }

    /// `setStripSize`, and with `None` `clearStripSize`.
    pub fn set_strip_size(&mut self, size: Option<f32>) {
        let size = size.filter(|size| size.is_finite()).unwrap_or(0.0);
        let size = size.clamp(0.0, MAX_STRIP_SIZE);
        if self.side.is_column() {
            self.strip_width = size;
        } else {
            self.strip_height = size;
        }
    }
}

/// `GroupEntry`, and a resource that is in no group — a tab of the strip.
#[derive(Clone)]
struct Slot {
    tab: UIElement,
    group: Option<ResourceGroup>,
    /// The names of what it stands for, in the order of its panel.
    members: Vec<String>,
    /// Which of them was picked last.
    current: Option<String>,
}

impl Slot {
    /// `orderNameOf`.
    fn name(&self) -> String {
        match &self.group {
            Some(group) => format!("{GROUP}{}", group.id),
            None => self.members.first().cloned().unwrap_or_default(),
        }
    }

    fn holds(&self, name: &str) -> bool {
        self.members.iter().any(|member| member == name)
    }
}

/// `TabDrag` — a tab of the strip or a row of a group, by its name in the saved order.
struct TabDrag {
    source: UIElement,
    name: String,
}

/// `RESIZING`.
struct ResizeStrip;

/// Where `at` is among these boxes, which follow each other along x, or along y, and go on in the next line:
/// before the box of that number, and the line to show for it. The nearest decides. `computeDropIndex`.
fn place_among(boxes: &[Area], at: Vec2, is_along_x: bool) -> Option<(usize, Area)> {
    let shown = boxes.iter().enumerate();
    let shown = shown.filter(|(_, area)| area.size().cmpgt(Vec2::ZERO).all());
    let distance = |area: &Area| area.center().distance_squared(at);
    let nearest = shown.min_by(|(_, a), (_, b)| distance(a).total_cmp(&distance(b)));
    let (index, area) = nearest?;
    let away = at - area.center();
    let half = area.size() / 2.0;
    let (flow, cross, reach) = if is_along_x {
        (away.x, away.y, half.y)
    } else {
        (away.y, away.x, half.x)
    };
    let is_after = if cross.abs() > reach {
        cross > 0.0
    } else {
        flow > 0.0
    };
    let line = if is_along_x {
        let x = if is_after { area.max.x } else { area.min.x };
        Area::new(
            Vec2::new(x - LINE / 2.0, area.min.y),
            Vec2::new(LINE, area.size().y),
        )
    } else {
        let y = if is_after { area.max.y } else { area.min.y };
        Area::new(
            Vec2::new(area.min.x, y - LINE / 2.0),
            Vec2::new(area.size().x, LINE),
        )
    };
    Some((index + usize::from(is_after), line))
}

/// Moves something in a list, to before what is at `to` now.
fn move_to<T>(list: &mut Vec<T>, from: usize, to: usize) {
    let moved = list.remove(from);
    let to = if from < to { to - 1 } else { to };
    list.insert(to.min(list.len()), moved);
}

fn area_of(element: &UIElement) -> Area {
    Area::new(element.position(), element.size())
}

/// What a click on a tab does, and pulling it.
type TabAction = Rc<dyn Fn(&ResourceView, &UIElement)>;
type SaveLayout = Rc<dyn Fn(&TabLayout)>;

// ---- the view ----

/// `ResourceView`. A widget.
pub struct ResourceView {
    kit: Toolkit,
    own: Own,
    browser: Rc<dyn Browser>,
    /// `tabView`, a [`TabView`].
    pub tabs: UIElement,
    /// `assetBrowserTab`, which is always there and does not scroll.
    pub browser_tab: UIElement,
    /// `pinnedTabSeparator`.
    pub separator: UIElement,
    /// `tabDropPlaceholder`.
    pub marker: UIElement,
    layout: RefCell<TabLayout>,
    save: SaveLayout,
    resources: RefCell<Vec<(ResourceTab, UIElement)>>,
    slots: RefCell<Vec<Slot>>,
    /// `groupFlyout`, and the id of the group it is of.
    flyout: RefCell<Option<(String, UIElement)>>,
    /// `loadingResources`.
    is_loading: Cell<bool>,
}

impl ResourceView {
    /// `new ResourceView(editor)` — with a strip as it was last. `save` is called when the user changes it.
    pub fn new(
        kit: &Toolkit,
        browser: &Rc<dyn Browser>,
        layout: TabLayout,
        save: impl Fn(&TabLayout) + 'static,
    ) -> Self {
        let tabs = kit.element(TabView::new(kit));
        tabs.layout().height(FULL).flex(Some(1.0));
        if let Some(view) = tabs.widget::<TabView>() {
            view.content.layout().flex(Some(1.0)).padding_all(1.0);
            view.content.style().set_background(Texture::default());
            let layout = view.header.layout();
            layout.padding_horizontal(1.0).padding_vertical(1.0);
            layout.width(STRIP_SIZE).height(STRIP_SIZE);
            view.header
                .style()
                .set_background(texture(skin::RECT_SOLID));
            view.scroller.layout().margin_bottom(0.0);
            // It would be as thick as all of its tabs.
            view.scroller.style().set(P::ADAPTIVE_WIDTH, false);
            view.scroller.style().set(P::ADAPTIVE_HEIGHT, false);
        }
        let separator = kit.part("__resource-view_pinned-tab-separator__");
        separator.style().set_background(texture(skin::T_WHITE));
        let marker = kit.part("__resource-view_tab-placeholder__");
        marker.layout().position_type(Position::Absolute);
        marker.style().set_background(texture(skin::LIGHT_GRAY));
        marker.style().set_z_index(200);
        marker.set_allow_hit_test(false);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            browser: Rc::clone(browser),
            tabs,
            browser_tab: strip_tab(kit, &icon("folder"), "editor.view.assets"),
            separator,
            marker,
            layout: RefCell::new(layout),
            save: Rc::new(save),
            resources: RefCell::default(),
            slots: RefCell::default(),
            flyout: RefCell::default(),
            is_loading: Cell::new(false),
        }
    }

    fn view(&self) -> Option<&TabView> {
        self.tabs.widget()
    }

    /// `tabContainer` — what the tabs are in, but for the one of the files.
    fn strip(&self) -> Option<UIElement> {
        let view = self.view()?.scroller.widget::<ScrollerView>()?;
        Some(view.container.clone())
    }

    /// `getAssetBrowser`.
    pub fn browser(&self) -> &Rc<dyn Browser> {
        &self.browser
    }

    /// `getTabLayout`.
    pub fn layout(&self) -> TabLayout {
        self.layout.borrow().clone()
    }

    fn change_layout(&self, change: impl FnOnce(&mut TabLayout)) {
        change(&mut self.layout.borrow_mut());
        self.save_layout();
    }

    fn save_layout(&self) {
        (self.save)(&self.layout());
    }

    // ---- resources ----

    fn tab_of(&self, name: &str) -> Option<UIElement> {
        let resources = self.resources.borrow();
        let mut resources = resources.iter();
        let found = resources.find(|(resource, _)| resource.name == name);
        found.map(|(_, tab)| tab.clone())
    }

    fn resource(&self, name: &str) -> Option<ResourceTab> {
        let resources = self.resources.borrow();
        let mut resources = resources.iter();
        let found = resources.find(|(resource, _)| resource.name == name);
        found.map(|(resource, _)| resource.clone())
    }

    /// `orderedResources` — the names of all there are, as their tabs are ordered.
    pub fn names(&self) -> Vec<String> {
        let slots = self.slots.borrow();
        slots.iter().flat_map(|slot| slot.members.clone()).collect()
    }

    /// `addResourceInstance`.
    pub fn add(&self, resource: ResourceTab) {
        self.take_out(&resource.name);
        let (Some(own), Some(view), Some(strip)) = (self.own.get(), self.view(), self.strip())
        else {
            return;
        };
        let name = resource.name.clone();
        let tab = match &resource.group {
            Some(_) => self.member_row(&resource),
            None => strip_tab(&self.kit, &resource.icon, &resource.title),
        };
        self.resources
            .borrow_mut()
            .push((resource.clone(), tab.clone()));
        view.add_tab(&tab, &resource.content, None);
        let Some(group) = resource.group else {
            self.make_draggable(&own, &tab, name.clone(), |_, _| {});
            self.slots.borrow_mut().push(Slot {
                tab,
                group: None,
                members: vec![name],
                current: None,
            });
            self.arrange_unless_loading();
            return;
        };
        // The tab of the group is in the strip for it. Its own is in the panel, once that is open.
        tab.remove_self();
        let dragged = name.clone();
        self.make_draggable(&own, &tab, dragged, |view, _| view.close_group());
        let is_known = {
            let mut slots = self.slots.borrow_mut();
            let known = slots
                .iter_mut()
                .find(|slot| slot.group.as_ref() == Some(&group));
            known.map(|slot| slot.members.push(name.clone())).is_some()
        };
        if !is_known {
            let tab = strip_tab(&self.kit, &Texture::default(), &group.title);
            tab.add_class("__resource-view_group-tab__");
            // There is more behind it.
            tab.style().set_overlay(icon("resize_bottom_right"));
            strip.add_child(&tab);
            let id = group.id.clone();
            tab.on(
                EventKind::HoverTooltips,
                method(&own, move |view: &Self, event| {
                    // The pointer is still on the tab when its panel opens, and they would cover that.
                    if view.open_group().as_ref() == Some(&id) {
                        event.tooltips = Some(Vec::new());
                    }
                }),
            );
            let id = group.id.clone();
            self.make_draggable(&own, &tab, format!("{GROUP}{id}"), move |view, _| {
                view.kit.game.play_sound(UISound::button_click());
                view.toggle_group(&id);
            });
            self.slots.borrow_mut().push(Slot {
                tab,
                group: Some(group),
                members: vec![name],
                current: None,
            });
        }
        self.arrange_unless_loading();
    }

    /// `loadResources` — those of a project. What is in front stays there.
    pub fn load(&self, resources: impl IntoIterator<Item = ResourceTab>) {
        self.is_loading.set(true);
        for resource in resources {
            self.add(resource);
        }
        self.is_loading.set(false);
        self.arrange();
    }

    /// `removeResource`. False when there is none of that name.
    pub fn remove(&self, name: &str) -> bool {
        let is_removed = self.take_out(name);
        if is_removed {
            self.arrange();
        }
        is_removed
    }

    fn take_out(&self, name: &str) -> bool {
        let taken = {
            let mut resources = self.resources.borrow_mut();
            let place = resources
                .iter()
                .position(|(resource, _)| resource.name == name);
            place.map(|place| resources.remove(place))
        };
        let (Some((_, tab)), Some(view)) = (taken, self.view()) else {
            return false;
        };
        let mut slots = self.slots.take();
        slots.retain_mut(|slot| {
            slot.members.retain(|member| member != name);
            if slot.members.is_empty() {
                slot.tab.remove_self();
            }
            !slot.members.is_empty()
        });
        self.slots.replace(slots);
        view.remove_tab(&tab);
        true
    }

    /// `clear` — the project was closed. The files stay.
    pub fn clear(&self) {
        self.close_group();
        let names: Vec<_> = self.names();
        for name in names {
            self.take_out(&name);
        }
        if let Some(view) = self.view() {
            view.select_tab(&self.browser_tab);
        }
        self.browser.reset();
    }

    /// `selectResourceInstance`. False when there is none of that name.
    pub fn select(&self, name: &str) -> bool {
        let tab = self.tab_of(name);
        tab.zip(self.view())
            .is_some_and(|(tab, view)| view.select_tab(&tab))
    }

    /// `getSelectedResourceInstance` — the name of the kind in front. `None` for the files.
    pub fn selected(&self) -> Option<String> {
        let selected = self.view()?.selected()?;
        let resources = self.resources.borrow();
        let found = resources.iter().find(|(_, tab)| *tab == selected);
        found.map(|(resource, _)| resource.name.clone())
    }

    /// `onResourceSelected`.
    fn on_select(&self) {
        let selected = self.selected();
        for slot in self.slots.borrow_mut().iter_mut() {
            let own = selected.as_ref().filter(|name| slot.holds(name));
            if own.is_some() {
                slot.current = own.cloned();
            }
        }
        self.paint_groups();
    }

    /// `styleGroupTab` — the tab of a group has the icon of what was picked last in it.
    fn paint_groups(&self) {
        let selected = self.selected();
        for slot in self
            .slots
            .borrow()
            .iter()
            .filter(|slot| slot.group.is_some())
        {
            let hidden = &self.layout.borrow().hidden;
            let is_shown = |name: &&String| !hidden.contains(*name);
            let current = slot.current.as_ref().filter(|name| slot.holds(name));
            let first = slot.members.iter().find(is_shown);
            let shown = current.filter(is_shown).or(first).or(slot.members.first());
            let shown = shown.and_then(|name| self.resource(name));
            let picture = slot.tab.children().into_iter().next_back();
            if let (Some(picture), Some(shown)) = (picture, &shown) {
                picture.style().set_background(shown.icon.clone());
            }
            let titles = [
                slot.group.as_ref().map(|group| &group.title),
                shown.as_ref().map(|s| &s.title),
            ];
            slot.tab
                .style()
                .set_tooltips(titles.into_iter().flatten().cloned().collect());
            if let Some(tab) = slot.tab.widget::<Tab>() {
                tab.set_value(
                    selected.as_ref().is_some_and(|name| slot.holds(name)),
                    false,
                );
            }
        }
    }

    // ---- order ----

    fn arrange_unless_loading(&self) {
        if !self.is_loading.get() {
            self.arrange();
        }
    }

    /// `applyTabLayout` — has the tabs in the saved order, those it does not know after the others, and hides
    /// those that are hidden.
    fn arrange(&self) {
        let layout = self.layout();
        let place = |name: &str| layout.order.iter().position(|other| other == name);
        let rank = |name: &str| place(name).unwrap_or(usize::MAX);
        {
            let mut slots = self.slots.borrow_mut();
            slots.sort_by_key(|slot| rank(&slot.name()));
            for slot in slots.iter_mut() {
                slot.members.sort_by_key(|name| rank(name));
            }
        }
        self.show_order();
        for (resource, tab) in self.resources.borrow().iter() {
            set_displayed(tab, !layout.hidden.contains(&resource.name));
        }
        let mut open_is_gone = false;
        for slot in self.slots.borrow().iter() {
            let is_shown = slot
                .members
                .iter()
                .any(|name| !layout.hidden.contains(name));
            set_displayed(&slot.tab, is_shown);
            open_is_gone |= !is_shown
                && slot.group.as_ref().map(|group| &group.id) == self.open_group().as_ref();
        }
        if open_is_gone {
            self.close_group();
        }
        // `selectFallbackTab`. What is in front has a tab to go away from.
        if self
            .selected()
            .is_some_and(|name| layout.hidden.contains(&name))
        {
            let next = self
                .names()
                .into_iter()
                .find(|name| !layout.hidden.contains(name));
            let is_selected = next.is_some_and(|name| self.select(&name));
            if let Some(view) = self.view().filter(|_| !is_selected) {
                view.select_tab(&self.browser_tab);
            }
        }
        self.paint_groups();
    }

    /// Puts the elements in the order of the slots.
    fn show_order(&self) {
        let slots = self.slots.borrow().clone();
        if let Some(strip) = self.strip() {
            let tabs: Vec<_> = slots.iter().map(|slot| slot.tab.clone()).collect();
            strip.reorder_children(&tabs);
        }
        if let Some((id, panel)) = &*self.flyout.borrow() {
            let slot = slots
                .iter()
                .find(|slot| slot.group.as_ref().is_some_and(|g| g.id == *id));
            let members = slot.map_or(&[][..], |slot| &slot.members);
            let rows: Vec<_> = members
                .iter()
                .filter_map(|name| self.tab_of(name))
                .collect();
            for gone in panel.children().iter().filter(|row| !rows.contains(row)) {
                panel.remove_child(gone);
            }
            for row in &rows {
                panel.add_child(row);
            }
            panel.reorder_children(&rows);
        }
    }

    /// `captureTabOrder` — remembers the order the slots are in now.
    fn remember_order(&self) {
        let mut order = Vec::new();
        for slot in self.slots.borrow().iter() {
            order.push(slot.name());
            if slot.group.is_some() {
                order.extend(slot.members.iter().cloned());
            }
        }
        // Those of another project keep theirs, behind.
        let old = self.layout().order.into_iter();
        let absent: Vec<_> = old.filter(|name| !order.contains(name)).collect();
        order.extend(absent);
        self.change_layout(|layout| layout.order = order);
    }

    /// `isResourceHidden`.
    pub fn is_hidden(&self, name: &str) -> bool {
        self.layout.borrow().hidden.contains(name)
    }

    /// `setResourceHidden` — takes a tab out of the strip, or puts it back where it was.
    pub fn set_hidden(&self, name: &str, is_hidden: bool) {
        self.change_layout(|layout| {
            if is_hidden {
                layout.hidden.insert(name.to_owned());
            } else {
                layout.hidden.remove(name);
            }
        });
        self.arrange();
    }

    // ---- side and size ----

    /// `setPlacement`.
    pub fn set_side(&self, side: StripSide) {
        self.change_layout(|layout| layout.side = side);
        self.apply_side();
    }

    /// `fitStripSize` — as thick as the theme has it again.
    pub fn fit_strip(&self) {
        self.change_layout(|layout| layout.set_strip_size(None));
        self.apply_side();
    }

    /// `resetTabLayout`.
    pub fn reset_layout(&self) {
        self.change_layout(|layout| *layout = TabLayout::default());
        self.apply_side();
        self.arrange();
    }

    /// `applyPlacement` and `applyStripSize`. Over any stylesheet, for it is what the user picked.
    fn apply_side(&self) {
        let (Some(own), Some(view), Some(strip)) = (self.own.get(), self.view(), self.strip())
        else {
            return;
        };
        let layout = self.layout();
        let (side, is_column) = (layout.side, layout.side.is_column());
        for other in StripSide::ALL {
            let class = format!("__resource-view_placement-{}__", other.name());
            if other == side {
                own.add_class(&class);
            } else {
                own.remove_class(&class);
            }
        }
        let important = |element: &UIElement| element.layout().at(StyleOrigin::Important);
        // The page comes before the strip in it.
        important(&self.tabs).flex_direction(match side {
            StripSide::Left => FlexDirection::RowReverse,
            StripSide::Right => FlexDirection::Row,
            StripSide::Top => FlexDirection::ColumnReverse,
            StripSide::Bottom => FlexDirection::Column,
        });
        let (along, across, least, other_least) = if is_column {
            (P::HEIGHT, P::WIDTH, P::MIN_WIDTH, P::MIN_HEIGHT)
        } else {
            (P::WIDTH, P::HEIGHT, P::MIN_HEIGHT, P::MIN_WIDTH)
        };
        let header = important(&view.header);
        let flow = if is_column {
            FlexDirection::Column
        } else {
            FlexDirection::Row
        };
        header.flex_direction(flow);
        header.set(along, FULL);
        header.unset(across);
        header.unset(least);
        header.unset(other_least);
        if let Some(size) = layout.strip_size() {
            header.set(across, Length::Px(size));
        }
        let line = important(&self.separator);
        line.set(across, FULL);
        line.set(along, Length::Px(1.0));
        let (before, beside) = if is_column { (1.0, 0.0) } else { (0.0, 1.0) };
        line.margin_vertical(before).margin_horizontal(beside);
        // The tabs go across the strip, and on in the next line.
        let scroller = important(&view.scroller);
        scroller.flex(Some(1.0));
        let container = important(&strip);
        container.flex_wrap(FlexWrap::Wrap);
        container.flex_direction(if is_column {
            FlexDirection::Row
        } else {
            FlexDirection::Column
        });
        // Not as important: the scroller has a height of its own for what is in it, and takes it away.
        for part in [view.scroller.layout(), strip.layout()] {
            part.set(across, FULL);
            part.set(along, Length::Auto);
        }
        self.fit_container();
        let mode = if is_column {
            ScrollerMode::Vertical
        } else {
            ScrollerMode::Horizontal
        };
        let style = view.scroller.style().at(StyleOrigin::Important);
        style.set(P::SCROLLER_VIEW_MODE, mode);
        style.set(P::SCROLLER_VERTICAL_DISPLAY, ScrollDisplay::Never);
        style.set(P::SCROLLER_HORIZONTAL_DISPLAY, ScrollDisplay::Never);
    }

    /// A row of tabs goes on in the next column where the strip ends. It is told where that is, for a share of
    /// a height that comes from the room there is counts as none.
    fn fit_container(&self) {
        let (Some(view), Some(strip)) = (self.view(), self.strip()) else {
            return;
        };
        if self.layout.borrow().side.is_column() {
            return;
        }
        let height = view.header.content_size().y;
        if height > 0.0 {
            strip.layout().height(height);
        }
    }

    /// `getMinimumStripSize` — as thick as the thickest tab and what the theme puts around it. Zero before
    /// there is a layout.
    fn least_size(&self) -> f32 {
        let Some(view) = self.view() else {
            return 0.0;
        };
        let is_column = self.layout.borrow().side.is_column();
        let both = |rect: taffy::Rect<f32>| {
            if is_column {
                rect.left + rect.right
            } else {
                rect.top + rect.bottom
            }
        };
        let thickness = |tab: &UIElement| {
            let size = if is_column {
                tab.size().x
            } else {
                tab.size().y
            };
            // One that is hidden has none.
            if size > 0.0 {
                size + both(tab.computed_layout().margin)
            } else {
                0.0
            }
        };
        let slots = self.slots.borrow();
        let tabs = slots
            .iter()
            .map(|slot| &slot.tab)
            .chain([&self.browser_tab]);
        let thickest = tabs.map(thickness).fold(0.0, f32::max);
        let header = view.header.computed_layout();
        if thickest > 0.0 {
            thickest + both(header.padding) + both(header.border)
        } else {
            0.0
        }
    }

    /// `screenTick`.
    fn on_tick(&self) {
        self.browser.tick();
        // `updateStripMinimum`. Another theme may have larger tabs.
        let least = self.least_size();
        if let Some(view) = self.view().filter(|_| least > 0.0) {
            let header = view.header.layout().at(StyleOrigin::Important);
            if self.layout.borrow().side.is_column() {
                header.min_width(least);
            } else {
                header.min_height(least);
            }
        }
        self.place_flyout();
    }

    /// `isOverResizeHandle` — whether a point of the UI is on the edge between the strip and the rest.
    pub fn is_over_edge(&self, point: Vec2) -> bool {
        let (Some(own), Some(view)) = (self.own.get(), self.view()) else {
            return false;
        };
        let at = own.to_local(point);
        let (all, strip) = (area_of(&own), area_of(&view.header));
        let side = self.layout.borrow().side;
        let (at, edge) = match side {
            StripSide::Left => (at.x, strip.max.x),
            StripSide::Right => (at.x, strip.min.x),
            StripSide::Top => (at.y, strip.max.y),
            StripSide::Bottom => (at.y, strip.min.y),
        };
        let away = if side.is_leading() {
            at - edge
        } else {
            edge - at
        };
        all.contains(own.to_local(point)) && (-GRAB.0..=GRAB.1).contains(&away)
    }

    /// `getResizeIcon` — to show at the pointer while it is there, and its size.
    pub fn resize_icon(&self) -> (Texture, Vec2) {
        if self.layout.borrow().side.is_column() {
            ResizeHandle::Right.icon()
        } else {
            ResizeHandle::Bottom.icon()
        }
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button == 0 && self.is_over_edge(event.position) {
            let (picture, size) = self.resize_icon();
            let drag = Drag::new(ResizeStrip, picture).sized(size);
            event.current.start_drag(drag);
            // It is no press on the tab that is there.
            event.stop_propagation();
        }
    }

    /// `onResizeDragUpdate`.
    fn on_resize(&self, event: &mut UIEvent) {
        if event
            .drag
            .as_ref()
            .and_then(Drag::object::<ResizeStrip>)
            .is_none()
        {
            return;
        }
        let all = area_of(&self.tabs);
        let at = event.current.to_local(event.position);
        let size = match self.layout.borrow().side {
            StripSide::Left => at.x - all.min.x,
            StripSide::Right => all.max.x - at.x,
            StripSide::Top => at.y - all.min.y,
            StripSide::Bottom => all.max.y - at.y,
        };
        let size = size.max(self.least_size()).max(1.0);
        self.layout.borrow_mut().set_strip_size(Some(size));
        self.apply_side();
    }

    // ---- dragging tabs ----

    /// `makeTabDraggable` and `makeMemberDraggable`. `click` is for one that is not dragged.
    fn make_draggable(
        &self,
        own: &UIElement,
        tab: &UIElement,
        name: String,
        click: impl Fn(&Self, &UIElement) + 'static,
    ) {
        let with = |run: TabAction| {
            let own = own.downgrade();
            move |tab: &UIElement| {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    run(view, tab);
                }
            }
        };
        let pull = move |view: &Self, tab: &UIElement| view.start_drag(tab, &name);
        on_press(tab, with(Rc::new(click)), with(Rc::new(pull)));
        tab.on(
            EventKind::DragEnd,
            method(own, |view: &Self, _| {
                view.marker.remove_self();
                view.arrange();
            }),
        );
    }

    fn start_drag(&self, tab: &UIElement, name: &str) {
        let Some(own) = self.own.get() else {
            return;
        };
        let is_row = self
            .flyout
            .borrow()
            .as_ref()
            .is_some_and(|(_, panel)| panel.is_ancestor_of(tab));
        if !is_row {
            self.close_group();
        }
        // Square, whatever the theme makes of tabs.
        let side = tab.size().min_element();
        let drag = TabDrag {
            source: own,
            name: name.to_owned(),
        };
        let picture = tab
            .children()
            .into_iter()
            .find(|part| part.style().background() != Texture::default());
        let picture =
            picture.map_or_else(|| texture(skin::T_WHITE), |part| part.style().background());
        if tab.start_drag(Drag::new(drag, picture).sized(Vec2::splat(side))) {
            set_displayed(tab, false);
        }
    }

    /// `ownTabDrag` — what of this view an event drags.
    fn dragged(&self, event: &UIEvent) -> Option<String> {
        let drag = event.drag.as_ref()?.object::<TabDrag>()?;
        (Some(&drag.source) == self.own.get().as_ref()).then(|| drag.name.clone())
    }

    /// Where what is dragged would go in the strip, or in the panel of its group.
    fn place_of(&self, name: &str, at: Vec2) -> Option<(usize, Area)> {
        let slots = self.slots.borrow();
        if slots.iter().any(|slot| slot.name() == name) {
            let boxes: Vec<_> = slots.iter().map(|slot| area_of(&slot.tab)).collect();
            return place_among(&boxes, at, self.layout.borrow().side.is_column());
        }
        let slot = slots.iter().find(|slot| slot.holds(name))?;
        let rows = slot.members.iter().filter_map(|name| self.tab_of(name));
        let boxes: Vec<_> = rows.map(|row| area_of(&row)).collect();
        place_among(&boxes, at, false)
    }

    /// `showDropPlaceholder`, for the strip and for the panel: `event` is one of what is dragged over it.
    fn on_drag(&self, event: &mut UIEvent, is_panel: bool) {
        let Some(name) = self
            .dragged(event)
            .filter(|name| self.goes_into(name, is_panel))
        else {
            return;
        };
        let Some(ui) = event.current.ui() else {
            return;
        };
        let place = self.place_of(&name, event.current.to_local(event.position));
        if let Some((_, line)) = place {
            let root = ui.root();
            root.add_child(&self.marker);
            let corner = line.min - root.position();
            let layout = self.marker.layout();
            layout.left(corner.x).top(corner.y);
            layout.width(line.size().x).height(line.size().y);
        }
    }

    /// Whether it is a row of the panel, or a tab of the strip.
    fn goes_into(&self, name: &str, is_panel: bool) -> bool {
        let slots = self.slots.borrow();
        let is_tab = slots.iter().any(|slot| slot.name() == name);
        is_tab != is_panel
    }

    /// `onStripDragPerform` and `GroupFlyout.onDragPerform`.
    fn on_drop(&self, event: &mut UIEvent, is_panel: bool) {
        let Some(name) = self
            .dragged(event)
            .filter(|name| self.goes_into(name, is_panel))
        else {
            return;
        };
        let place = self.place_of(&name, event.current.to_local(event.position));
        if let Some((to, _)) = place {
            self.move_tab(&name, to);
        }
        event.stop_propagation();
    }

    /// `moveTabTo` — to before the tab, or the row of its group, that is at `to` now. `name` is that of a
    /// resource, or `group:` and that of a group.
    pub fn move_tab(&self, name: &str, to: usize) {
        {
            let mut slots = self.slots.borrow_mut();
            if let Some(from) = slots.iter().position(|slot| slot.name() == name) {
                move_to(&mut slots, from, to);
            } else if let Some(slot) = slots.iter_mut().find(|slot| slot.holds(name))
                && let Some(from) = slot.members.iter().position(|member| member == name)
            {
                move_to(&mut slot.members, from, to);
            } else {
                return;
            }
        }
        self.remember_order();
        self.arrange();
    }

    // ---- groups ----

    /// `getOpenGroup` — the id of the group whose panel is open.
    pub fn open_group(&self) -> Option<String> {
        self.flyout.borrow().as_ref().map(|(id, _)| id.clone())
    }

    fn slot_of_group(&self, id: &str) -> Option<Slot> {
        let slots = self.slots.borrow();
        let mut slots = slots.iter();
        slots
            .find(|slot| slot.group.as_ref().is_some_and(|group| group.id == id))
            .cloned()
    }

    /// `toggleGroup`.
    pub fn toggle_group(&self, id: &str) {
        if self.open_group().as_deref() == Some(id) {
            self.close_group();
        } else {
            self.show_group(id);
        }
    }

    /// `openGroup` — opens a panel beside the tab of a group, with a row for each resource in it. False when
    /// there is no such group, or it is hidden.
    pub fn show_group(&self, id: &str) -> bool {
        self.close_group();
        let is_shown = |slot: &Slot| slot.members.iter().any(|name| !self.is_hidden(name));
        let slot = self.slot_of_group(id).filter(is_shown);
        let (Some(_), Some(own)) = (slot, self.own.get()) else {
            return false;
        };
        let Some(ui) = own.ui() else {
            return false;
        };
        let panel = self.kit.part("__resource-view_group-flyout__");
        let layout = panel.layout();
        layout.padding_all(2.0).gap_all(1.0).min_width(80.0);
        layout.position_type(Position::Absolute);
        panel.style().set_background(texture(skin::RECT_SOLID));
        panel.style().set_z_index(100);
        panel.set_enforce_focus(method(&own, |view: &Self, event| {
            let open = view.open_group().and_then(|id| view.slot_of_group(&id));
            // A click on its tab closes it anyway.
            let is_on_tab = open.is_some_and(|slot| slot.tab.is_self_or_child_hovered());
            let is_open = view
                .flyout
                .borrow()
                .as_ref()
                .is_some_and(|(_, p)| *p == event.current);
            if is_open && !is_on_tab {
                view.close_group();
            }
        }));
        for kind in [EventKind::DragEnter, EventKind::DragUpdate] {
            panel.on_capture(
                kind,
                method(&own, |view: &Self, event| view.on_drag(event, true)),
            );
        }
        panel.on(
            EventKind::DragPerform,
            method(&own, |view: &Self, event| view.on_drop(event, true)),
        );
        panel.on(
            EventKind::LayoutChanged,
            method(&own, |view: &Self, _| view.place_flyout()),
        );
        self.flyout.replace(Some((id.to_owned(), panel.clone())));
        self.show_order();
        ui.root().add_child(&panel);
        panel.focus();
        true
    }

    /// `closeGroupFlyout`.
    pub fn close_group(&self) {
        // The rows are the tabs of the resources, and stay.
        if let Some((_, panel)) = self.flyout.take() {
            panel.clear_children();
            panel.remove_self();
        }
    }

    /// `GroupFlyout.place` — beside the tab, and on the screen.
    fn place_flyout(&self) {
        let open = self.flyout.borrow().clone();
        let Some((id, panel)) = open else {
            return;
        };
        let (Some(slot), Some(around)) = (self.slot_of_group(&id), panel.parent()) else {
            return;
        };
        let (tab, size) = (area_of(&slot.tab), panel.size());
        let at = match self.layout.borrow().side {
            StripSide::Left => Vec2::new(tab.max.x, tab.min.y),
            StripSide::Right => Vec2::new(tab.min.x - size.x, tab.min.y),
            StripSide::Top => Vec2::new(tab.min.x, tab.max.y),
            StripSide::Bottom => Vec2::new(tab.min.x, tab.min.y - size.y),
        };
        let screen = area_of(&around);
        let at = at.min(screen.max - size).max(screen.min) - screen.min;
        panel.layout().left(at.x.round()).top(at.y.round());
    }

    /// `createMemberTab` — a row with icon and name.
    fn member_row(&self, resource: &ResourceTab) -> UIElement {
        let row = self.kit.element(Tab::new(&self.kit));
        row.add_class("__resource-view_group-member__");
        skin_tab(&row);
        let layout = row.layout();
        layout.width(FULL).height(16.0).gap_all(3.0);
        layout.padding_all(2.0).padding_right(4.0);
        layout.align_items(Some(AlignItems::Center));
        if let Some(tab) = row.widget::<Tab>() {
            tab.set_text(resource.title.as_str());
            tab.text.style().set(P::HORIZONTAL_ALIGN, Horizontal::Left);
        }
        let picture = self.kit.element(Plain);
        picture
            .layout()
            .width(12.0)
            .height(12.0)
            .flex_shrink(Some(0.0));
        picture.style().set_background(resource.icon.clone());
        row.add_child_at(&picture, 0);
        row
    }

    // ---- the menu ----

    /// `createStripMenu`.
    pub(super) fn strip_menu(&self) -> MenuBuilder {
        let mut menu = MenuBuilder::default();
        let Some(own) = self.own.get().map(|own| own.downgrade()) else {
            return menu;
        };
        let run = |action: Rc<dyn Fn(&Self)>| {
            let own = own.clone();
            move || {
                let own = own.upgrade();
                if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                    action(view);
                }
            }
        };
        let layout = self.layout();
        let tick = |kind: &str, is_on: bool| {
            icon(&format!(
                "{kind}_{}",
                if is_on { "marked" } else { "blank" }
            ))
        };
        menu.branch((icon("page_fit"), "editor.resources.placement"), |menu| {
            for side in StripSide::ALL {
                let name = format!("editor.resources.placement.{}", side.name());
                let mark = tick("radiobox", side == layout.side);
                menu.leaf(
                    (mark, name.as_str()),
                    run(Rc::new(move |view| view.set_side(side))),
                );
            }
        });
        let resources = self
            .names()
            .into_iter()
            .filter_map(|name| self.resource(&name));
        let resources: Vec<_> = resources.collect();
        if !resources.is_empty() {
            menu.branch((icon("eye"), "editor.resources.visible_tabs"), |menu| {
                for resource in &resources {
                    let (name, is_hidden) = (resource.name.clone(), self.is_hidden(&resource.name));
                    let toggle = run(Rc::new(move |view| view.set_hidden(&name, !is_hidden)));
                    menu.leaf(
                        (tick("checkbox", !is_hidden), resource.title.as_str()),
                        toggle,
                    );
                }
            });
        }
        menu.cross_line();
        let fit = run(Rc::new(Self::fit_strip));
        menu.leaf(
            (icon("collapse_horizontal"), "editor.resources.fit_strip"),
            fit,
        );
        let reset = run(Rc::new(Self::reset_layout));
        menu.leaf((icon("replay"), "editor.resources.reset_layout"), reset);
        menu
    }
}

/// `tabStyle` of both kinds of tab.
fn skin_tab(tab: &UIElement) {
    let style = tab.style();
    style.set(P::BASE_BACKGROUND, Texture::default());
    style.set(P::HOVER_BACKGROUND, texture(skin::RECT_RD_T));
    style.set(P::PRESSED_BACKGROUND, texture(skin::RECT_RD_T));
}

/// `createTab` — a square with a picture.
fn strip_tab(kit: &Toolkit, picture: &Texture, title: &str) -> UIElement {
    let tab = kit.element(Tab::new(kit));
    skin_tab(&tab);
    let layout = tab.layout();
    layout
        .width(14.0)
        .height(14.0)
        .padding_all(1.0)
        .margin_all(1.0);
    tab.style().set_tooltips(vec![title.to_owned()]);
    if let Some(widget) = tab.widget::<Tab>() {
        set_displayed(&widget.text, false);
        if let Some(text) = widget.text.widget::<TextElement>() {
            text.set_text("");
        }
    }
    let part = kit.element(Plain);
    part.layout().width(FULL).height(FULL);
    part.style().set_background(picture.clone());
    tab.add_child(&part);
    tab
}

impl Widget for ResourceView {
    fn element_name(&self) -> &str {
        "resource-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.add_class("__resource-view__");
        element.layout().flex_direction(FlexDirection::Row);
        element.add_child(&self.tabs);
        let Some(view) = self.view() else {
            return;
        };
        view.add_tab(&self.browser_tab, &self.browser.element(&self.kit), None);
        // Out of what scrolls. A tab view does not mind where its tabs are.
        view.header.add_child_at(&self.browser_tab, 0);
        view.header.add_child_at(&self.separator, 1);
        let own = element.downgrade();
        view.on_select(move |_| {
            let own = own.upgrade();
            if let Some(view) = own.as_ref().and_then(UIElement::widget::<Self>) {
                view.on_select();
            }
        });
        element.on_capture(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on(
            EventKind::DragSourceUpdate,
            method(element, Self::on_resize),
        );
        element.on(
            EventKind::DragEnd,
            method(element, |own: &Self, event| {
                if event
                    .drag
                    .as_ref()
                    .and_then(Drag::object::<ResizeStrip>)
                    .is_some()
                {
                    own.save_layout();
                }
            }),
        );
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| own.on_tick()),
        );
        // The panel is in the root of the UI, and would stay there.
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| own.close_group()),
        );
        view.header.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.button == 1
                    && let Some(ui) = event.current.ui()
                {
                    Menu::open(&own.kit, &ui, &own.strip_menu().build(), event.position);
                }
            }),
        );
        view.header.on(
            EventKind::LayoutChanged,
            method(element, |own: &Self, _| own.fit_container()),
        );
        for kind in [EventKind::DragEnter, EventKind::DragUpdate] {
            let listener = method(element, |own: &Self, event| own.on_drag(event, false));
            view.header.on_capture(kind, listener);
        }
        view.header.on(
            EventKind::DragPerform,
            method(element, |own: &Self, event| own.on_drop(event, false)),
        );
        self.apply_side();
        self.arrange();
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::area::tests::entries;
    use super::*;
    use crate::gui::ui::elements::fixture::{Bench, click, drag, of};
    use crate::gui::ui::widget::ModularUI;

    /// What a browser was told.
    #[derive(Default)]
    struct Files {
        ticks: Cell<usize>,
        resets: Cell<usize>,
    }

    impl Browser for Files {
        fn element(&self, kit: &Toolkit) -> UIElement {
            let element = kit.element(Plain);
            element.set_id("files");
            element
        }

        fn reset(&self) {
            self.resets.set(self.resets.get() + 1);
        }

        fn tick(&self) {
            self.ticks.set(self.ticks.get() + 1);
        }
    }

    struct Fixture {
        bench: Bench,
        ui: ModularUI,
        element: UIElement,
        browser: Rc<Files>,
        saved: Rc<RefCell<Vec<TabLayout>>>,
    }

    impl Fixture {
        /// A view of 300 by 200 without any resources.
        fn new(layout: TabLayout) -> Self {
            let bench = Bench::new();
            let browser = Rc::new(Files::default());
            let saved: Rc<RefCell<Vec<TabLayout>>> = Rc::default();
            let log = Rc::clone(&saved);
            let as_browser: Rc<dyn Browser> = browser.clone();
            let save = move |layout: &TabLayout| log.borrow_mut().push(layout.clone());
            let view = ResourceView::new(&bench.tools, &as_browser, layout, save);
            let element = bench.tools.element(view);
            element.layout().width(FULL).height(FULL);
            let root = bench.kit.element("root", "width: 100%; height: 100%");
            root.add_child(&element);
            let ui = bench.kit.run(&root, 300, 200, "");
            Self {
                bench,
                ui,
                element,
                browser,
                saved,
            }
        }

        fn view(&self) -> &ResourceView {
            of(&self.element)
        }

        /// `name`, or `name@group`.
        fn load(&self, names: &[&str]) {
            let tab = |name: &&str| {
                let (name, group) = name
                    .split_once('@')
                    .map_or((*name, None), |(n, g)| (n, Some(g)));
                ResourceTab {
                    name: name.to_owned(),
                    icon: icon("file"),
                    title: format!("title.{name}"),
                    group: group.map(|id| ResourceGroup {
                        id: id.to_owned(),
                        title: format!("group.{id}"),
                    }),
                    content: self.bench.kit.element(name, "width: 100%; height: 100%"),
                }
            };
            self.view().load(names.iter().map(tab));
            self.settle();
        }

        fn settle(&self) {
            self.ui.settle();
            self.ui.tick();
            self.ui.settle();
        }

        /// The middle of the tab, or of the row, of that name.
        fn at(&self, name: &str) -> Vec2 {
            self.settle();
            let view = self.view();
            let slot = view
                .slots
                .borrow()
                .iter()
                .find(|slot| slot.name() == name)
                .cloned();
            let tab = slot
                .map(|slot| slot.tab)
                .or_else(|| view.tab_of(name))
                .unwrap();
            assert!(tab.is_displayed(), "{name}");
            tab.position() + tab.size() / 2.0
        }

        fn click(&self, name: &str) {
            let at = self.at(name);
            click(&self.ui, at.x, at.y);
        }

        fn is_shown(&self, id: &str) -> bool {
            self.ui.settle();
            self.ui
                .find(id)
                .is_some_and(|element| element.size().x > 0.0)
        }
    }

    #[test]
    fn the_files_are_there_whatever_is_loaded() {
        let test = Fixture::new(TabLayout::default());
        let view = test.view();
        assert!(test.is_shown("files"));
        assert_eq!((view.names().len(), view.selected()), (0, None));
        test.load(&["color", "texture"]);
        assert!(test.is_shown("files"), "what is in front stays");
        test.click("texture");
        assert!(test.is_shown("texture") && !test.is_shown("files"));
        assert_eq!(view.selected().as_deref(), Some("texture"));
        let ticks = test.browser.ticks.get();
        test.ui.tick();
        assert_eq!(
            test.browser.ticks.get(),
            ticks + 1,
            "it works behind another tab"
        );

        // One of the same name takes its place.
        test.load(&["color"]);
        assert_eq!(view.names(), ["texture", "color"]);
        assert!(view.remove("texture") && !view.remove("texture") && !view.select("texture"));
        view.select("color");
        view.clear();
        assert!(test.is_shown("files") && view.names().is_empty());
        assert_eq!(test.browser.resets.get(), 1);
        let weak = test.element.downgrade();
        drop(test);
        assert!(weak.upgrade().is_none(), "it does not hold itself");
    }

    #[test]
    fn a_strip_is_on_any_side_and_as_thick_as_it_is_dragged() {
        for side in StripSide::ALL {
            let test = Fixture::new(TabLayout {
                side,
                ..TabLayout::default()
            });
            test.load(&["a", "b", "c"]);
            let header = || {
                test.settle();
                test.view().view().unwrap().header.rect()
            };
            let thick = |rect: crate::math::Rect| {
                if side.is_column() {
                    rect.width()
                } else {
                    rect.height()
                }
            };
            let rect = header();
            assert_eq!(thick(rect), 18, "{side:?}");
            let corner = match side {
                StripSide::Left | StripSide::Top => (rect.left, rect.up) == (0, 0),
                StripSide::Right => rect.right == 300,
                StripSide::Bottom => rect.down == 200,
            };
            assert!(corner, "{side:?} {rect:?}");
            // One tab after the other, along the strip.
            let [a, b] = ["a", "b"].map(|name| test.at(name));
            let step = if side.is_column() {
                (b - a).y
            } else {
                (b - a).x
            };
            assert_eq!(step, 16.0, "{side:?}");

            let edge = match side {
                StripSide::Left => Vec2::new(19.0, 150.0),
                StripSide::Right => Vec2::new(281.0, 150.0),
                StripSide::Top => Vec2::new(250.0, 19.0),
                StripSide::Bottom => Vec2::new(250.0, 181.0),
            };
            assert!(test.view().is_over_edge(edge), "{side:?}");
            let inwards =
                (Vec2::new(150.0, 100.0) - edge) * if side.is_column() { Vec2::X } else { Vec2::Y };
            let by = inwards.normalize() * 22.0;
            drag(&test.ui, edge.into(), (edge + by).into());
            assert!((thick(header()) - 41).abs() <= 1, "{side:?} {:?}", header());
            assert_eq!(test.saved.borrow().len(), 1, "once, when it is let go");
            // There is room for two in a line now.
            let [a, b] = ["a", "b"].map(|name| test.at(name));
            let across = if side.is_column() {
                (b - a).x
            } else {
                (b - a).y
            };
            assert_eq!(across, 16.0, "{side:?}");
            // No thinner than its tabs.
            let edge = edge + by;
            drag(
                &test.ui,
                edge.into(),
                (edge - inwards.normalize() * 500.0).into(),
            );
            assert_eq!(thick(header()), 18, "{side:?}");
            test.view().fit_strip();
            assert_eq!(test.view().layout().strip_size(), None);
        }
    }

    #[test]
    fn tabs_are_dragged_into_another_order_that_is_kept() {
        let test = Fixture::new(TabLayout {
            order: ["gone", "c", "a"].map(str::to_owned).to_vec(),
            ..TabLayout::default()
        });
        test.load(&["a", "b", "c"]);
        assert_eq!(
            test.view().names(),
            ["c", "a", "b"],
            "one it does not know is last"
        );
        let (from, to) = (test.at("b"), test.at("c"));
        test.ui.mouse_moved(from);
        test.ui.mouse_pressed(from, 0);
        test.ui.mouse_moved(to - Vec2::new(3.0, 0.0));
        assert!(test.view().marker.parent().is_some());
        test.ui
            .mouse_released(to - Vec2::new(3.0, 0.0), 0, std::time::Instant::now());
        assert_eq!(test.view().names(), ["b", "c", "a"]);
        assert!(test.view().marker.parent().is_none());
        assert!(test.at("b").y < test.at("c").y);
        let order = test.saved.borrow().last().unwrap().order.clone();
        assert_eq!(order, ["b", "c", "a", "gone"]);
        // Let go somewhere else, nothing moves.
        drag(&test.ui, test.at("b").into(), (200.0, 100.0));
        assert_eq!(test.view().names(), ["b", "c", "a"]);
        assert!(test.at("b").y < test.at("c").y);
    }

    #[test]
    fn a_hidden_tab_keeps_its_place() {
        let test = Fixture::new(TabLayout::default());
        let view = test.view();
        test.load(&["a", "b", "c"]);
        view.select("b");
        view.set_hidden("b", true);
        assert!(
            view.is_hidden("b") && test.is_shown("a"),
            "the first there is"
        );
        assert_eq!(view.names(), ["a", "b", "c"]);
        for name in ["a", "c"] {
            view.set_hidden(name, true);
        }
        assert!(test.is_shown("files"));
        let names = entries(view.strip_menu());
        assert_eq!(names[6..9], ["title.a", "title.b", "title.c"]);
        view.set_hidden("b", false);
        test.at("b");
        view.set_side(StripSide::Top);
        view.reset_layout();
        assert_eq!(view.layout(), TabLayout::default());
        assert_eq!(test.saved.borrow().last(), Some(&TabLayout::default()));
        test.at("c");
    }

    #[test]
    fn resources_in_a_group_share_a_tab() {
        let test = Fixture::new(TabLayout::default());
        let view = test.view();
        test.load(&["a", "x@g", "b", "y@g", "z@g"]);
        assert_eq!(view.names(), ["a", "x", "y", "z", "b"]);
        assert_eq!(view.slots.borrow().len(), 3);
        test.click("group:g");
        assert_eq!(view.open_group().as_deref(), Some("g"));
        let (row, tab) = (test.at("x"), test.at("group:g"));
        assert!(
            row.x > tab.x + 7.0 && (row.y - tab.y).abs() < 12.0,
            "beside it"
        );
        test.click("y");
        assert_eq!(
            (view.open_group(), view.selected()),
            (None, Some("y".to_owned()))
        );
        assert!(test.is_shown("y"));
        let group = view.slot_of_group("g").unwrap();
        assert!(of::<Tab>(&group.tab).value());
        assert_eq!(group.tab.style().tooltips(), ["group.g", "title.y"]);

        // Its rows can be moved, and stay in it.
        test.click("group:g");
        let (from, to) = (test.at("z"), test.at("x"));
        drag(&test.ui, from.into(), (to - Vec2::new(0.0, 4.0)).into());
        assert_eq!(view.names(), ["a", "z", "x", "y", "b"]);
        let order = ["a", "group:g", "z", "x", "y", "b"];
        assert_eq!(view.layout().order, order);
        assert!(view.open_group().is_some());
        // A press elsewhere closes it, and one on its tab too.
        click(&test.ui, 250.0, 180.0);
        assert_eq!(view.open_group(), None);
        test.click("group:g");
        test.click("group:g");
        assert_eq!(view.open_group(), None);

        // The tab goes with the last that is shown in it.
        view.show_group("g");
        for name in ["x", "y", "z"] {
            view.set_hidden(name, true);
        }
        assert!(view.open_group().is_none() && !view.show_group("g") && !view.show_group("h"));
        view.set_hidden("x", false);
        assert!(view.show_group("g"));
        for name in ["x", "y", "z"] {
            assert!(view.remove(name));
        }
        assert_eq!(
            (view.slots.borrow().len(), view.names()),
            (2, vec!["a".into(), "b".into()])
        );
        test.load(&["x@g"]);
        view.show_group("g");
        test.element.remove_self();
        assert_eq!(view.open_group(), None, "it is in the root, and goes along");
    }

    #[test]
    fn a_layout_is_read_as_far_as_it_makes_sense() {
        let mut layout = TabLayout {
            side: StripSide::Top,
            ..TabLayout::default()
        };
        layout.set_strip_size(Some(40.0));
        let saved = json!({
            "placement": "TOP",
            "stripWidth": 0.0,
            "stripHeight": 40.0,
            "order": [],
            "hidden": [],
        });
        assert_eq!(json!(layout), saved);
        layout.side = StripSide::Left;
        assert_eq!(layout.strip_size(), None, "that is another axis");
        layout.set_strip_size(Some(f32::NAN));
        assert_eq!(layout.strip_size(), None);
        layout.set_strip_size(Some(1e9));
        assert_eq!(layout.strip_size(), Some(MAX_STRIP_SIZE));
        let broken =
            json!({ "placement": "MIDDLE", "stripWidth": -4, "order": 7, "hidden": ["a"] });
        let read: TabLayout = serde_json::from_value(broken).unwrap();
        assert_eq!((read.side, read.strip_size()), (StripSide::Left, None));
        assert!(read.order.is_empty() && read.hidden.contains("a"));
    }
}
