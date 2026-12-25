//! `Tab`, `TabView` and `SplitView` — boxes that show one of several things, or two side by side.
//!
//! None of them has a way of its own to hold what is in it. A page is an element in a plain box, of
//! which all but one are not displayed; the headers are in a [`ScrollerView`]; and a split view is two
//! boxes in a row whose first has a width in percent, for the solver to do the rest.
//!
//! # Deviations
//!
//! - [`TabView::clear`] forgets which tab is selected. In Java the next one added is then not selected,
//!   for there is one already.
//! - A tab that is not selected any more loses the class `__tab_selected__`, and its page
//!   `__tab_content_selected__`. Java takes away ones that are spelled a little differently.
//! - The selected tab of a file is found by its place among the headers, which is what is saved. Java
//!   compares that with its place in the list.
//! - A tab does not know its view, and `Tab.removeSelf` is [`TabView::remove_tab`].
//! - `onTabSelected` and `onTabUnselected` of a tab are one listener, [`Bindable::on_change`].

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use glam::Vec2;
use serde_json::{Value, json};
use taffy::FlexDirection;

use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, StyleValue, Texture};
use super::super::util::{ResizeHandle, UISound};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget, XmlLoader};
use super::keywords::{Axis, ScrollDisplay, ScrollerMode};
use super::scroll::ScrollerView;
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, set_displayed};
use crate::configurator::core::{
    ConfigNumber, ConfiguratorGroup, Editor, NumberEditor, NumberType,
};
use crate::syncdata::Subscription;
use crate::utils::data::CompoundTag;
use crate::utils::xml::Element;

const FULL: Length = Length::Percent(100.0);

// ---- tabs ----

/// `Tab` — the header of a page. Its value is whether it is selected, which is for its [`TabView`] to
/// change.
pub struct Tab {
    own: Own,
    /// `text`, a [`TextElement`].
    pub text: UIElement,
    is_selected: Bound<bool>,
    is_hovered: Cell<bool>,
}

impl Tab {
    /// `new Tab()`.
    pub fn new(kit: &Toolkit) -> Self {
        let text = kit.caption(TextElement::label(kit), "__tab_text__");
        if let Some(label) = text.widget::<TextElement>() {
            label.set_text(Text::default());
        }
        Self {
            own: Own::default(),
            text,
            is_selected: Bound::new(false),
            is_hovered: Cell::new(false),
        }
    }

    /// `setText`.
    pub fn set_text(&self, text: impl Into<Text>) -> &Self {
        if let Some(label) = self.text.widget::<TextElement>() {
            label.set_text(text);
        }
        self
    }

    /// `drawBackgroundAdditional` — what to draw over all of it.
    pub fn texture(&self) -> Texture {
        let texture = if self.value() {
            P::PRESSED_BACKGROUND
        } else if self.is_hovered.get() {
            P::HOVER_BACKGROUND
        } else {
            P::BASE_BACKGROUND
        };
        let own = self.own.get();
        own.map_or(Texture::default(), |own| own.texture(texture))
    }
}

impl Bindable for Tab {
    type Value = bool;

    fn bound(&self) -> &Bound<bool> {
        &self.is_selected
    }

    /// `setSelected`.
    fn set_value(&self, is_selected: bool, notify: bool) {
        if !self.is_selected.replace(is_selected) {
            return;
        }
        if let Some(own) = self.own.get() {
            for class in ["__tab_selected__", "__selected__"] {
                if is_selected {
                    own.add_class(class);
                } else {
                    own.remove_class(class);
                }
            }
        }
        if notify {
            self.is_selected.notify();
        }
    }
}

impl Widget for Tab {
    fn element_name(&self) -> &str {
        "tab"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.height(16.0).padding_all(3.0);
        layout.flex_direction(FlexDirection::Row);
        let style = element.style();
        style.set(P::BASE_BACKGROUND, texture(skin::TAB_DARK));
        style.set(P::HOVER_BACKGROUND, texture(skin::TAB_WHITE));
        style.set(P::PRESSED_BACKGROUND, texture(skin::TAB));
        element.add_child(&self.text);
        for (kind, is_over) in [
            (EventKind::MouseEnter, true),
            (EventKind::MouseLeave, false),
        ] {
            let listener = method(element, move |own: &Self, _| own.is_hovered.set(is_over));
            element.on_capture(kind, listener);
        }
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "TabStyle",
            &[
                P::BASE_BACKGROUND,
                P::HOVER_BACKGROUND,
                P::PRESSED_BACKGROUND,
            ],
        )];
        STYLE
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(text) = xml.attribute("text") {
            self.set_text(text);
        }
    }
}

