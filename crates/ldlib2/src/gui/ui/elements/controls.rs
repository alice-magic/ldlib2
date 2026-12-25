//! `Button`, `Switch`, `Toggle`, `ToggleGroupElement` and `BindableValue` — what is pressed, and what is
//! on or off.
//!
//! # What was dropped
//!
//! - `setOnServerClick`, which is [`UIElement::on_server`] for [`EventKind::MouseDown`].
//! - `initEditorTemplate` and `canAddEditorChild`: which widgets an editor offers is the editor's.
//!
//! # Deviations
//!
//! - A [`ToggleGroup`] has no `currentToggle`. In Java that may be one that is off: the first toggle to
//!   join a group becomes it, and is not turned on. So here as there, a group starts with none on until
//!   one is clicked or says so itself, and only from then on there always is one.
//! - A toggle that changes groups leaves the old one. In Java it stays in the list there.
//! - A toggle that is taken out of a [`ToggleGroupElement`] leaves its group however that is done, and
//!   not only by the element's own `removeChild`. It finds out itself, for nothing here is overridden.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use taffy::{AlignContent, AlignItems, FlexDirection};

use super::super::style::animation::Transition;
use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::util::UISound;
use super::super::widget::{EventKind, StyleGroup, UIElement, UIEvent, WeakUIElement, Widget};
use super::keywords::{Horizontal, Vertical};
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::{
    Bindable, Bound, Own, ReadStyle, Toolkit, method, row, saved_flag, set_displayed, watch,
};
use crate::configurator::core::{ConfiguratorGroup, Editor};
use crate::utils::data::CompoundTag;
use crate::utils::xml::Element;

const FULL: Length = Length::Percent(100.0);

// ---- buttons ----

/// `Button.State`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonState {
    /// `DEFAULT`.
    #[default]
    Default,
    /// `HOVERED`.
    Hovered,
    /// `PRESSED`.
    Pressed,
}

type ClickListener = Rc<dyn Fn(&mut UIEvent)>;

/// `Button`.
pub struct Button {
    kit: Toolkit,
    own: Own,
    /// `text`, a [`TextElement`].
    pub text: UIElement,
    on_click: RefCell<Option<ClickListener>>,
    state: Cell<ButtonState>,
}

impl Button {
    /// `new Button()`.
    pub fn new(kit: &Toolkit) -> Self {
        Self {
            kit: kit.clone(),
            own: Own::default(),
            text: kit.caption(TextElement::new(kit), "__button_text__"),
            on_click: RefCell::default(),
            state: Cell::default(),
        }
    }

    /// `new Button().noText()`, with `base`, `hover` and `pressed` for its textures. What scrollers,
    /// toggles and lists are made of.
    pub(super) fn bare(kit: &Toolkit, class: &str, textures: [Texture; 3]) -> UIElement {
        let element = kit.element(Self::new(kit));
        element.add_class(class);
        if let Some(button) = element.widget::<Self>() {
            button.show_text(false);
        }
        Self::skin(&element, textures);
        element
    }

    /// `buttonStyle(style -> …)` — sets `base-background`, `hover-background` and `pressed-background`.
    pub(super) fn skin(element: &UIElement, [base, hover, pressed]: [Texture; 3]) {
        let style = element.style();
        style.set(P::BASE_BACKGROUND, base);
        style.set(P::HOVER_BACKGROUND, hover);
        style.set(P::PRESSED_BACKGROUND, pressed);
    }

    /// `setOnClick` — called when the left button goes down on it, in place of what was.
    pub fn on_click(&self, listener: impl Fn(&mut UIEvent) + 'static) -> &Self {
        self.on_click.replace(Some(Rc::new(listener)));
        self
    }

    /// `setText`.
    pub fn set_text(&self, text: impl Into<Text>) -> &Self {
        if let Some(widget) = self.text.widget::<TextElement>() {
            widget.set_text(text);
        }
        self
    }

    /// `enableText` and `noText`.
    pub fn show_text(&self, is_shown: bool) -> &Self {
        set_displayed(&self.text, is_shown);
        self
    }

