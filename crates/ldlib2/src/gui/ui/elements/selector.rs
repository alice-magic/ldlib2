//! `Selector` and `SearchComponent` — one of several things, picked from a list that drops down.
//!
//! The two are 600 lines of Java each, of which the list, the picture of what is picked, where the list
//! goes and when it closes are the same. They differ in where the candidates come from: a selector is
//! given them, and a search component finds them, for what is typed into the field it shows while it is
//! open. So a search component is a [`Selector`] with a [`Search`].
//!
//! Candidates are values, [`serde_json::Value`], and not of any type. That is what the configurator has
//! for them too, and [`ConfigSearch`] is `ISearchUI`, less `onResultSelected`, which is
//! [`Bindable::on_change`]. The searching is [`SearchEngine`]'s, on a thread; what it finds is picked up
//! with every tick.
//!
//! # What was dropped
//!
//! `setSearchOnServer`. An [`RpcEvent`](crate::gui::sync::RpcEvent) that returns the candidates is what it
//! takes, but the thread that searches cannot send one. A search that asks a server has to have another way.
//!
//! # Deviations
//!
//! - Both have a view that makes only the rows near its window. In Java a selector makes all of them.
//! - Picking something, and closing, does not search. In Java the text that is then written into the
//!   field starts one, for nobody.
//! - What an earlier search still finds when the next one runs is not among its results.
//! - A press inside the list leaves the field its focus, so that one outside of it closes the list. In
//!   Java the focus is gone, and nothing tells of the next press.
//! - Taking a selector away closes its list, as taking a search component away does.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use glam::Vec2;
use serde_json::{Value, json};
use taffy::{AlignContent, AlignItems, FlexDirection, Position};

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::util::UISound;
use super::super::widget::{EventKind, StyleGroup, UIElement, UIEvent, Widget, XmlLoader};
use super::controls::Button;
use super::range::{Look, RangeBar};
use super::scroll::ScrollerView;
use super::skin::{self, texture};
use super::text::Text;
use super::text_field::TextField;
use super::{
    Bindable, Bound, Own, ReadStyle, Toolkit, method, row, saved_text, set_displayed, watch,
};
use crate::configurator::core::{ConfigSearch, ConfiguratorGroup, Editor};
use crate::utils::data::CompoundTag;
use crate::utils::search::{ResultSink, SearchEngine};
use crate::utils::xml::Element;

const FULL: Length = Length::Percent(100.0);
/// The least width of the list.
const MIN_WIDTH: f32 = 50.0;
/// How far a selector may move without its list closing.
const MAX_DRIFT: f32 = 0.5;

/// `candidateUIProvider` — what a candidate looks like.
type RowMaker = Rc<dyn Fn(&Value) -> UIElement>;
/// What a search found and nobody has picked up. It is on another thread.
type Found = Arc<Mutex<Vec<Value>>>;

/// What a search component has on top.
pub struct Search {
    /// `textField`, a [`TextField`].
    pub field: UIElement,
    config: RefCell<ConfigSearch>,
    engine: RefCell<Option<SearchEngine<Value>>>,
    found: RefCell<Found>,
    /// `isCandidatesDirty`.
    is_stale: Cell<bool>,
}

/// `Selector` and `SearchComponent`. Its value is what is picked, and null when nothing is.
pub struct Selector {
    kit: Toolkit,
    own: Own,
    /// `preview` — shows what is picked.
    pub preview: UIElement,
    /// `dialog` — the list, which is in the root while it is open.
    pub dialog: UIElement,
    /// `listView` — where the candidates are when there are few of them.
    pub list: UIElement,
    /// `scrollerView` — where they are when there are many, a [`ScrollerView`].
    pub scroller: UIElement,
    /// Only a search component has one.
    pub search: Option<Search>,
    candidates: RefCell<Rc<[Value]>>,
    make_row: RefCell<RowMaker>,
    picked: Bound<Value>,
    /// `dialogAnchorX` and `dialogAnchorY` — where it was when the list was put under it.
    anchor: Cell<Vec2>,
    /// `editorCandidates` and `defaultValue`.
    file: RefCell<(Vec<String>, String)>,
}

/// The text of a value.
fn words(value: &Value) -> String {
    let text = value.as_str().map(str::to_owned);
    text.unwrap_or_else(|| value.to_string())
}