/// An entry of `tabContents`.
struct Page {
    tab: UIElement,
    content: UIElement,
    /// `tabPressListener`.
    press: Subscription,
}

type SelectListener = Rc<dyn Fn(&UIElement)>;

/// `TabView` — pages, of which the one is shown whose tab was clicked last.
pub struct TabView {
    kit: Toolkit,
    own: Own,
    /// `tabHeaderContainer` — the strip at the top.
    pub header: UIElement,
    /// `tabScroller` — what the tabs are in, a [`ScrollerView`].
    pub scroller: UIElement,
    /// `tabContentContainer` — what the pages are in.
    pub content: UIElement,
    pages: RefCell<Vec<Page>>,
    /// `selectionHistory`, the latest last. That one is `selectedTab`.
    history: RefCell<Vec<UIElement>>,
    on_select: RefCell<Option<SelectListener>>,
    /// What a file said, until the elements it is about are there. They are loaded after the widget.
    loaded: RefCell<Option<CompoundTag>>,
}

impl TabView {
    /// `new TabView()`.
    pub fn new(kit: &Toolkit) -> Self {
        let scroller = kit.element(ScrollerView::new(kit));
        scroller.add_class("__tab-view_tab_scroller__");
        scroller.layout().width(FULL).margin_bottom(-2.0);
        let style = scroller.style();
        style.set(P::SCROLLER_VIEW_MODE, ScrollerMode::Horizontal);
        style.set(P::SCROLLER_HORIZONTAL_DISPLAY, ScrollDisplay::Never);
        style.set(P::ADAPTIVE_HEIGHT, true);
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.port.style().set_background(Texture::default());
            view.port.layout().padding_all(0.0);
            view.container.layout().flex_direction(FlexDirection::Row);
        }
        let header = kit.part("__tab-view_tab_header_container__");
        header.set_id("tab_header");
        let layout = header.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.padding_horizontal(3.0).width(FULL);
        header.add_child(&scroller);
        let content = kit.part("__tab-view_tab_content_container__");
        content.layout().padding_all(5.0).flex_grow(Some(1.0));
        let border = texture(skin::BORDER_THICK_RT1);
        content.style().set_background(border);
        Self {
            kit: kit.clone(),
            own: Own::default(),
            header,
            scroller,
            content,
            pages: RefCell::default(),
            history: RefCell::default(),
            on_select: RefCell::default(),
            loaded: RefCell::default(),
        }
    }

    /// `tabScroller.viewContainer`.
    fn strip(&self) -> Option<UIElement> {
        let view = self.scroller.widget::<ScrollerView>()?;
        Some(view.container.clone())
    }

    /// `setOnTabSelected`.
    pub fn on_select(&self, listener: impl Fn(&UIElement) + 'static) -> &Self {
        self.on_select.replace(Some(Rc::new(listener)));
        self
    }

    /// `getTabContents().keySet()`, in the order they were added.
    pub fn tabs(&self) -> Vec<UIElement> {
        self.finish_loading();
        let pages = self.pages.borrow();
        pages.iter().map(|page| page.tab.clone()).collect()
    }

    /// `getTabContents().get(tab)`.
    pub fn content_of(&self, tab: &UIElement) -> Option<UIElement> {
        self.finish_loading();
        let pages = self.pages.borrow();
        let page = pages.iter().find(|page| page.tab == *tab)?;
        Some(page.content.clone())
    }

    /// `getSelectedTab`. Any there are, one is.
    pub fn selected(&self) -> Option<UIElement> {
        self.finish_loading();
        self.history.borrow().last().cloned()
    }

    /// `addTab` — `None` is at the end, and so is an index past it. The first one is selected. False
    /// when `tab` is not a [`Tab`], or is one of these already, or `content` is.
    pub fn add_tab(&self, tab: &UIElement, content: &UIElement, index: Option<usize>) -> bool {
        self.finish_loading();
        let is_new = {
            let pages = self.pages.borrow();
            pages
                .iter()
                .all(|page| page.tab != *tab && page.content != *content)
        };
        let index = index.unwrap_or(usize::MAX);
        let Some(strip) = self.strip().filter(|_| is_new) else {
            return false;
        };
        if tab.widget::<Tab>().is_none() || !strip.add_child_at(tab, index) {
            return false;
        }
        if !self.content.add_child_at(content, index) {
            tab.remove_self();
            return false;
        }
        self.register(tab, content);
        if self.selected().is_none() {
            self.select_tab(tab);
        }
        true
    }

    fn register(&self, tab: &UIElement, content: &UIElement) {
        let Some(own) = self.own.get() else {
            return;
        };
        set_displayed(content, false);
        let press = tab.on(
            EventKind::MouseDown,
            method(&own, |own: &Self, event| {
                if event.button == 0 {
                    own.kit.game.play_sound(UISound::button_click());
                    own.select_tab(&event.current);
                }
            }),
        );
        self.pages.borrow_mut().push(Page {
            tab: tab.clone(),
            content: content.clone(),
            press,
        });
    }

    /// `removeTab` — with its page, wherever the tab was moved to. When it was selected, the one that
    /// was before it is again. False when it is not one of these.
    pub fn remove_tab(&self, tab: &UIElement) -> bool {
        self.finish_loading();
        let place = self.pages.borrow().iter().position(|page| page.tab == *tab);
        let Some(place) = place else {
            return false;
        };
        let was_selected = self.selected().as_ref() == Some(tab);
        let mut page = self.pages.borrow_mut().remove(place);
        page.press.unsubscribe();
        page.tab.remove_self();
        page.content.remove_self();
        self.history.borrow_mut().retain(|other| other != tab);
        if let Some(widget) = tab.widget::<Tab>() {
            widget.set_value(false, true);
        }
        if was_selected {
            let first = || self.pages.borrow().first().map(|page| page.tab.clone());
            let next = self.history.borrow_mut().pop();
            if let Some(next) = next.or_else(first) {
                self.select_tab(&next);
            }
        }
        true
    }

    /// `clear`.
    pub fn clear(&self) {
        self.loaded.take();
        self.history.take();
        for mut page in self.pages.take() {
            page.press.unsubscribe();
            page.tab.remove_self();
            page.content.remove_self();
        }
    }

    /// `selectTab`. False when it is not one of these.
    pub fn select_tab(&self, tab: &UIElement) -> bool {
        let Some(content) = self.content_of(tab) else {
            return false;
        };
        let before = self.selected();
        if before.as_ref() == Some(tab) {
            return true;
        }
        // First of all, for the tabs tell that they are selected or not, and who listens may take one
        // away or select another. Then that is what counts.
        {
            let mut history = self.history.borrow_mut();
            history.retain(|other| other != tab);
            history.push(tab.clone());
        }
        let is_still = || self.history.borrow().last() == Some(tab);
        if let Some(before) = before {
            self.show(&before, self.content_of(&before), false);
        }
        if !is_still() {
            return true;
        }
        self.show(tab, Some(content), true);
        if !is_still() {
            return true;
        }
        let listener = self.on_select.borrow().clone();
        if let Some(listener) = listener {
            listener(tab);
        }
        true
    }

    fn show(&self, tab: &UIElement, content: Option<UIElement>, is_shown: bool) {
        if let Some(content) = content {
            set_displayed(&content, is_shown);
            if is_shown {
                content.add_class("__tab_content_selected__");
            } else {
                content.remove_class("__tab_content_selected__");
            }
        }
        if let Some(widget) = tab.widget::<Tab>() {
            widget.set_value(is_shown, true);
        }
    }

    /// `deserializeNBT`, the rest of it. Undoing leaves the elements as they are, and then only what is
    /// selected is news.
    fn finish_loading(&self) {
        let (Some(saved), Some(strip)) = (self.loaded.take(), self.strip()) else {
            return;
        };
        let (tabs, contents) = (strip.children(), self.content.children());
        let index = |value: Option<&Value>| usize::try_from(value?.as_u64()?).ok();
        self.pages.borrow_mut().retain_mut(|page| {
            let is_here = page.tab.parent().is_some() && page.content.parent().is_some();
            if !is_here {
                page.press.unsubscribe();
            }
            is_here
        });
        let known = self.tabs();
        self.history.borrow_mut().retain(|tab| known.contains(tab));
        let is_new = |tab: &UIElement, content: &UIElement| {
            let pages = self.pages.borrow();
            pages
                .iter()
                .all(|page| page.tab != *tab && page.content != *content)
        };
        for entry in saved
            .get("tabs")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let tab = index(entry.get("tab")).and_then(|index| tabs.get(index));
            let content = index(entry.get("content")).and_then(|index| contents.get(index));
            let (Some(tab), Some(content)) = (tab, content) else {
                continue;
            };
            if tab.widget::<Tab>().is_some() && is_new(tab, content) {
                self.register(tab, content);
            }
        }
        let selected = index(saved.get("selected")).and_then(|index| tabs.get(index).cloned());
        let selected = selected.filter(|tab| self.content_of(tab).is_some());
        let selected = selected.or_else(|| self.selected().or(self.tabs().first().cloned()));
        if let Some(selected) = selected {
            // Shown again even when it was already, for its style is what the file said.
            self.history.borrow_mut().retain(|tab| *tab != selected);
            for tab in self.tabs().iter().filter(|tab| **tab != selected) {
                self.show(tab, self.content_of(tab), false);
            }
            self.select_tab(&selected);
        }
    }
}