    /// `addPreIcon` and, when it is not `before` the text, `addPostIcon`. As wide as it is high.
    pub fn add_icon(&self, icon: Texture, before: bool) -> &Self {
        let Some(own) = self.own.get() else {
            return self;
        };
        let part = self.kit.part("__icon__");
        part.layout().height(FULL).aspect_ratio(Some(1.0));
        part.style().set_background(icon);
        if before {
            part.add_class("__button_pre-icon__");
            own.add_child_at(&part, 0);
        } else {
            part.add_class("__button_post-icon__");
            own.add_child(&part);
        }
        self
    }

    /// `getState`.
    pub fn state(&self) -> ButtonState {
        self.state.get()
    }

    /// `setButtonState`.
    pub(super) fn set_state(&self, state: ButtonState) {
        self.state.set(state);
    }

    /// `drawBackgroundAdditional` — what to draw over all of the element, on top of its background.
    pub fn texture(&self) -> Texture {
        let Some(own) = self.own.get() else {
            return Texture::default();
        };
        own.texture(match self.state.get() {
            ButtonState::Hovered if own.is_active() => P::HOVER_BACKGROUND,
            ButtonState::Pressed if own.is_active() => P::PRESSED_BACKGROUND,
            _ => P::BASE_BACKGROUND,
        })
    }

    fn on_mouse_down(&self, event: &mut UIEvent) {
        if event.button != 0 || !event.current.is_active_in_hierarchy() {
            return;
        }
        self.kit.game.play_sound(UISound::button_click());
        let listener = self.on_click.borrow().clone();
        if let Some(listener) = listener {
            listener(event);
        }
        self.set_state(ButtonState::Pressed);
    }
}

impl Widget for Button {
    fn element_name(&self) -> &str {
        "button"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row).height(14.0);
        layout.padding_all(2.0);
        layout.justify_content(Some(AlignContent::Center));
        Self::skin(
            element,
            [skin::RECT_RD, skin::RECT_RD_LIGHT, skin::RECT_RD_DARK].map(texture),
        );
        self.text.layout().margin_horizontal(2.0);
        self.set_text("Button");
        element.add_child(&self.text);

        element.on(EventKind::MouseDown, method(element, Self::on_mouse_down));
        let becomes = |state| {
            method(element, move |own: &Self, _: &mut UIEvent| {
                own.set_state(state)
            })
        };
        element.on(EventKind::MouseUp, becomes(ButtonState::Hovered));
        // On their way down, so that a part of it counts too.
        element.on_capture(EventKind::MouseEnter, becomes(ButtonState::Hovered));
        element.on_capture(EventKind::MouseLeave, becomes(ButtonState::Default));
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "ButtonStyle",
            &[
                P::BASE_BACKGROUND,
                P::HOVER_BACKGROUND,
                P::PRESSED_BACKGROUND,
            ],
        )];
        STYLE
    }

    /// `text`. An empty one hides it.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(text) = xml.attribute("text") {
            if !text.is_empty() {
                self.set_text(text);
            }
            self.show_text(!text.is_empty());
        }
    }
}

// ---- switches ----

/// The row, the file entry and the XML attribute of what is on or off.
fn on_row<W: Bindable<Value = bool>>(element: &UIElement, father: &mut ConfiguratorGroup) {
    father.add(row::<W, bool>(
        element,
        ("isOn", Editor::Toggle),
        false,
        W::value,
        |own, is_on| own.set_value(is_on, true),
    ));
}

fn save_on(is_on: bool) -> CompoundTag {
    is_on
        .then(|| ("isOn".to_owned(), json!(true)))
        .into_iter()
        .collect()
}

/// `Switch` — on or off, with a knob that slides.
pub struct Switch {
    own: Own,
    /// `placeholder` — what pushes the knob over.
    pub placeholder: UIElement,
    /// `markIcon` — the knob.
    pub mark: UIElement,
    is_on: Bound<bool>,
}

impl Switch {
    /// `new Switch()`.
    pub fn new(kit: &Toolkit) -> Self {
        let mark = kit.part("__switch_mark-icon__");
        mark.layout().height(FULL).aspect_ratio(Some(1.0));
        let placeholder = kit.element(super::Plain);
        placeholder
            .style()
            .set_transition(Transition::parse("flex 0.1"));
        Self {
            own: Own::default(),
            placeholder,
            mark,
            is_on: Bound::new(false),
        }
    }