/// `updateDialogPosition` of a `Selector` and an `HDRColorConfigurator` — puts `dialog`, which is in the root
/// of the UI or about to be, below `own`, on the screen, and as wide as `own` is seen. What `own` is
/// transformed by does not reach it there.
pub(crate) fn place_below(own: &UIElement, dialog: &UIElement) {
    let Some(ui) = own.ui() else {
        return;
    };
    let root = ui.root();
    let pose = own.local_to_world();
    let corner = |across: f32| {
        let at = own.position() + own.size() * Vec2::new(across, 1.0);
        let seen = pose.transform_point3(at.extend(0.0)).truncate();
        root.to_local(seen) - root.position()
    };
    let (left, right) = (corner(0.0), corner(1.0));
    let screen = Vec2::new(ui.screen().width as f32, ui.screen().height as f32);
    // Not `adapt_position_to_screen`, which would move it back from where this puts it every time.
    let least = -root.position();
    let at = left.min(least + screen - dialog.size()).max(least);
    let layout = dialog.layout();
    layout.left(at.x).top(at.y);
    layout.width((right.x - left.x).min(screen.x).max(MIN_WIDTH));
}

impl Selector {
    /// `new Selector()`.
    pub fn new(kit: &Toolkit) -> Self {
        Self::with(kit, "__selector", None)
    }