impl Widget for TabView {
    fn element_name(&self) -> &str {
        "tab-view"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        // The strip is over the edge of the page, and so it is the later of the two.
        element
            .layout()
            .flex_direction(FlexDirection::ColumnReverse);
        element.add_child(&self.content);
        element.add_child(&self.header);
        for kind in [EventKind::UiChanged, EventKind::Tick] {
            element.on(kind, method(element, |own: &Self, _| own.finish_loading()));
        }
    }

    /// Which tab is selected, by its place in the strip. -1 is the first.
    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        let places = self
            .tabs()
            .into_iter()
            .filter_map(|tab| tab.sibling_index());
        let mut places: Vec<_> = places.collect();
        places.sort_unstable();
        let mut candidates = vec![json!(-1)];
        candidates.extend(places.into_iter().map(Value::from));
        let editor = Editor::Selector {
            candidates,
            max_items: 5,
        };
        father.add(row::<Self, i64>(
            element,
            ("TabView.selected", editor),
            -1,
            |own| {
                let place = own.selected().and_then(|tab| tab.sibling_index());
                place
                    .and_then(|place| i64::try_from(place).ok())
                    .unwrap_or(-1)
            },
            |own, place| {
                let tabs = own
                    .strip()
                    .map(|strip| strip.children())
                    .unwrap_or_default();
                let place = usize::try_from(place.max(0)).unwrap_or_default();
                if let Some(tab) = tabs.get(place) {
                    own.select_tab(tab);
                }
            },
        ));
    }

    /// `tabs` — which header belongs to which page, by their places, and `selected`.
    fn save(&self) -> CompoundTag {
        self.finish_loading();
        let strip = self.strip();
        let place = |element: &UIElement, parent: Option<&UIElement>| {
            let index = element.sibling_index();
            index.filter(|_| element.parent().as_ref() == parent)
        };
        let pages = self.pages.borrow();
        let tabs = pages.iter().filter_map(|page| {
            let tab = place(&page.tab, strip.as_ref())?;
            let content = place(&page.content, Some(&self.content))?;
            Some(json!({ "tab": tab, "content": content }))
        });
        let tabs: Vec<_> = tabs.collect();
        let mut saved = CompoundTag::new();
        if !tabs.is_empty() {
            let selected = self.history.borrow();
            let selected = selected.last().and_then(|tab| place(tab, strip.as_ref()));
            saved.insert("tabs".to_owned(), tabs.into());
            let selected = selected.map_or(json!(-1), Value::from);
            saved.insert("selected".to_owned(), selected);
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        self.loaded.replace(Some(saved.clone()));
    }

    /// `<tab>` with a `<tab-content>` in it, which has what the page has.
    fn load_xml_child(&self, _: &UIElement, xml: &Element, loader: &XmlLoader<'_>) -> bool {
        if xml.name == "tab" {
            let tab = self.kit.element(Tab::new(&self.kit));
            tab.load_xml(xml, loader);
            let content = self.kit.element(super::Plain);
            self.add_tab(&tab, &content, None);
            if let Some(xml) = xml.child("tab-content") {
                content.load_xml(xml, loader);
            }
        }
        true
    }
}