    /// `updateSwitchStyle`.
    fn refresh(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let is_on = self.value();
        let (background, knob) = if is_on {
            (P::PRESSED_BACKGROUND, P::MARK_BACKGROUND)
        } else {
            (P::BASE_BACKGROUND, P::UNMARK_BACKGROUND)
        };
        let important = StyleOrigin::Important;
        let style = |element: &UIElement| element.style().at(important);
        style(&own).set_background(own.texture(background));
        style(&self.mark).set_background(own.texture(knob));
        let flex = if is_on { 1.0 } else { 0.0 };
        self.placeholder.layout().at(important).flex(Some(flex));
    }
}

impl Bindable for Switch {
    type Value = bool;

    fn bound(&self) -> &Bound<bool> {
        &self.is_on
    }

    /// `setOn`.
    fn set_value(&self, is_on: bool, notify: bool) {
        if self.is_on.replace(is_on) {
            self.refresh();
            if notify {
                self.is_on.notify();
            }
        }
    }
}

impl Widget for Switch {
    fn element_name(&self) -> &str {
        "switch"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        layout.padding_all(2.0).height(14.0).width(26.0);
        let style = element.style();
        style.set(P::BASE_BACKGROUND, texture(skin::RECT_RD_DARK));
        style.set(P::PRESSED_BACKGROUND, texture(skin::RECT_RD_T));
        style.set(P::UNMARK_BACKGROUND, texture(skin::RECT_RD));
        style.set(P::MARK_BACKGROUND, texture(skin::RECT_RD));
        element.add_child(&self.placeholder);
        element.add_child(&self.mark);
        self.refresh();
        watch(element, Self::STYLE[0].1, Self::refresh);
        element.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                if event.current.is_active_in_hierarchy() {
                    own.set_value(!own.value(), true);
                }
            }),
        );
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        Self::STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        on_row::<Self>(element, father);
    }

    fn save(&self) -> CompoundTag {
        save_on(self.value())
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        self.set_value(saved_flag(saved, "isOn"), false);
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(is_on) = xml.get_as_boolean("is-on") {
            self.set_value(is_on, true);
        }
    }
}

impl Switch {
    const STYLE: &'static [StyleGroup] = &[(
        "SwitchStyle",
        &[
            P::BASE_BACKGROUND,
            P::PRESSED_BACKGROUND,
            P::UNMARK_BACKGROUND,
            P::MARK_BACKGROUND,
        ],
    )];
}

// ---- toggles ----

/// `Toggle.ToggleGroup` — toggles of which one is on at a time. A clone is the same group. It holds them
/// weakly.
#[derive(Clone, Default)]
pub struct ToggleGroup(Rc<GroupState>);

#[derive(Default)]
struct GroupState {
    allows_empty: Cell<bool>,
    toggles: RefCell<Vec<WeakUIElement>>,
}

impl PartialEq for ToggleGroup {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

impl ToggleGroup {
    /// `allowEmpty` — whether the one that is on can be clicked off.
    pub fn allows_empty(&self) -> bool {
        self.0.allows_empty.get()
    }

    /// `setAllowEmpty`.
    pub fn set_allows_empty(&self, allows_empty: bool) -> &Self {
        self.0.allows_empty.set(allows_empty);
        self
    }

    /// `getToggles`, in the order they came.
    pub fn toggles(&self) -> Vec<UIElement> {
        let toggles = self.0.toggles.borrow();
        toggles.iter().filter_map(WeakUIElement::upgrade).collect()
    }

    /// `getCurrentToggle` — the one that is on.
    pub fn current(&self) -> Option<UIElement> {
        let is_on = |element: &UIElement| element.widget::<Toggle>().is_some_and(Toggle::value);
        self.toggles().into_iter().find(is_on)
    }

    /// `setCurrentToggle` — turns off what is on, but for `kept`.
    fn turn_off_others(&self, kept: &UIElement) {
        for other in self.toggles() {
            if let Some(toggle) = other.widget::<Toggle>().filter(|_| other != *kept) {
                toggle.set_value(false, true);
            }
        }
    }