    /// `new SearchComponent()`, which finds nothing until [`Self::set_search`].
    pub fn search(kit: &Toolkit) -> Self {
        let field = kit.element(TextField::new(kit));
        field.add_class("__search-component_text-field__");
        field.layout().height(FULL).flex(Some(1.0));
        field.style().set_background(Texture::default());
        field.style().set(P::FOCUS_OVERLAY, Texture::default());
        set_displayed(&field, false);
        let search = Search {
            field,
            config: RefCell::new(ConfigSearch {
                search: Arc::new(|_: &str, _: &ResultSink<'_, Value>| {}),
                default: Value::Null,
                result_text: Rc::new(words),
            }),
            engine: RefCell::default(),
            found: RefCell::default(),
            is_stale: Cell::new(false),
        };
        Self::with(kit, "__search-component", Some(search))
    }

    fn with(kit: &Toolkit, prefix: &str, search: Option<Search>) -> Self {
        let part = |name: &str| kit.part(&format!("{prefix}_{name}__"));
        let preview = part("preview");
        let layout = preview.layout();
        layout.justify_content(Some(AlignContent::Center));
        layout.height(FULL).flex(Some(1.0));
        preview.style().set_overflow_visible(false);

        let list = part("list-view");
        list.layout().padding_all(2.0);
        let scroller = kit.element(ScrollerView::virtual_rows(kit));
        scroller.add_class(&format!("{prefix}_scroller-view__"));
        scroller.layout().flex_grow(Some(1.0));
        if let Some(view) = scroller.widget::<ScrollerView>() {
            view.port.style().set_background(Texture::default());
            view.port.layout().padding_all(2.0);
            for bar in [&view.vertical, &view.horizontal] {
                let look = bar.widget::<RangeBar>().map(|bar| &bar.look);
                if let Some(Look::Scroller { head, tail }) = look {
                    set_displayed(head, false);
                    set_displayed(tail, false);
                }
            }
        }
        let dialog = part("dialog");
        dialog.set_id("selector#dialog");
        dialog.layout().position_type(Position::Absolute);
        dialog.style().set_z_index(1);
        dialog.style().set_background(texture(skin::RECT_DARK));
        dialog.add_child(&list);
        dialog.add_child(&scroller);
        dialog.stop_interaction_events();
        dialog.mark_as_internal();

        let tools = kit.clone();
        let make_row = move |value: &Value| {
            let text: Text = match value {
                Value::Null => "---".into(),
                value => words(value).as_str().into(),
            };
            tools.text_row(text)
        };
        Self {
            kit: kit.clone(),
            own: Own::default(),
            preview,
            dialog,
            list,
            scroller,
            search,
            candidates: RefCell::new(Rc::default()),
            make_row: RefCell::new(Rc::new(make_row)),
            picked: Bound::default(),
            anchor: Cell::default(),
            file: RefCell::default(),
        }
    }

    // ---- candidates ----

    /// `getCandidates`. Of a search component, what it has found for what is in its field.
    pub fn candidates(&self) -> Rc<[Value]> {
        Rc::clone(&self.candidates.borrow())
    }

    /// `setCandidates`.
    pub fn set_candidates(&self, candidates: impl IntoIterator<Item = Value>) -> &Self {
        self.candidates.replace(candidates.into_iter().collect());
        self.refill();
        self
    }

    /// `setCandidateUIProvider` — what a candidate looks like, and what is picked. Null is nothing
    /// picked. Without it, that is its text, as a translation key.
    pub fn set_row(&self, make: impl Fn(&Value) -> UIElement + 'static) -> &Self {
        self.make_row.replace(Rc::new(make));
        self.refill();
        self.show_picked();
        self
    }

    /// `setSearchUI`. Where nothing is picked yet, its default is. False for a selector.
    pub fn set_search(&self, config: ConfigSearch) -> bool {
        let Some(search) = &self.search else {
            return false;
        };
        search.engine.take();
        let default = config.default.clone();
        search.config.replace(config);
        if self.value().is_null() {
            self.set_value(default, false);
        }
        true
    }

    /// `onSearchWordChanged`.
    fn start_search(&self, word: &str) {
        let Some(search) = &self.search else {
            return;
        };
        let found = Found::default();
        search.found.replace(Arc::clone(&found));
        search.is_stale.set(true);
        self.candidates.replace(Rc::default());
        let target = Arc::clone(&search.config.borrow().search);
        let mut engine = SearchEngine::new(
            move |word: &str, results: &ResultSink<'_, Value>| target.search(word, results),
            move |value| {
                let mut found = found.lock().unwrap_or_else(PoisonError::into_inner);
                found.push(value);
            },
        );
        // Without a thread to spare nothing is found, and the next letter tries again.
        let _ = engine.search_word(word);
        search.engine.replace(Some(engine));
    }

    /// `updateCandidatesUI` — shows what has been found since the last time.
    fn pick_up_results(&self) {
        let Some(search) = &self.search else {
            return;
        };
        let found = Arc::clone(&search.found.borrow());
        let fresh = std::mem::take(&mut *found.lock().unwrap_or_else(PoisonError::into_inner));
        let is_stale = search.is_stale.take();
        if fresh.is_empty() && !is_stale {
            return;
        }
        if is_stale && let Some(view) = self.scroller.widget::<ScrollerView>() {
            view.scroll_to_offset(Vec2::ZERO);
        }
        let known = self.candidates();
        self.set_candidates(known.iter().cloned().chain(fresh));
    }

    // ---- the list ----

    /// `setupDialog` and `refreshDialog`. What is in a list that is closed is made when it opens.
    fn refill(&self) {
        let Some(own) = self.own.get().filter(|_| self.is_open()) else {
            return;
        };
        let count = self.candidates().len();
        let is_long = usize::try_from(own.int(P::MAX_ITEM)).is_ok_and(|most| count > most);
        self.list.clear_children();
        set_displayed(&self.list, !is_long);
        set_displayed(&self.scroller, is_long);
        if !is_long {
            for index in 0..count {
                self.list.add_child(&self.row(index));
            }
        }
        if let Some(view) = self.scroller.widget::<ScrollerView>() {
            self.scroller.layout().height(own.float(P::VIEW_HEIGHT));
            let (weak, kit) = (own.downgrade(), self.kit.clone());
            view.set_rows(if is_long { count } else { 0 }, move |index| {
                let own = weak.upgrade();
                let own = own.as_ref().and_then(UIElement::widget::<Self>);
                own.map_or_else(|| kit.element(super::Plain), |own| own.row(index))
            });
        }
    }

    /// `createItemUI` — a candidate with a button over it.
    fn row(&self, index: usize) -> UIElement {
        let around = self.kit.element(super::Plain);
        around.layout().width(FULL);
        let (Some(value), Some(own)) = (self.candidates().get(index).cloned(), self.own.get())
        else {
            return around;
        };
        let lit = if own.flag(P::SHOW_OVERLAY) {
            texture(skin::T_GRAY)
        } else {
            Texture::default()
        };
        let base = if value == self.value() {
            lit.clone()
        } else {
            Texture::default()
        };
        let button = Button::bare(
            &self.kit,
            "__selector_overlay-button__",
            [base, lit.clone(), lit],
        );
        button.set_id("selector#overlayButton");
        let layout = button.layout();
        layout.position_type(Position::Absolute);
        layout.width(FULL).height(FULL);
        let make_row = Rc::clone(&self.make_row.borrow());
        let row = make_row(&value);
        row.add_child(&button);
        around.add_child(&row);
        if let Some(button) = button.widget::<Button>() {
            button.on_click(method(&own, move |own: &Self, _| own.pick(&value)));
        }
        around
    }

    fn pick(&self, value: &Value) {
        self.set_value(value.clone(), true);
        let closes = |own: UIElement| own.flag(P::CLOSE_AFTER_SELECT);
        if self.own.get().is_some_and(closes) {
            self.hide();
        }
    }

    /// Puts what is picked in the preview, and in the field.
    fn show_picked(&self) {
        let value = self.value();
        self.preview.clear_children();
        if self.search.is_none() || !value.is_null() {
            let make_row = Rc::clone(&self.make_row.borrow());
            let row = make_row(&value);
            row.layout().at(StyleOrigin::Default).max_width(FULL);
            // A part of this, and so not in a file next to the value it shows.
            row.mark_as_internal();
            self.preview.add_child(&row);
        }
        if let Some(search) = &self.search
            && let Some(field) = search.field.widget::<TextField>()
        {
            let result_text = Rc::clone(&search.config.borrow().result_text);
            let text = if value.is_null() {
                String::new()
            } else {
                result_text(&value)
            };
            field.set_value(text, false);
        }
    }

    /// `isOpen`.
    pub fn is_open(&self) -> bool {
        self.dialog.parent().is_some()
    }

    /// `show` — opens the list. Not outside a UI. A search component searches for nothing in particular,
    /// so that all there is is shown, and has the text selected, so that typing replaces it.
    pub fn show(&self) {
        let own = self.own.get();
        let Some((own, ui)) = own.and_then(|own| Some((own.clone(), own.ui()?))) else {
            return;
        };
        if self.is_open() || !ui.root().add_child(&self.dialog) {
            return;
        }
        self.place(&own);
        let Some(search) = &self.search else {
            self.refill();
            self.dialog.focus();
            return;
        };
        set_displayed(&self.preview, false);
        set_displayed(&search.field, true);
        if let Some(field) = search.field.widget::<TextField>() {
            field.select(0, usize::MAX);
        }
        self.start_search("");
        self.refill();
    }

    /// `hide` — closes the list, and leaves what was picked.
    pub fn hide(&self) {
        if !self.dialog.remove_self() {
            return;
        }
        if let Some(search) = &self.search {
            search.engine.take();
            set_displayed(&self.preview, true);
            set_displayed(&search.field, false);
            self.show_picked();
            search.field.blur();
        }
    }

    /// `updateDialogPosition` — puts the list under it, and on the screen.
    fn place(&self, own: &UIElement) {
        place_below(own, &self.dialog);
        self.anchor.set(own.position());
    }

    /// `drawBackgroundOverlay` — what to draw over it while it is hovered or typed into.
    pub fn overlay(&self) -> Texture {
        let is_typed_in = || {
            let search = self.search.as_ref();
            search.is_some_and(|search| search.field.is_focused())
        };
        let is_lit = |own: &UIElement| own.is_self_or_child_hovered() || is_typed_in();
        let own = self.own.get().filter(is_lit);
        own.map_or(Texture::default(), |own| own.texture(P::FOCUS_OVERLAY))
    }

    // ---- events ----

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button != 0 || !event.current.is_active_in_hierarchy() {
            return;
        }
        if let Some(search) = &self.search {
            // Which opens it.
            search.field.focus();
            return;
        }
        if self.is_open() {
            self.hide();
        } else {
            self.show();
        }
        self.kit.game.play_sound(UISound::button_click());
    }