// ---- split views ----

/// `DRAGGING`.
struct DragDivider;

/// `SplitView.Horizontal` and `SplitView.Vertical` — two boxes with an edge between them that can be
/// dragged.
pub struct SplitView {
    own: Own,
    axis: Axis,
    /// `first` — the left or the upper one.
    pub first: UIElement,
    /// `second`, which has what is left.
    pub second: UIElement,
    border: Cell<f32>,
    limits: Cell<(f32, f32)>,
}

impl SplitView {
    /// `new SplitView.Horizontal()` and `new SplitView.Vertical()`.
    pub fn new(kit: &Toolkit, axis: Axis) -> Self {
        let first = kit.part("__split_view_first__");
        axis.set_length(&first.layout(), Length::Percent(50.0));
        axis.set_thickness(&first.layout(), FULL);
        let second = kit.part("__split_view_second__");
        second.layout().flex(Some(1.0));
        axis.set_thickness(&second.layout(), FULL);
        Self {
            own: Own::default(),
            axis,
            first,
            second,
            border: Cell::new(2.0),
            limits: Cell::new((5.0, 95.0)),
        }
    }

    /// `first(element)`, `left` and `top` — in place of what was there.
    pub fn set_first(&self, element: &UIElement) -> &Self {
        self.first.clear_children();
        self.first.add_child(element);
        self
    }