    /// `unregisterToggle` — and when that was the one that is on, and there has to be one, another is.
    fn leave(&self, element: &UIElement, was_on: bool) {
        let rest: Vec<_> = self
            .toggles()
            .iter()
            .filter(|other| *other != element)
            .map(UIElement::downgrade)
            .collect();
        self.0.toggles.replace(rest);
        if was_on
            && !self.allows_empty()
            && let Some(next) = self.toggles().first()
            && let Some(next) = next.widget::<Toggle>()
        {
            next.set_value(true, true);
        }
    }
}

/// `Toggle` — a box to tick, with a label.
pub struct Toggle {
    own: Own,
    /// `toggleButton`, a [`Button`].
    pub button: UIElement,
    /// `markIcon` — the tick in it.
    pub mark: UIElement,
    /// `toggleLabel`, a [`TextElement`].
    pub label: UIElement,
    is_on: Bound<bool>,
    group: RefCell<Option<ToggleGroup>>,
}

impl Toggle {
    const STYLE: &'static [StyleGroup] =
        &[("ToggleStyle", &[P::UNMARK_BACKGROUND, P::MARK_BACKGROUND])];

    /// `new Toggle()`.
    pub fn new(kit: &Toolkit) -> Self {
        let hover = format!("group({}, border(-1, {}))", skin::RECT_DARK, skin::WHITE);
        let button = Button::bare(
            kit,
            "__toggle_button__",
            [skin::RECT_DARK, &hover, skin::RECT_DARK].map(texture),
        );
        button.layout().padding_all(0.0).height(FULL);
        button.layout().aspect_ratio(Some(1.0));
        let mark = kit.part("__toggle_mark-icon__");
        mark.layout().width(FULL).height(FULL);
        button.add_child(&mark);

        let label = kit.element(TextElement::label(kit));
        label.add_class("__toggle_label__");
        label.style().set(P::HORIZONTAL_ALIGN, Horizontal::Left);
        label.style().set(P::VERTICAL_ALIGN, Vertical::Center);
        label.layout().height(FULL).flex(Some(1.0)).margin_left(2.0);
        Self {
            own: Own::default(),
            button,
            mark,
            label,
            is_on: Bound::new(false),
            group: RefCell::default(),
        }
    }

    /// `setText`.
    pub fn set_text(&self, text: impl Into<Text>) -> &Self {
        if let Some(widget) = self.label.widget::<TextElement>() {
            widget.set_text(text);
        }
        self
    }

    /// `enableText` and `noText`.
    pub fn show_text(&self, is_shown: bool) -> &Self {
        set_displayed(&self.label, is_shown);
        self
    }

    /// `getToggleGroup`.
    pub fn group(&self) -> Option<ToggleGroup> {
        self.group.borrow().clone()
    }

    /// `setToggleGroup` — leaves the group it is in for this one, or for none. Joining one that is on
    /// turns off the one that was.
    pub fn set_group(&self, group: Option<&ToggleGroup>) -> &Self {
        let Some(own) = self.own.get() else {
            return self;
        };
        if self.group.borrow().as_ref() == group {
            return self;
        }
        let left = self.group.replace(group.cloned());
        if let Some(left) = left {
            left.leave(&own, self.value());
        }
        if let Some(group) = group {
            group.0.toggles.borrow_mut().push(own.downgrade());
            if self.value() {
                group.turn_off_others(&own);
            }
        }
        self
    }

    /// `onToggleClick`.
    fn click(&self) {
        let is_active = |own: UIElement| own.is_active_in_hierarchy();
        let has_to_stay = self.value() && self.group().is_some_and(|group| !group.allows_empty());
        if self.own.get().is_some_and(is_active) && !has_to_stay {
            self.set_value(!self.value(), true);
        }
    }

    fn refresh(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let mark = if self.value() {
            own.add_class("__on__");
            P::MARK_BACKGROUND
        } else {
            own.remove_class("__on__");
            P::UNMARK_BACKGROUND
        };
        let style = self.mark.style().at(StyleOrigin::Important);
        style.set_background(own.texture(mark));
    }