    fn on_tick(&self, event: &mut UIEvent) {
        self.pick_up_results();
        // Something it is in was scrolled. The list is not in that, and would be left behind.
        let drift = (event.current.position() - self.anchor.get()).abs();
        if self.is_open() && drift.max_element() > MAX_DRIFT {
            self.hide();
        }
    }

    /// The field lost the focus. A press in the list gives it back.
    fn on_field_blurred(&self, event: &mut UIEvent) {
        let gained = event.related.as_ref();
        if gained.is_some_and(|gained| self.dialog.is_ancestor_of(gained)) {
            return;
        }
        if self.is_open() && gained.is_none() && self.dialog.is_mouse_over(event.drag_start) {
            event.target.focus();
        } else {
            self.hide();
        }
    }

    fn apply_file(&self) {
        let (candidates, default) = self.file.borrow().clone();
        if !candidates.is_empty() {
            self.set_candidates(candidates.into_iter().map(Value::from));
        }
        if !default.is_empty() {
            self.set_value(default.into(), false);
        }
    }
}

impl Bindable for Selector {
    type Value = Value;

    fn bound(&self) -> &Bound<Value> {
        &self.picked
    }

    /// `setSelected`. It does not have to be one of the candidates.
    fn set_value(&self, value: Value, notify: bool) {
        if !self.picked.replace(value) {
            return;
        }
        self.show_picked();
        self.refill();
        if notify {
            self.picked.notify();
        }
    }
}