    /// `second(element)`, `right` and `bottom`.
    pub fn set_second(&self, element: &UIElement) -> &Self {
        self.second.clear_children();
        self.second.add_child(element);
        self
    }

    /// `setBorderSize` — how far from the edge it can be grabbed.
    pub fn set_border(&self, border: f32) -> &Self {
        self.border.set(border);
        self
    }

    /// `setMinPercentage` and `setMaxPercentage`, for what [`Self::set_percentage`] is told from now on.
    pub fn set_limits(&self, min: f32, max: f32) -> &Self {
        self.limits.set((min, max));
        self
    }

    /// `getPercentage` — how much of it the first one has. 0 when its style says something else.
    pub fn percentage(&self) -> f32 {
        let length = match self.axis {
            Axis::Horizontal => P::WIDTH,
            Axis::Vertical => P::HEIGHT,
        };
        match self.first.read(length) {
            Some(StyleValue::Length(Length::Percent(percent))) => percent,
            _ => 0.0,
        }
    }

    /// `setPercentage`. It is in the style of the first one, and saved there.
    pub fn set_percentage(&self, percentage: f32) -> &Self {
        let (min, max) = self.limits.get();
        let percentage = Length::Percent(percentage.min(max).max(min));
        self.axis.set_length(&self.first.layout(), percentage);
        self
    }

    /// `isDividerActive` and `isHoverDragging` — whether `point` of the UI is on the edge. There is none
    /// next to a box that is hidden.
    pub fn is_divider_at(&self, point: Vec2) -> bool {
        let Some(own) = self.own.get() else {
            return false;
        };
        let at = own.to_local(point) - own.position();
        let edge = self.axis.of(self.first.size());
        let is_across = at.cmpge(Vec2::ZERO).all() && at.cmplt(own.size()).all();
        let is_shown = self.first.is_displayed() && self.second.is_displayed();
        is_shown && is_across && (edge - self.border.get()..edge).contains(&self.axis.of(at))
    }

    /// `getDraggingIcon` — to show at the pointer while it is on the edge, and its size.
    pub fn icon(&self) -> (Texture, Vec2) {
        match self.axis {
            Axis::Horizontal => ResizeHandle::Right.icon(),
            Axis::Vertical => ResizeHandle::Bottom.icon(),
        }
    }

    fn on_drag(&self, event: &mut UIEvent) {
        let drag = event.drag.as_ref().and_then(Drag::object::<DragDivider>);
        let own = &event.current;
        let size = self.axis.of(own.size());
        if drag.is_some() && event.target == *own && size > 0.0 {
            let at = own.to_local(event.position) - own.position();
            self.set_percentage(self.axis.of(at) * 100.0 / size);
        }
    }
}