    /// `ToggleGroupElement.addChildAt` and `removeChild`, from the other end. A UI that closes sends a
    /// `Removed` too, and leaves the toggle where it is.
    fn on_moved(&self, event: &mut UIEvent) {
        let parent = event.current.parent();
        let group =
            parent.and_then(|parent| Some(parent.widget::<ToggleGroupElement>()?.group.clone()));
        let Some(group) = group else {
            return;
        };
        if event.current.sibling_index().is_some() {
            self.set_group(Some(&group));
        } else if self.group() == Some(group) {
            self.set_group(None);
        }
    }
}

impl Bindable for Toggle {
    type Value = bool;

    fn bound(&self) -> &Bound<bool> {
        &self.is_on
    }

    /// `setOn`. What else is on in its group goes off first.
    fn set_value(&self, is_on: bool, notify: bool) {
        if !self.is_on.replace(is_on) {
            return;
        }
        self.refresh();
        if let (true, Some(group), Some(own)) = (is_on, self.group(), self.own.get()) {
            group.turn_off_others(&own);
        }
        if notify {
            self.is_on.notify();
        }
    }
}

impl Widget for Toggle {
    fn element_name(&self) -> &str {
        "toggle"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.flex_direction(FlexDirection::Row);
        layout.align_items(Some(AlignItems::Center));
        layout.padding_all(1.0).height(14.0);
        let mark = texture(skin::CHECK_SPRITE);
        element.style().set(P::MARK_BACKGROUND, mark);
        self.set_text("Toggle");
        element.add_child(&self.button);
        element.add_child(&self.label);
        self.refresh();
        watch(element, Self::STYLE[0].1, Self::refresh);
        if let Some(button) = self.button.widget::<Button>() {
            button.on_click(method(element, |own: &Self, _| own.click()));
        }
        for kind in [EventKind::Added, EventKind::Removed] {
            element.on(kind, method(element, Self::on_moved));
        }
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        Self::STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        on_row::<Self>(element, father);
    }

    fn save(&self) -> CompoundTag {
        save_on(self.value())
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        self.set_value(saved_flag(saved, "isOn"), false);
    }

    /// `text`, of which an empty one hides the label, and `is-on`.
    fn load_xml(&self, _: &UIElement, xml: &Element) {
        if let Some(text) = xml.attribute("text") {
            if !text.is_empty() {
                self.set_text(text);
            }
            self.show_text(!text.is_empty());
        }
        if let Some(is_on) = xml.get_as_boolean("is-on") {
            self.set_value(is_on, true);
        }
    }
}

/// `ToggleGroupElement` — a box. The [`Toggle`]s right in it are a group.
#[derive(Default)]
pub struct ToggleGroupElement {
    /// `toggleGroup`.
    pub group: ToggleGroup,
}

impl Widget for ToggleGroupElement {
    fn element_name(&self) -> &str {
        "toggle-group"
    }

    fn init(&self, element: &UIElement) {
        element.layout().gap_all(2.0);
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        father.add(row::<Self, bool>(
            element,
            ("allowEmpty", Editor::Toggle),
            false,
            |own| own.group.allows_empty(),
            |own, allows_empty| {
                own.group.set_allows_empty(allows_empty);
            },
        ));
    }

    fn save(&self) -> CompoundTag {
        let mut saved = CompoundTag::new();
        if self.group.allows_empty() {
            saved.insert("toggleGroup".to_owned(), json!({ "allowEmpty": true }));
        }
        saved
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let group = saved.get("toggleGroup").and_then(Value::as_object);
        let allows_empty = group.is_some_and(|group| saved_flag(group, "allowEmpty"));
        self.group.set_allows_empty(allows_empty);
    }
}

// ---- values ----

/// `BindableValue<T>` — a value that is nothing to look at, for a file that wants one. In code, a
/// [`Bound`] is that without an element.
#[derive(Default)]
pub struct BindableValue(Bound<Value>);

impl Bindable for BindableValue {
    type Value = Value;

    fn bound(&self) -> &Bound<Value> {
        &self.0
    }

    fn set_value(&self, value: Value, notify: bool) {
        if self.0.replace(value) && notify {
            self.0.notify();
        }
    }
}

impl Widget for BindableValue {
    fn element_name(&self) -> &str {
        "bindable-value"
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, click, of};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;
    use glam::Vec2;
    use std::time::Instant;