impl Widget for Selector {
    fn element_name(&self) -> &str {
        if self.search.is_some() {
            "search-component"
        } else {
            "selector"
        }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().height(14.0);
        let style = element.style();
        style.set(P::FOCUS_OVERLAY, texture(skin::RECT_RD_T_SOLID));
        element.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
        element.on(EventKind::Tick, method(element, Self::on_tick));
        element.on(
            EventKind::Removed,
            method(element, |own: &Self, _| own.hide()),
        );
        let place = |own: &Self, _: &mut UIEvent| {
            if let Some(element) = own.own.get() {
                own.place(&element);
            }
        };
        self.dialog
            .on(EventKind::LayoutChanged, method(element, place));
        const WATCHED: &[super::PropertyId] = &[P::MAX_ITEM, P::VIEW_HEIGHT, P::SHOW_OVERLAY];
        watch(element, WATCHED, Self::refill);

        if let Some(search) = &self.search {
            style.set_background(texture(skin::RECT_RD_SOLID));
            self.preview.layout().padding_all(2.0);
            element.add_child(&self.preview);
            element.add_child(&search.field);
            let field = &search.field;
            field.on(
                EventKind::Focus,
                method(element, |own: &Self, _| own.show()),
            );
            field.on(EventKind::Blur, method(element, Self::on_field_blurred));
            if let Some(field) = field.widget::<TextField>() {
                let own = element.downgrade();
                field.on_change(move |word| {
                    let own = own.upgrade();
                    let own = own.as_ref().and_then(UIElement::widget::<Self>);
                    // A file writes into it too.
                    if let Some(own) = own.filter(|own| own.is_open()) {
                        own.start_search(word);
                    }
                });
            }
        } else {
            style.set_background(texture(skin::RECT_RD_LIGHT));
            let icon = self.kit.part("__selector_button-icon__");
            icon.layout().width(14.0).height(14.0).margin_left(2.0);
            icon.style().set_background(texture(skin::DOWN_ARROW));
            let display = self.kit.element(super::Plain);
            let layout = display.layout();
            layout.flex_direction(FlexDirection::Row);
            layout.align_items(Some(AlignItems::Center));
            layout.padding_all(2.0).padding_left(4.0);
            layout.width(FULL).height(FULL);
            display.add_child(&self.preview);
            display.add_child(&icon);
            element.add_child(&display);
            self.dialog
                .set_enforce_focus(method(element, |own: &Self, event| {
                    let is_over = |own: UIElement| own.is_self_or_child_hovered();
                    if event.target == own.dialog && own.own.get().is_some_and(is_over) {
                        // The press that is on its way closes it.
                        own.dialog.focus();
                    } else {
                        own.hide();
                    }
                }));
        }
        self.show_picked();
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const PROPERTIES: &[super::PropertyId] = &[
            P::FOCUS_OVERLAY,
            P::MAX_ITEM,
            P::VIEW_HEIGHT,
            P::SHOW_OVERLAY,
            P::CLOSE_AFTER_SELECT,
        ];
        const SELECTOR: &[StyleGroup] = &[("SelectorStyle", PROPERTIES)];
        const SEARCH: &[StyleGroup] = &[("SearchStyle", PROPERTIES)];
        if self.search.is_some() {
            SEARCH
        } else {
            SELECTOR
        }
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        if self.search.is_some() {
            return;
        }
        father.add(row::<Self, Vec<String>>(
            element,
            ("EditorCandidates", Editor::TextArea),
            Vec::new(),
            |own| own.file.borrow().0.clone(),
            |own, candidates| {
                own.file.borrow_mut().0 = candidates;
                own.apply_file();
            },
        ));
        father.add(row::<Self, String>(
            element,
            ("DefaultValue", Editor::Text),
            String::new(),
            |own| own.file.borrow().1.clone(),
            |own, default| {
                own.file.borrow_mut().1 = default;
                own.apply_file();
            },
        ));
    }