impl Widget for SplitView {
    fn element_name(&self) -> &str {
        match self.axis {
            Axis::Horizontal => "split-view-horizontal",
            Axis::Vertical => "split-view-vertical",
        }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.width(FULL).height(FULL).flex(Some(1.0));
        layout.flex_direction(self.axis.direction());
        element.add_child(&self.first);
        element.add_child(&self.second);
        element.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.button == 0 && own.is_divider_at(event.position) {
                    let (icon, size) = own.icon();
                    event
                        .current
                        .start_drag(Drag::new(DragDivider, icon).sized(size));
                }
            }),
        );
        element.on(EventKind::DragSourceUpdate, method(element, Self::on_drag));
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        let range = ConfigNumber::range(0.0, 100.0);
        let editor = Editor::Number(NumberEditor::new(NumberType::Float, Some(&range)));
        father.add(row::<Self, f32>(
            element,
            ("percentage", editor),
            50.0,
            Self::percentage,
            |own, percentage| {
                own.set_percentage(percentage);
            },
        ));
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(percentage) = xml.get_as_float("percentage") {
            self.set_percentage(percentage);
        }
    }

    /// `<first>` and `<second>`, which have what an element has.
    fn load_xml_child(&self, _: &UIElement, xml: &Element, loader: &XmlLoader<'_>) -> bool {
        match xml.name.as_str() {
            "first" => self.first.load_xml(xml, loader),
            "second" => self.second.load_xml(xml, loader),
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, click, drag, of};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;

    fn three(bench: &Bench) -> UIElement {
        bench.load(
            r##"<tab-view style="width: 150; height: 80">
                 <tab id="a" text="aa"><tab-content id="page-a"><button id="inner"/></tab-content></tab>
                 <tab id="b" text="bb"/>
                 <button/>
                 <tab id="c" text="cc"><tab-content id="page-c"/></tab>
               </tab-view>"##,
        )
    }

    /// The ids of the tabs that say they are selected, and of the pages that are displayed.
    fn shown(view: &TabView) -> (Vec<String>, usize) {
        let tabs = view.tabs();
        let selected = tabs.iter().filter(|tab| of::<Tab>(tab).value());
        let pages = tabs.iter().filter_map(|tab| view.content_of(tab));
        let displayed = pages.filter(|page| {
            let display = page.style_bag().get_immediate(P::DISPLAY);
            display != Some(StyleValue::Keyword("none"))
        });
        (
            selected.map(|tab| tab.id().to_string()).collect(),
            displayed.count(),
        )
    }

    #[test]
    fn one_page_is_shown_at_a_time() {
        let bench = Bench::new();
        let element = three(&bench);
        let view = of::<TabView>(&element);
        let ui = bench.show(&element);
        assert!(ui.settle());
        assert_eq!(view.tabs().len(), 3, "a button is not a tab");
        assert_eq!(shown(view), (vec!["a".to_owned()], 1));

        // The tabs are next to each other over the page.
        let find = |id: &str| element.find(id).unwrap();
        let (a, b) = (find("a"), find("b"));
        assert_eq!(
            (a.position(), a.size()),
            (Vec2::new(3.0, 0.0), Vec2::new(18.0, 16.0))
        );
        assert_eq!(b.position(), Vec2::new(21.0, 0.0));
        assert_eq!(view.content.position(), Vec2::new(0.0, 14.0));
        assert_eq!(view.content.size(), Vec2::new(150.0, 66.0));
        assert_eq!(find("inner").position(), Vec2::new(5.0, 19.0));

        let picked = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&picked);
        view.on_select(move |tab| log.borrow_mut().push(tab.id().to_string()));
        click(&ui, 25.0, 5.0);
        assert_eq!(shown(view), (vec!["b".to_owned()], 1));
        assert!(!a.has_class("__tab_selected__") && b.has_class("__tab_selected__"));
        assert!(!find("inner").parent().unwrap().is_displayed());
        click(&ui, 25.0, 5.0);
        assert_eq!(picked.take(), ["b"], "it is already");
        assert_eq!(bench.game.sounds.get(), 2);
        assert_eq!(of::<Tab>(&b).texture(), texture(skin::TAB));
        assert_eq!(of::<Tab>(&a).texture(), texture(skin::TAB_DARK));
        ui.mouse_moved(Vec2::new(5.0, 5.0));
        assert_eq!(of::<Tab>(&a).texture(), texture(skin::TAB_WHITE));
    }

    #[test]
    fn closing_a_tab_goes_back_to_the_one_before() {
        let bench = Bench::new();
        let element = three(&bench);
        let view = of::<TabView>(&element);
        let _ui = bench.show(&element);
        let tab = |id: &str| element.find(id).unwrap();
        let (a, b, c) = (tab("a"), tab("b"), tab("c"));
        for tab in [&c, &a, &b] {
            assert!(view.select_tab(tab));
        }
        assert!(view.remove_tab(&b));
        assert_eq!(shown(view), (vec!["a".to_owned()], 1));
        assert!(
            view.remove_tab(&c) && !view.remove_tab(&c),
            "not the selected one"
        );
        assert_eq!(view.selected(), Some(a.clone()));
        assert!(!view.select_tab(&c));
        assert!(view.remove_tab(&a));
        assert_eq!((view.selected(), view.content.children().len()), (None, 0));
        assert!(!of::<Tab>(&a).value());

        let page = || bench.kit.element("", "");
        assert!(!view.add_tab(&page(), &page(), None), "no tab");
        let (first, second) = (page(), page());
        assert!(view.add_tab(&a, &first, Some(7)) && view.add_tab(&b, &second, Some(0)));
        assert!(!view.add_tab(&a, &page(), None) && !view.add_tab(&c, &first, None));
        assert_eq!(view.selected(), Some(a.clone()));
        assert_eq!(
            (b.sibling_index(), second.sibling_index()),
            (Some(0), Some(0))
        );
        view.clear();
        assert_eq!((view.tabs().len(), view.selected()), (0, None));
        assert!(view.add_tab(&b, &second, None));
        assert_eq!(view.selected(), Some(b), "the first again");
    }

    #[test]
    fn who_listens_to_a_tab_may_take_tabs_away() {
        let bench = Bench::new();
        let make = || {
            let element = three(&bench);
            let [a, b, c] = ["a", "b", "c"].map(|id| element.find(id).unwrap());
            (element, a, b, c)
        };
        // One that closes when it is left.
        let (element, a, _, c) = make();
        let (weak, left) = (element.downgrade(), a.clone());
        of::<Tab>(&a).on_change(move |is_selected| {
            if !is_selected && let Some(view) = weak.upgrade() {
                of::<TabView>(&view).remove_tab(&left);
            }
        });
        let view = of::<TabView>(&element);
        assert!(view.select_tab(&c));
        assert_eq!(shown(view), (vec!["c".to_owned()], 1));
        assert_eq!((view.tabs().len(), view.selected()), (2, Some(c)));

        // One that closes as soon as it is selected.
        let (element, _, b, _) = make();
        let (weak, opened) = (element.downgrade(), b.clone());
        of::<Tab>(&b).on_change(move |is_selected| {
            if *is_selected && let Some(view) = weak.upgrade() {
                of::<TabView>(&view).remove_tab(&opened);
            }
        });
        let view = of::<TabView>(&element);
        view.select_tab(&b);
        assert_eq!(shown(view), (vec!["a".to_owned()], 1));
        assert_eq!(view.tabs().len(), 2);
    }

    #[test]
    fn a_tab_view_is_the_same_out_of_a_file() {
        let bench = Bench::new();
        let element = three(&bench);
        let view = of::<TabView>(&element);
        view.select_tab(&element.find("b").unwrap());
        let copy = bench.copy(&element);
        assert_eq!(copy.save(), element.save());
        let copied = of::<TabView>(&copy);
        assert_eq!(shown(copied), (vec!["b".to_owned()], 1));
        assert_eq!(copied.tabs().len(), 3);

        // Without anyone asking first, as when a template is opened.
        let copy = bench.copy(&element);
        let ui = bench.show(&copy);
        let a = copy.find("a").unwrap();
        ui.settle();
        click(&ui, a.position().x + 2.0, 5.0);
        assert_eq!(shown(of::<TabView>(&copy)), (vec!["a".to_owned()], 1));

        // An undo of its own state has the tabs there are.
        let before = element.save_own_state();
        view.select_tab(&element.find("c").unwrap());
        element.load_own_state(&before);
        assert_eq!(shown(view), (vec!["b".to_owned()], 1));
        assert_eq!(view.tabs().len(), 3);
        // A tab has one page, and a page one tab.
        let mut saved = element.save();
        let pairs = [(0, 0), (0, 1), (1, 0), (1, 1)];
        let pairs = pairs.map(|(tab, content)| json!({ "tab": tab, "content": content }));
        saved.insert("tabs".to_owned(), json!(pairs));
        element.load(&saved, &bench.kit.elements);
        assert_eq!(view.tabs().len(), 2);
        element.load(&CompoundTag::new(), &bench.kit.elements);
        assert_eq!((view.tabs().len(), view.selected()), (0, None));
        for broken in [json!([{ "tab": 9, "content": 0 }, 5]), json!("x")] {
            let mut saved = CompoundTag::new();
            saved.insert("tabs".to_owned(), broken);
            saved.insert("selected".to_owned(), json!(-7));
            element.load(&saved, &bench.kit.elements);
            assert_eq!(view.tabs().len(), 0);
        }
    }

    #[test]
    fn a_tab_is_selected_in_the_inspector() {
        let bench = Bench::new();
        let element = three(&bench);
        let mut group = ConfiguratorGroup::default();
        element.as_widget().build_configurator(&element, &mut group);
        let row = group.configurators[0].as_value().unwrap();
        assert_eq!(row.value(), json!(0));
        assert!(row.edit(json!(2)).is_some());
        assert_eq!(shown(of::<TabView>(&element)).0, ["c"]);
        assert!(row.edit(json!(50)).is_none());
        assert!(row.edit(json!(-1)).is_some());
        assert_eq!(shown(of::<TabView>(&element)).0, ["a"]);
    }

    #[test]
    fn a_split_view_is_dragged_by_its_edge() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<split-view-horizontal percentage="25">
                 <first><element id="left" style="flex: 1"/></first>
                 <second><element id="right" style="flex: 1"/></second>
               </split-view-horizontal>"#,
        );
        let split = of::<SplitView>(&element);
        let ui = bench.show(&element);
        let find = |id: &str| element.find(id).unwrap();
        let widths = || {
            (
                find("left").size().x.round(),
                find("right").size().x.round(),
            )
        };
        assert_eq!((split.percentage(), widths()), (25.0, (50.0, 150.0)));

        assert!(split.is_divider_at(Vec2::new(48.0, 50.0)));
        assert!(!split.is_divider_at(Vec2::new(50.0, 50.0)));
        assert!(!split.is_divider_at(Vec2::new(47.0, 50.0)));
        assert!(!split.is_divider_at(Vec2::new(48.0, 100.0)));
        drag(&ui, (30.0, 50.0), (90.0, 50.0));
        assert_eq!(widths().0, 50.0, "not by its middle");
        drag(&ui, (49.0, 50.0), (120.0, 50.0));
        assert_eq!((split.percentage(), widths()), (60.0, (120.0, 80.0)));
        assert_eq!(of::<SplitView>(&bench.copy(&element)).percentage(), 60.0);
        drag(&ui, (119.0, 50.0), (900.0, 50.0));
        assert_eq!(widths(), (190.0, 10.0), "as far as it goes");
        split.set_limits(40.0, 30.0).set_percentage(90.0);
        assert_eq!(split.percentage(), 40.0, "limits the wrong way round");

        set_displayed(&split.second, false);
        ui.settle();
        assert!(!split.is_divider_at(Vec2::new(79.0, 50.0)));
        restyle(&split.first, "width: 30");
        assert_eq!(split.percentage(), 0.0);
    }

    #[test]
    fn a_split_view_goes_down_as_well() {
        let bench = Bench::new();
        let element = bench.load("<split-view-vertical/>");
        let split = of::<SplitView>(&element);
        let (top, bottom) = (bench.kit.element("", ""), bench.kit.element("", ""));
        split.set_first(&bottom).set_first(&top).set_second(&bottom);
        assert_eq!(
            (split.first.children(), split.second.children()),
            (vec![top], vec![bottom])
        );
        let ui = bench.show(&element);
        split.set_border(10.0);
        drag(&ui, (100.0, 41.0), (0.0, 20.0));
        assert_eq!(split.percentage(), 20.0);
        assert_eq!(split.second.position(), Vec2::new(0.0, 20.0));
        assert_ne!(
            split.icon().1,
            SplitView::new(&bench.tools, Axis::Horizontal).icon().1
        );
    }
}