    #[test]
    fn a_button_is_pressed_once_and_shows_it() {
        let bench = Bench::new();
        let element = bench.load(r#"<button text="Go" style="width: 40"/>"#);
        let button = of::<Button>(&element);
        let clicks = Rc::new(Cell::new(0));
        let counted = Rc::clone(&clicks);
        button.on_click(move |event| {
            assert_eq!(event.current.element_name().as_ref(), "button");
            counted.set(counted.get() + 1);
        });
        let ui = bench.show(&element);
        let at = Vec2::new(20.0, 7.0);
        let base = button.texture();

        ui.mouse_moved(at);
        assert_eq!(button.state(), ButtonState::Hovered);
        assert_eq!(button.texture(), element.texture(P::HOVER_BACKGROUND));
        ui.mouse_pressed(at, 1);
        assert_eq!((clicks.get(), button.state()), (0, ButtonState::Hovered));
        ui.mouse_pressed(at, 0);
        assert_eq!((clicks.get(), button.state()), (1, ButtonState::Pressed));
        assert_eq!(bench.game.sounds.get(), 1);
        ui.mouse_released(at, 0, Instant::now());
        assert_eq!((clicks.get(), button.state()), (1, ButtonState::Hovered));
        ui.mouse_moved(Vec2::new(100.0, 90.0));
        assert_eq!(
            (button.state(), button.texture()),
            (ButtonState::Default, base.clone())
        );

        element.parent().unwrap().set_active(false);
        click(&ui, at.x, at.y);
        assert_eq!((clicks.get(), bench.game.sounds.get()), (1, 1));
        element.set_active(false);
        assert_eq!(button.texture(), base, "whatever is over it");
    }

    #[test]
    fn a_button_is_as_wide_as_its_text_and_icons() {
        let bench = Bench::new();
        let element = bench.tools.element(Button::new(&bench.tools));
        restyle(&element, "align-self: flex-start");
        let button = of::<Button>(&element);
        button.set_text(Text::literal("abc"));
        let ui = bench.show(&element);
        assert_eq!(
            element.size(),
            Vec2::new(2.0 + 2.0 + 18.0 + 2.0 + 2.0, 14.0)
        );
        button
            .add_icon(Texture::fill(1), true)
            .add_icon(Texture::fill(2), false);
        ui.settle();
        assert_eq!(element.size().x, 26.0 + 20.0);
        let backgrounds: Vec<_> = element
            .children()
            .iter()
            .map(|part| part.style().background())
            .collect();
        assert_eq!(
            backgrounds,
            [Texture::fill(1), Texture::default(), Texture::fill(2)]
        );
        button.show_text(false);
        ui.settle();
        assert_eq!(element.size().x, 4.0 + 20.0);

        let hidden = bench.load(r#"<button text=""/>"#);
        let _ui = bench.show(&hidden);
        assert!(!of::<Button>(&hidden).text.is_displayed());
    }

    #[test]
    fn a_switch_moves_its_knob() {
        let bench = Bench::new();
        let element = bench.load("<switch/>");
        let switch = of::<Switch>(&element);
        let heard = Rc::new(Cell::new(0));
        let counted = Rc::clone(&heard);
        switch.on_change(move |_| counted.set(counted.get() + 1));
        let start = Instant::now();
        let ui = bench.show(&element);
        let knob = || switch.mark.position().x;
        assert_eq!(knob(), 2.0);
        click(&ui, 10.0, 7.0);
        assert!(switch.value());
        assert_eq!(heard.get(), 1);
        // It takes a tenth of a second.
        ui.frame(start);
        ui.frame(start + std::time::Duration::from_secs(1));
        ui.frame(start + std::time::Duration::from_secs(2));
        assert_eq!(knob(), 26.0 - 2.0 - 10.0);
        assert_eq!(element.style().background(), texture(skin::RECT_RD_T));

        restyle(&element, "pressed-background: #ff112233");
        ui.settle();
        assert_eq!(
            element.style().background(),
            Texture::fill(0xff11_2233_u32 as i32)
        );
        assert!(of::<Switch>(&bench.copy(&element)).value());
        assert!(of::<Switch>(&bench.load(r#"<switch is-on="true"/>"#)).value());
        element.set_active(false);
        click(&ui, 10.0, 7.0);
        assert!(switch.value());
        element.load(&CompoundTag::new(), &bench.kit.elements);
        assert!(!switch.value());
    }

    #[test]
    fn a_toggle_shows_that_it_is_on() {
        let bench = Bench::new();
        let element = bench.load(r#"<toggle text="Loud" is-on="true"/>"#);
        let toggle = of::<Toggle>(&element);
        let ui = bench.show(&element);
        let mark = || toggle.mark.style().background();
        assert!(element.has_class("__on__"));
        assert_eq!(mark(), texture(skin::CHECK_SPRITE));
        assert_eq!(of::<TextElement>(&toggle.label).value(), "Loud".into());
        click(&ui, 7.0, 7.0);
        assert!(!toggle.value() && !element.has_class("__on__"));
        assert_eq!(mark(), Texture::default());
        click(&ui, 60.0, 7.0);
        assert!(!toggle.value(), "the label is not the button");
        click(&ui, 7.0, 7.0);
        let copy = bench.copy(&element);
        assert!(of::<Toggle>(&copy).value() && copy.has_class("__on__"));
        element.parent().unwrap().set_active(false);
        click(&ui, 7.0, 7.0);
        assert!(toggle.value());
    }

    #[test]
    fn one_toggle_of_a_group_is_on() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<toggle-group><toggle/><toggle is-on="true"/><toggle/><button/></toggle-group>"#,
        );
        let group = &of::<ToggleGroupElement>(&element).group;
        let toggles = group.toggles();
        assert_eq!(toggles.len(), 3);
        let on = || -> Vec<bool> {
            let value = |element: &UIElement| of::<Toggle>(element).value();
            toggles.iter().map(value).collect()
        };
        let ui = bench.show(&element);
        assert_eq!(on(), [false, true, false]);
        let click = |index: usize| {
            let at = of::<Toggle>(&toggles[index]).button.position();
            click(&ui, at.x + 5.0, at.y + 5.0);
        };
        click(0);
        assert_eq!(on(), [true, false, false]);
        click(0);
        assert_eq!(on(), [true, false, false], "one has to be");
        group.set_allows_empty(true);
        click(0);
        assert_eq!((on(), group.current()), (vec![false; 3], None));
        let saved = element.save();
        assert_eq!(saved["toggleGroup"], json!({ "allowEmpty": true }));
        let copy = bench.copy(&element);
        assert!(of::<ToggleGroupElement>(&copy).group.allows_empty());
        assert_eq!(of::<ToggleGroupElement>(&copy).group.toggles().len(), 3);

        group.set_allows_empty(false);
        click(2);
        assert!(toggles[2].remove_self());
        assert_eq!(on(), [true, false, true], "another takes its place");
        assert_eq!(group.toggles(), toggles[..2]);
        assert!(of::<Toggle>(&toggles[2]).group().is_none());
        element.add_child(&toggles[2]);
        assert_eq!(on(), [false, false, true], "it came back on");

        ui.close();
        assert_eq!(
            group.toggles().len(),
            3,
            "a UI that closes takes nothing apart"
        );
    }

    #[test]
    fn a_toggle_is_in_one_group() {
        let bench = Bench::new();
        let make = || bench.tools.element(Toggle::new(&bench.tools));
        let (a, b, c) = (make(), make(), make());
        let (first, second) = (ToggleGroup::default(), ToggleGroup::default());
        for element in [&a, &b] {
            of::<Toggle>(element).set_group(Some(&first));
        }
        of::<Toggle>(&c).set_group(Some(&second));
        of::<Toggle>(&a).set_value(true, true);
        of::<Toggle>(&c).set_value(true, true);
        of::<Toggle>(&a)
            .set_group(Some(&second))
            .set_group(Some(&second));
        assert_eq!(
            (first.toggles(), first.current()),
            (vec![b.clone()], Some(b.clone()))
        );
        assert_eq!(second.toggles(), [c.clone(), a.clone()]);
        assert_eq!(second.current(), Some(a.clone()));
        drop((a, c));
        assert_eq!(second.toggles(), []);
        drop(b);
        assert_eq!(first.current(), None);
    }
}