    /// What an editor or a file gave it. What code did, code does again.
    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        let (candidates, default) = &*self.file.borrow();
        if !candidates.is_empty() {
            saved.insert("editorCandidates".to_owned(), json!(candidates));
        }
        if !default.is_empty() {
            saved.insert("defaultValue".to_owned(), json!(default));
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let candidates = saved.get("editorCandidates").and_then(Value::as_array);
        let candidates = candidates.into_iter().flatten().map(words);
        let default = saved_text(saved, "defaultValue").to_owned();
        self.file.replace((candidates.collect(), default));
        self.apply_file();
    }

    /// `<candidate>`, any number of them, and `default-value`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if self.search.is_some() {
            return;
        }
        let lang = self.kit.game.localization();
        let candidates = xml.elements().filter(|tag| tag.name == "candidate");
        let candidates: Vec<_> = candidates.map(|tag| tag.content(true, &lang)).collect();
        {
            let mut file = self.file.borrow_mut();
            if !candidates.is_empty() {
                file.0 = candidates;
            }
            if let Some(default) = xml.attribute("default-value") {
                default.clone_into(&mut file.1);
            }
        }
        self.apply_file();
    }

    fn load_xml_child(&self, _: &UIElement, xml: &Element, _: &XmlLoader<'_>) -> bool {
        xml.name == "candidate"
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, click, of, wheel};
    use super::super::text::TextElement;
    use super::*;
    use crate::gui::ui::widget::ModularUI;
    use crate::gui::ui::widget::fixture::restyle;

    /// What a row or the preview says.
    fn says(element: &UIElement) -> Vec<String> {
        let texts = element.flatten().into_iter();
        let texts = texts.filter(|element| &*element.element_name() == "label");
        let words = texts.flat_map(|text| of::<TextElement>(&text).value().0);
        words.map(|run| run.content).collect()
    }

    fn selector(bench: &Bench, names: &[&str]) -> (UIElement, ModularUI) {
        let element = bench.load(r#"<selector style="width: 80"/>"#);
        let candidates = names.iter().map(|name| json!(name));
        of::<Selector>(&element).set_candidates(candidates);
        let ui = bench.show(&element);
        (element, ui)
    }

    #[test]
    fn a_list_opens_under_the_selector_and_closes_when_something_is_picked() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench, &["one", "two"]);
        let own = of::<Selector>(&element);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        own.on_change(move |value| log.borrow_mut().push(value.clone()));
        assert_eq!(says(&own.preview), ["---"]);
        click(&ui, 20.0, 7.0);
        assert!(own.is_open() && own.dialog.is_focused());
        assert_eq!(says(&own.list), ["one", "two"]);
        // Two rows of 9 and a border of 2.
        assert_eq!(own.dialog.position(), Vec2::new(0.0, 14.0));
        assert_eq!(own.dialog.size(), Vec2::new(80.0, 22.0));

        click(&ui, 20.0, 14.0 + 2.0 + 9.0 + 4.0);
        assert_eq!((own.value(), own.is_open()), (json!("two"), false));
        assert_eq!(
            (says(&own.preview), heard.take()),
            (vec!["two".into()], vec![json!("two")])
        );

        click(&ui, 20.0, 7.0);
        let buttons = ui.root().select("button");
        let lit: Vec<_> = buttons
            .iter()
            .filter(|button| &*button.id() == "selector#overlayButton")
            .map(|button| of::<Button>(button).texture())
            .collect();
        assert_eq!(lit, [Texture::default(), texture(skin::T_GRAY)]);
        restyle(&element, "close-after-select: false");
        ui.settle();
        click(&ui, 20.0, 20.0);
        assert_eq!((own.value(), own.is_open()), (json!("one"), true));
        click(&ui, 20.0, 7.0);
        assert!(!own.is_open(), "a second press on it");
    }

    #[test]
    fn a_list_closes_when_it_is_left() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench, &["one"]);
        let own = of::<Selector>(&element);
        let open = || {
            own.show();
            ui.settle();
            assert!(own.is_open());
        };
        open();
        click(&ui, 150.0, 90.0);
        assert!(!own.is_open(), "a press elsewhere");
        open();
        restyle(&element, "margin-top: 3");
        ui.settle();
        ui.tick();
        assert!(!own.is_open(), "it moved");
        open();
        click(&ui, 20.0, 18.0);
        assert!(own.is_open(), "a press on its border");
        ui.tick();
        assert!(own.is_open());
        element.remove_self();
        assert!(!own.is_open());
        own.show();
        assert!(!own.is_open(), "there is no UI to be in");
        let ui = bench.show(&element);
        element.set_active(false);
        click(&ui, 20.0, 10.0);
        assert!(!own.is_open());
    }

    #[test]
    fn a_list_stays_on_the_screen() {
        let bench = Bench::new();
        let (element, ui) = selector(&bench, &["one", "two", "three"]);
        let own = of::<Selector>(&element);
        restyle(
            &element,
            "position: absolute; left: 170; top: 80; width: 25",
        );
        ui.settle();
        own.show();
        assert!(ui.settle());
        let size = own.dialog.size();
        assert_eq!(size, Vec2::new(50.0, 31.0), "at least 50");
        assert_eq!(own.dialog.position(), Vec2::new(150.0, 100.0 - 31.0));
        assert_eq!(own.dialog.style().z_index(), 1);
    }

    #[test]
    fn a_long_list_is_scrolled() {
        let bench = Bench::new();
        let element = bench.load(r#"<selector style="width: 80; view-height: 40"/>"#);
        let own = of::<Selector>(&element);
        let ui = bench.show(&element);
        own.set_candidates((0..1000).map(|number| json!(number)));
        own.show();
        assert!(ui.settle());
        assert!(own.scroller.is_displayed() && !own.list.is_displayed());
        assert_eq!(own.scroller.size().y, 40.0);
        let view = of::<ScrollerView>(&own.scroller);
        assert!(view.mounted_rows().len() < 15);
        for _ in 0..4 {
            wheel(&ui, 20.0, 40.0, (0.0, -1.0));
        }
        assert!(view.offset().y > 19.0);
        ui.tick();
        assert!(own.is_open(), "it is not the selector that moved");
        let row = view.mounted_rows();
        let (index, row) = row.iter().find(|(_, row)| row.position().y > 25.0).unwrap();
        click(&ui, 20.0, row.position().y + 4.0);
        assert_eq!(own.value(), json!(index));

        restyle(&element, "max-item: 1000");
        own.show();
        assert!(ui.settle());
        assert!(own.list.is_displayed() && !own.scroller.is_displayed());
    }

    #[test]
    fn a_selector_out_of_a_file_has_its_candidates() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<selector default-value="b"><candidate>a</candidate><candidate>b</candidate></selector>"#,
        );
        let copy = bench.copy(&element);
        for element in [&element, &copy, &bench.copy(&copy)] {
            let own = of::<Selector>(element);
            assert_eq!(*own.candidates(), [json!("a"), json!("b")]);
            assert_eq!(
                (own.value(), says(&own.preview)),
                (json!("b"), vec!["b".to_owned()])
            );
        }
        assert_eq!(copy.save(), element.save());
        let mut group = ConfiguratorGroup::default();
        element.as_widget().build_configurator(&element, &mut group);
        let edit = |index: usize, value: Value| {
            let row = group.configurators[index].as_value().unwrap();
            assert!(row.edit(value).is_some());
        };
        edit(0, json!(["x"]));
        edit(1, json!("x"));
        let own = of::<Selector>(&element);
        assert_eq!((own.candidates().len(), own.value()), (1, json!("x")));
    }

    #[test]
    fn rows_look_as_they_are_told_to() {
        let bench = Bench::new();
        let (element, _ui) = selector(&bench, &["one"]);
        let own = of::<Selector>(&element);
        let kit = bench.tools.clone();
        own.set_row(move |value| kit.text_row(format!("<{value}>").as_str()));
        assert_eq!(says(&own.preview), ["<null>"]);
        own.show();
        assert_eq!(says(&own.list), ["<\"one\">"]);
        assert!(!own.set_search(ConfigSearch {
            search: Arc::new(|_: &str, _: &ResultSink<'_, Value>| {}),
            default: Value::Null,
            result_text: Rc::new(words),
        }));
    }

    // ---- searching ----

    const WORDS: [&str; 8] = [
        "stone",
        "dirt",
        "sand",
        "sandstone",
        "gravel",
        "clay",
        "glass",
        "wool",
    ];

    fn searching(bench: &Bench) -> (UIElement, ModularUI) {
        let element = bench.load(r#"<search-component style="width: 80"/>"#);
        let own = of::<Selector>(&element);
        assert!(own.set_search(ConfigSearch {
            search: Arc::new(|word: &str, results: &ResultSink<'_, Value>| {
                for name in WORDS.iter().filter(|name| name.contains(word)) {
                    results.accept(json!(name));
                }
            }),
            default: json!("dirt"),
            result_text: Rc::new(|value| words(value).to_uppercase()),
        }));
        let ui = bench.show(&element);
        (element, ui)
    }

    /// Ticks until the search is done and its results are there.
    fn wait(own: &Selector, ui: &ModularUI) {
        let search = own.search.as_ref().unwrap();
        while search
            .engine
            .borrow()
            .as_ref()
            .is_some_and(SearchEngine::is_searching)
        {
            std::thread::yield_now();
        }
        ui.tick();
        ui.settle();
    }

    #[test]
    fn typing_finds_candidates_and_a_press_picks_one() {
        let bench = Bench::new();
        let (element, ui) = searching(&bench);
        let own = of::<Selector>(&element);
        let search = own.search.as_ref().unwrap();
        let field = of::<TextField>(&search.field);
        assert_eq!(
            (own.value(), says(&own.preview)),
            (json!("dirt"), vec!["dirt".into()])
        );
        assert!(!search.field.is_displayed());

        click(&ui, 20.0, 7.0);
        assert!(own.is_open() && search.field.is_focused());
        assert!(search.field.is_displayed() && !own.preview.is_displayed());
        assert_eq!(field.selection(), Some((0, 4)));
        wait(own, &ui);
        assert_eq!(own.candidates().len(), WORDS.len(), "all there are");
        assert!(own.scroller.is_displayed());

        for c in "sand".chars() {
            ui.char_typed(c);
        }
        wait(own, &ui);
        assert_eq!(field.raw_text(), "sand", "in place of what was there");
        assert_eq!(*own.candidates(), [json!("sand"), json!("sandstone")]);
        assert_eq!(says(&own.list), ["sand", "sandstone"]);
        assert_eq!(own.value(), json!("dirt"), "not picked yet");

        click(&ui, 20.0, 14.0 + 2.0 + 9.0 + 4.0);
        assert_eq!((own.value(), own.is_open()), (json!("sandstone"), false));
        assert_eq!(
            (field.raw_text(), says(&own.preview)),
            ("SANDSTONE".into(), vec!["sandstone".into()])
        );
        assert!(!search.field.is_focused());
        assert!(search.engine.borrow().is_none(), "nobody is searching");

        click(&ui, 20.0, 7.0);
        assert!(own.is_open(), "and again");
    }

    #[test]
    fn a_search_that_is_left_changes_nothing() {
        let bench = Bench::new();
        let (element, ui) = searching(&bench);
        let own = of::<Selector>(&element);
        let search = own.search.as_ref().unwrap();
        click(&ui, 20.0, 7.0);
        ui.char_typed('x');
        wait(own, &ui);
        assert_eq!(own.candidates().len(), 0);
        ui.settle();
        // The list is empty, but there is a border to press on.
        click(&ui, 20.0, 15.0);
        assert!(
            own.is_open() && search.field.is_focused(),
            "the list is part of it"
        );
        click(&ui, 150.0, 90.0);
        assert!(!own.is_open());
        let field = of::<TextField>(&search.field);
        assert_eq!(
            (own.value(), field.raw_text()),
            (json!("dirt"), "DIRT".into())
        );
        assert!(own.preview.style_bag().get_immediate(P::DISPLAY).is_some());

        own.set_value(Value::Null, true);
        assert_eq!(
            (says(&own.preview).len(), field.raw_text().as_str()),
            (0, "")
        );
        ui.mouse_moved(Vec2::new(5.0, 5.0));
        assert_eq!(own.overlay(), texture(skin::RECT_RD_T_SOLID));
        ui.mouse_moved(Vec2::new(150.0, 90.0));
        assert_eq!(own.overlay(), Texture::default());
    }
}
