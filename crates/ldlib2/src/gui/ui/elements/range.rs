//! `Slider`, `Scroller` and `ProgressBar` — a number between two others, along a line.
//!
//! `Slider`'s own comment says it is the sibling of `Scroller`, with the same value, the same dragging
//! and the same way into files, and that the two only look different. So they are one struct,
//! [`RangeBar`], and what differs is in its [`Look`]. Each is there twice more in Java, once for each
//! [`Axis`].
//!
//! # Deviations
//!
//! - A range that is one number has everything at its start. A `Scroller` has a `NaN` there, which goes
//!   into its style, and a `ProgressBar` too.
//! - A click on a bar that has no length does nothing. A `Scroller` divides by it.
//! - The handle of a slider stays under the pointer. Java leaves the handle's own size out of the way it
//!   has to go, which is right for a scroller, and here makes it run ahead.
//! - The handle of a slider is as large as its style says. Java gives it the padding of a button, and it
//!   is 4 long at least.
//! - `always-full` fills a progress bar. Java has no case for it, and the bar no size.
//! - A progress bar tells when its value changes, as the others do.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use serde_json::{Value, json};
use taffy::{AlignItems, Position};

use super::super::style::engine::StyleOrigin;
use super::super::style::properties::PropertyRegistry as P;
use super::super::style::values::{Length, Texture};
use super::super::widget::{Drag, EventKind, StyleGroup, UIElement, UIEvent, Widget};
use super::controls::{Button, ButtonState};
use super::keywords::{Axis, FillDirection, Horizontal, Vertical};
use super::skin::{self, texture};
use super::text::{Text, TextElement};
use super::{Bindable, Bound, Own, ReadStyle, Toolkit, method, row, watch};
use crate::configurator::core::{ConfiguratorGroup, Editor, NumberEditor, NumberType};
use crate::utils::data::CompoundTag;
use crate::utils::xml::Element;

const FULL: Length = Length::Percent(100.0);

// ---- the number ----

/// `minValue`, `maxValue` and `value`.
struct Ranged {
    value: Bound<f32>,
    ends: Cell<(f32, f32)>,
}

impl Default for Ranged {
    fn default() -> Self {
        Self {
            value: Bound::new(0.0),
            ends: Cell::new((0.0, 1.0)),
        }
    }
}

impl Ranged {
    /// The nearest number in the range. Not `clamp`, which panics when the ends are the wrong way round.
    fn fit(&self, value: f32) -> f32 {
        let (min, max) = self.ends.get();
        value.min(max).max(min)
    }

    fn length(&self) -> f32 {
        let (min, max) = self.ends.get();
        max - min
    }

    /// `getNormalizedValue(value)` — from 0 to 1.
    fn normalized(&self, value: f32) -> f32 {
        let length = self.length();
        if length == 0.0 {
            0.0
        } else {
            (value - self.ends.get().0) / length
        }
    }

    fn save(&self) -> CompoundTag {
        let (min, max) = self.ends.get();
        let entries = [
            ("minValue", min, 0.0),
            ("maxValue", max, 1.0),
            ("value", self.value.get(), 0.0),
        ];
        let entries = entries
            .into_iter()
            .filter(|(_, own, initial)| own != initial);
        entries
            .map(|(name, own, _)| (name.to_owned(), json!(own)))
            .collect()
    }

    /// Takes the ends, and returns the value.
    fn load(&self, saved: &CompoundTag) -> f32 {
        let number = |name: &str| Some(saved.get(name).and_then(Value::as_f64)? as f32);
        let min = number("minValue").unwrap_or(0.0);
        self.ends.set((min, number("maxValue").unwrap_or(1.0)));
        number("value").unwrap_or(0.0)
    }
}

/// What the three have in common with each other, and with nothing else.
trait RangeWidget: Bindable<Value = f32> {
    fn range(&self) -> &Ranged;
    fn change_range(&self, min: f32, max: f32);

    fn add_rows(&self, element: &UIElement, father: &mut ConfiguratorGroup)
    where
        Self: Sized,
    {
        let number = || Editor::Number(NumberEditor::new(NumberType::Float, None));
        father.add(row::<Self, f32>(
            element,
            ("minValue", number()),
            0.0,
            |own| own.range().ends.get().0,
            |own, min| own.change_range(min, own.range().ends.get().1),
        ));
        father.add(row::<Self, f32>(
            element,
            ("maxValue", number()),
            1.0,
            |own| own.range().ends.get().1,
            |own, max| own.change_range(own.range().ends.get().0, max),
        ));
        father.add(row::<Self, f32>(
            element,
            ("value", number()),
            0.0,
            Self::value,
            |own, value| own.set_value(value, true),
        ));
    }

    /// `min-value`, `max-value` and `value`.
    fn read_xml(&self, xml: &Element) {
        let (min, max) = self.range().ends.get();
        let ends = (xml.get_as_float("min-value"), xml.get_as_float("max-value"));
        if ends != (None, None) {
            self.change_range(ends.0.unwrap_or(min), ends.1.unwrap_or(max));
        }
        if let Some(value) = xml.get_as_float("value") {
            self.set_value(value, true);
        }
    }
}

// ---- sliders and scrollers ----

/// In which [`RangeBar`]s differ, and the parts only one kind has.
pub enum Look {
    /// `Slider` — one value of a range: a handle of a fixed size on a thin line.
    Slider {
        /// `track` — the line.
        track: UIElement,
        /// `fill` — the part of it up to the handle.
        fill: UIElement,
    },
    /// `Scroller` — a view of something longer: a bar as large as the part that can be seen, and a
    /// button at each end.
    Scroller {
        /// `headButton`, a [`Button`].
        head: UIElement,
        /// `tailButton`, a [`Button`].
        tail: UIElement,
    },
}

/// What a drag of the handle carries: the value it started at.
struct DragFrom(f32);

type StepLimit = Rc<dyn Fn(f32) -> f32>;

/// `Slider` and `Scroller`.
pub struct RangeBar {
    own: Own,
    axis: Axis,
    /// The kind it is.
    pub look: Look,
    /// `trackContainer` and `scrollContainer` — catches clicks and the wheel all along it.
    pub container: UIElement,
    /// `handle` and `scrollBar`, a [`Button`].
    pub handle: UIElement,
    range: Ranged,
    step_limit: RefCell<Option<StepLimit>>,
    is_dragging: Cell<bool>,
}

impl RangeBar {
    /// `new Slider.Horizontal()` and `new Slider.Vertical()`.
    pub fn slider(kit: &Toolkit, axis: Axis) -> Self {
        let container = kit.part("__slider_track_container__");
        let layout = container.layout();
        layout.align_self(Some(AlignItems::Stretch));
        // The line is in the middle of it, and it is wider than the line, to be hit more easily.
        layout.flex_grow(Some(1.0));
        layout.align_items(Some(AlignItems::Center));
        layout.flex_direction(axis.direction());
        let track = kit.part("__slider_track__");
        axis.set_length(&track.layout(), FULL);
        track.style().set_background(texture(skin::GRAY));
        let fill = kit.part("__slider_fill__");
        axis.set_thickness(&fill.layout(), FULL);
        fill.style().set_background(texture(skin::LIGHT_GRAY));
        // On the line and not next to it, which takes it out of the flow.
        let look = [skin::LIGHT_GRAY, skin::WHITE, skin::WHITE].map(texture);
        let handle = Button::bare(kit, "__slider_handle__", look);
        // The padding of a button would be more than all of it.
        handle.layout().padding_all(0.0);
        handle.layout().position_type(Position::Absolute);
        axis.set_thickness(&handle.layout(), FULL);
        track.add_child(&fill);
        container.add_child(&track);
        container.add_child(&handle);
        Self::with(axis, Look::Slider { track, fill }, container, handle)
    }

    /// `new Scroller.Horizontal()` and `new Scroller.Vertical()`.
    pub fn scroller(kit: &Toolkit, axis: Axis) -> Self {
        use skin::*;
        let (head, tail, background, bar) = match axis {
            Axis::Horizontal => (
                [LEFT_S, LEFT_S_LIGHT, LEFT_S_WHITE],
                [RIGHT_S, RIGHT_S_LIGHT, RIGHT_S_WHITE],
                SCROLL_CONTAINER_H,
                [SCROLL_BAR_H, SCROLL_BAR_LIGHT_H, SCROLL_BAR_WHITE_H],
            ),
            Axis::Vertical => (
                [UP_S, UP_S_LIGHT, UP_S_WHITE],
                [DOWN_S, DOWN_S_LIGHT, DOWN_S_WHITE],
                SCROLL_CONTAINER_V,
                [SCROLL_BAR_V, SCROLL_BAR_LIGHT_V, SCROLL_BAR_WHITE_V],
            ),
        };
        let end = |class: &str, textures: [&str; 3]| {
            let button = Button::bare(kit, class, textures.map(texture));
            button.layout().width(5.0).height(5.0);
            button
        };
        let container = kit.part("__scroller_scroll_container__");
        container.layout().align_self(Some(AlignItems::Stretch));
        container.layout().flex_grow(Some(1.0));
        container.style().set_background(texture(background));
        let handle = Button::bare(kit, "__scroller_scroll_bar__", bar.map(texture));
        axis.set_thickness(&handle.layout(), FULL);
        let inner = kit.element(super::Plain);
        inner.layout().flex(Some(1.0));
        inner.add_child(&handle);
        container.add_child(&inner);
        let look = Look::Scroller {
            head: end("__scroller_head_button__", head),
            tail: end("__scroller_tail_button__", tail),
        };
        Self::with(axis, look, container, handle)
    }

    fn with(axis: Axis, look: Look, container: UIElement, handle: UIElement) -> Self {
        Self {
            own: Own::default(),
            axis,
            look,
            container,
            handle,
            range: Ranged::default(),
            step_limit: RefCell::default(),
            is_dragging: Cell::new(false),
        }
    }

    /// `getMinValue` and `getMaxValue`.
    pub fn ends(&self) -> (f32, f32) {
        self.range.ends.get()
    }

    /// `setRange`. The value is brought into it.
    pub fn set_range(&self, min: f32, max: f32) -> &Self {
        self.range.ends.set((min, max));
        // A value that did not change is somewhere else in another range.
        self.refresh();
        self.set_value(self.value(), true);
        self
    }

    /// `getNormalizedValue` — how far along it is, from 0 to 1.
    pub fn normalized(&self) -> f32 {
        self.range.normalized(self.value())
    }

    /// `setNormalizedValue`.
    pub fn set_normalized(&self, normalized: f32, notify: bool) {
        self.set_value(self.ends().0 + self.range.length() * normalized, notify);
    }

    /// `setClampNormalizedValue` — how far one step of the wheel goes, given how far it would.
    pub fn set_step_limit(&self, limit: impl Fn(f32) -> f32 + 'static) -> &Self {
        self.step_limit.replace(Some(Rc::new(limit)));
        self
    }

    /// `slideValue` and `scrollValue` — moves it by a part of the range.
    pub fn step(&self, normalized: f32) {
        let limit = self.step_limit.borrow().clone();
        let step = limit.map_or(normalized, |limit| limit(normalized));
        self.set_normalized(self.normalized() + step, true);
    }

    /// `scrollByWheel` — one step back for a `delta` that is positive and one on for a negative one. The
    /// caller says which way the wheel was turned, for that is not always the axis of this.
    pub fn scroll_by_wheel(&self, delta: f32) {
        if delta != 0.0 {
            let step = self.wheel_step();
            self.step(if delta > 0.0 { -step } else { step });
        }
    }

    fn wheel_step(&self) -> f32 {
        let step = match self.look {
            Look::Slider { .. } => P::SLIDER_STEP,
            Look::Scroller { .. } => P::SCROLL_DELTA,
        };
        self.own.get().map_or(0.0, |own| own.float(step))
    }

    /// `isDragging`.
    pub fn is_dragging(&self) -> bool {
        self.is_dragging.get()
    }

    /// `setScrollBarSize`, in percent, by whoever knows how much can be seen.
    pub(super) fn set_bar_size(&self, percent: f32) {
        if let Some(own) = self.own.get() {
            let style = own.style().at(StyleOrigin::Important);
            style.set(P::SCROLL_BAR_SIZE, percent.clamp(0.0, 100.0));
        }
    }

    /// `updateHandlePosition` and `updateScrollBarPosition`.
    fn refresh(&self) {
        let Some(own) = self.own.get() else {
            return;
        };
        let (axis, at) = (self.axis, self.normalized());
        let important = |element: &UIElement| element.layout().at(StyleOrigin::Important);
        let handle = important(&self.handle);
        match &self.look {
            Look::Slider { track, fill } => {
                let size = own.float(P::SLIDER_HANDLE_SIZE).max(1.0);
                let thickness = own.float(P::SLIDER_TRACK_SIZE).max(0.0);
                axis.set_thickness(&important(track), thickness);
                axis.set_length(&important(fill), Length::Percent(at * 100.0));
                axis.set_length(&handle, size);
                axis.set_start(&handle, Length::Percent(at * 100.0));
                // The start is the handle's edge, and the value belongs under its middle.
                match axis {
                    Axis::Horizontal => handle.margin_left(-size / 2.0),
                    Axis::Vertical => handle.margin_top(-size / 2.0),
                };
            }
            Look::Scroller { .. } => {
                let size = own.float(P::SCROLL_BAR_SIZE);
                axis.set_length(&handle, Length::Percent(size));
                axis.set_start(&handle, Length::Percent(at * (100.0 - size)));
            }
        }
    }

    fn start_drag(&self) {
        let drag = Drag::new(DragFrom(self.value()), Texture::default());
        self.is_dragging.set(self.handle.start_drag(drag));
    }

    /// `onDraggingHandle` and `onDraggingScrollBar`.
    fn on_drag(&self, event: &mut UIEvent) {
        let from = event.drag.as_ref().and_then(Drag::object::<DragFrom>);
        let Some(DragFrom(from)) = from else {
            return;
        };
        let mut way = self.axis.of(self.container.content_size());
        if matches!(self.look, Look::Scroller { .. }) {
            way -= self.axis.of(self.handle.size());
        }
        if way > 0.0 {
            let moved = event.position - event.drag_start;
            let moved = self.axis.of(self.container.to_local_distance(moved));
            self.set_value(from + moved / way * self.range.length(), true);
        }
    }

    /// `clickTrackContainer` and `clickScrollContainer`.
    fn on_press(&self, event: &mut UIEvent) {
        let length = self.axis.of(self.container.content_size());
        if event.button != 0 || length <= 0.0 || !event.current.is_active_in_hierarchy() {
            return;
        }
        let at = self.container.to_local(event.position) - self.container.content_position();
        self.set_normalized(self.axis.of(at) / length, true);
        if matches!(self.look, Look::Slider { .. }) {
            // The click goes on as a drag.
            self.start_drag();
        }
    }

    fn on_wheel(&self, event: &mut UIEvent) {
        if !event.current.is_active_in_hierarchy() {
            return;
        }
        // Almost no mouse has a wheel for the horizontal, so the other one counts there too.
        let delta = match (self.axis, &self.look) {
            (Axis::Vertical, _) => event.delta.y,
            (_, _) if event.delta.x == 0.0 => event.delta.y,
            (_, Look::Slider { .. }) => -event.delta.x,
            (_, Look::Scroller { .. }) => event.delta.x,
        };
        self.scroll_by_wheel(delta);
    }
}

impl Bindable for RangeBar {
    type Value = f32;

    fn bound(&self) -> &Bound<f32> {
        &self.range.value
    }

    fn set_value(&self, value: f32, notify: bool) {
        if self.range.value.replace(self.range.fit(value)) {
            self.refresh();
            if notify {
                self.range.value.notify();
            }
        }
    }
}

impl RangeWidget for RangeBar {
    fn range(&self) -> &Ranged {
        &self.range
    }

    fn change_range(&self, min: f32, max: f32) {
        self.set_range(min, max);
    }
}

impl Widget for RangeBar {
    fn element_name(&self) -> &str {
        match (&self.look, self.axis) {
            (Look::Slider { .. }, Axis::Horizontal) => "slider-horizontal",
            (Look::Slider { .. }, Axis::Vertical) => "slider-vertical",
            (Look::Scroller { .. }, Axis::Horizontal) => "scroller-horizontal",
            (Look::Scroller { .. }, Axis::Vertical) => "scroller-vertical",
        }
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        let layout = element.layout();
        layout.align_items(Some(AlignItems::Center));
        layout.flex_direction(self.axis.direction());
        match &self.look {
            Look::Slider { .. } => {
                self.axis.set_thickness(&layout, 7.0);
                element.add_child(&self.container);
            }
            Look::Scroller { head, tail } => {
                self.axis.set_thickness(&layout, 5.0);
                layout.gap_all(1.0);
                for part in [head, &self.container, tail] {
                    element.add_child(part);
                }
                for (button, way) in [(head, -1.0), (tail, 1.0)] {
                    let step = method(element, move |own: &Self, _: &mut UIEvent| {
                        let step = own.range.length() * own.wheel_step();
                        own.set_value(own.value() + way * step, true);
                    });
                    if let Some(button) = button.widget::<Button>() {
                        button.on_click(step);
                    }
                }
            }
        }
        self.refresh();
        watch(
            element,
            &[
                P::SLIDER_TRACK_SIZE,
                P::SLIDER_HANDLE_SIZE,
                P::SCROLL_BAR_SIZE,
            ],
            Self::refresh,
        );

        self.handle.on(
            EventKind::MouseDown,
            method(element, |own: &Self, event| {
                event.stop_propagation();
                if event.current.is_active_in_hierarchy() {
                    own.start_drag();
                }
            }),
        );
        self.handle
            .on(EventKind::DragSourceUpdate, method(element, Self::on_drag));
        self.handle.on(
            EventKind::DragEnd,
            method(element, |own: &Self, event| {
                own.is_dragging.set(false);
                if let Some(button) = event.current.widget::<Button>() {
                    button.set_state(ButtonState::Default);
                }
            }),
        );
        // While it is dragged the handle keeps its looks, wherever the pointer is.
        for kind in [EventKind::MouseLeave, EventKind::MouseEnter] {
            self.container.on_capture(
                kind,
                method(element, |own: &Self, event| {
                    if own.is_dragging() && event.target == own.handle {
                        event.stop_propagation();
                    }
                }),
            );
        }
        self.container
            .on(EventKind::MouseDown, method(element, Self::on_press));
        self.container
            .on(EventKind::MouseWheel, method(element, Self::on_wheel));
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const SLIDER: &[StyleGroup] = &[(
            "SliderStyle",
            &[P::SLIDER_STEP, P::SLIDER_TRACK_SIZE, P::SLIDER_HANDLE_SIZE],
        )];
        const SCROLLER: &[StyleGroup] =
            &[("ScrollerStyle", &[P::SCROLL_DELTA, P::SCROLL_BAR_SIZE])];
        match self.look {
            Look::Slider { .. } => SLIDER,
            Look::Scroller { .. } => SCROLLER,
        }
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        self.add_rows(element, father);
    }

    fn save(&self) -> CompoundTag {
        self.range.save()
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let value = self.range.load(saved);
        self.set_value(value, false);
        self.refresh();
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        self.read_xml(xml);
    }
}

// ---- progress bars ----

/// `ProgressBar`. It goes up to its value in steps, one for each tick.
pub struct ProgressBar {
    own: Own,
    /// `barContainer` — the frame.
    pub container: UIElement,
    /// `barBackground` — what is inside of it.
    pub background: UIElement,
    /// `bar`.
    pub bar: UIElement,
    /// `label`, over all of it, a [`TextElement`].
    pub label: UIElement,
    range: Ranged,
    /// `lastValue` — how far it has got.
    shown: Cell<f32>,
}

impl ProgressBar {
    /// `new ProgressBar()`.
    pub fn new(kit: &Toolkit) -> Self {
        let container = kit.part("__progress-bar_bar-container__");
        container.layout().width(FULL).height(FULL).padding_all(4.0);
        let frame = texture(skin::PROGRESS_CONTAINER);
        container.style().set_background(frame);
        let background = kit.part("__progress-bar_bar-background__");
        background.layout().width(FULL).height(FULL);
        let bar = kit.part("__progress-bar_bar__");
        bar.style().set_background(texture(skin::PROGRESS_BAR));
        let label = kit.element(TextElement::label(kit));
        label.add_class("__progress-bar_label__");
        label.style().set(P::HORIZONTAL_ALIGN, Horizontal::Center);
        label.style().set(P::VERTICAL_ALIGN, Vertical::Center);
        label.layout().width(FULL).height(FULL);
        label.layout().position_type(Position::Absolute);
        background.add_child(&bar);
        background.add_child(&label);
        container.add_child(&background);
        Self {
            own: Own::default(),
            container,
            background,
            bar,
            label,
            range: Ranged::default(),
            shown: Cell::new(0.0),
        }
    }

    /// `label(label -> label.setText(text))`.
    pub fn set_text(&self, text: impl Into<Text>) -> &Self {
        if let Some(label) = self.label.widget::<TextElement>() {
            label.set_text(text);
        }
        self
    }

    /// `setRange`. The bar is there at once.
    pub fn set_range(&self, min: f32, max: f32) -> &Self {
        self.range.ends.set((min, max));
        self.set_value(self.value(), true);
        self.jump();
        self
    }

    /// `getNormalizedValue` — how much of it is full, from 0 to 1, or will be.
    pub fn normalized(&self) -> f32 {
        self.range.normalized(self.value())
    }

    /// `onProgressBarStyleChanged` — shows the value without going there.
    fn jump(&self) {
        self.shown.set(self.value());
        self.show(self.value());
    }

    /// `updateProgressBarStyle`.
    fn show(&self, value: f32) {
        let Some(own) = self.own.get() else {
            return;
        };
        use FillDirection::*;
        let (axis, side) = match own.keyword(P::FILL_DIRECTION) {
            LeftToRight | AlwaysFull => (Axis::Horizontal, AlignItems::FlexStart),
            RightToLeft => (Axis::Horizontal, AlignItems::FlexEnd),
            UpToDown => (Axis::Vertical, AlignItems::FlexStart),
            DownToUp => (Axis::Vertical, AlignItems::FlexEnd),
        };
        let full = own.keyword::<FillDirection>(P::FILL_DIRECTION) == AlwaysFull;
        let part = if full {
            1.0
        } else {
            self.range.normalized(value)
        };
        // Which end it is at is the alignment across, so the box around it goes the other way.
        let across = match axis {
            Axis::Horizontal => Axis::Vertical,
            Axis::Vertical => Axis::Horizontal,
        };
        let layout = self.background.layout().at(StyleOrigin::Important);
        layout.flex_direction(across.direction());
        layout.align_items(Some(side));
        let layout = self.bar.layout().at(StyleOrigin::Important);
        axis.set_thickness(&layout, FULL);
        axis.set_length(&layout, Length::Percent(part * 100.0));
    }

    /// Where it is one tick after `shown`.
    fn next(&self) -> f32 {
        let (shown, value) = (self.shown.get(), self.value());
        let step = self
            .own
            .get()
            .map_or(0.0, |own| own.float(P::INTERPOLATE_STEP));
        let step = step * self.range.length();
        if step < 0.0 {
            value
        } else if shown < value {
            (shown + step).min(value)
        } else {
            (shown - step).max(value)
        }
    }

    /// `drawBackgroundAdditional` — shows how far it is between two ticks, from 0 to 1. For
    /// [`ModularUI::on_frame`](super::super::widget::ModularUI::on_frame); without it, it goes in steps.
    pub fn show_between_ticks(&self, partial_tick: f32) {
        let (shown, next) = (self.shown.get(), self.next());
        if shown != next {
            self.show(shown + (next - shown) * partial_tick);
        }
    }
}

impl Bindable for ProgressBar {
    type Value = f32;

    fn bound(&self) -> &Bound<f32> {
        &self.range.value
    }

    /// `setProgress`.
    fn set_value(&self, value: f32, notify: bool) {
        if !self.range.value.replace(self.range.fit(value)) {
            return;
        }
        if self.own.get().is_none_or(|own| !own.flag(P::INTERPOLATE)) {
            self.jump();
        }
        if notify {
            self.range.value.notify();
        }
    }
}

impl RangeWidget for ProgressBar {
    fn range(&self) -> &Ranged {
        &self.range
    }

    fn change_range(&self, min: f32, max: f32) {
        self.set_range(min, max);
    }
}

impl Widget for ProgressBar {
    fn element_name(&self) -> &str {
        "progress-bar"
    }

    fn init(&self, element: &UIElement) {
        self.own.set(element);
        element.layout().height(14.0);
        element
            .style()
            .set(P::FILL_DIRECTION, FillDirection::LeftToRight);
        element.add_child(&self.container);
        self.jump();
        watch(element, &[P::FILL_DIRECTION], Self::jump);
        element.on(
            EventKind::Tick,
            method(element, |own: &Self, _| {
                let next = own.next();
                if own.shown.replace(next) != next {
                    own.show(next);
                }
            }),
        );
    }

    fn style_groups(&self) -> &'static [StyleGroup] {
        const STYLE: &[StyleGroup] = &[(
            "ProgressBarStyle",
            &[P::FILL_DIRECTION, P::INTERPOLATE, P::INTERPOLATE_STEP],
        )];
        STYLE
    }

    fn build_configurator(&self, element: &UIElement, father: &mut ConfiguratorGroup) {
        self.add_rows(element, father);
    }

    fn save(&self) -> CompoundTag {
        self.range.save()
    }

    fn load(&self, _: &UIElement, saved: &CompoundTag) {
        let value = self.range.load(saved);
        self.set_value(value, false);
        self.jump();
    }

    fn load_xml(&self, _: &UIElement, xml: &Element) {
        self.read_xml(xml);
        if let Some(text) = xml.attribute("text") {
            self.set_text(text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{Bench, click, drag, of, wheel};
    use super::*;
    use crate::gui::ui::widget::fixture::restyle;
    use glam::Vec2;
    use std::time::Instant;

    /// Where the middle of the handle is, along `x`.
    fn middle(bar: &RangeBar) -> f32 {
        bar.handle.position().x + bar.handle.size().x / 2.0
    }

    #[test]
    fn a_slider_is_dragged_clicked_and_turned() {
        let bench = Bench::new();
        let element = bench.load(
            r#"<slider-horizontal style="width: 100" min-value="10" max-value="20" value="15"/>"#,
        );
        let slider = of::<RangeBar>(&element);
        let heard = Rc::new(RefCell::new(Vec::new()));
        let log = Rc::clone(&heard);
        slider.on_change(move |value| log.borrow_mut().push(*value));
        let ui = bench.show(&element);
        assert_eq!((slider.normalized(), middle(slider)), (0.5, 50.0));

        drag(&ui, (50.0, 3.0), (70.0, 50.0));
        assert_eq!(
            (slider.value(), middle(slider)),
            (17.0, 70.0),
            "under the pointer"
        );
        assert_eq!(heard.take(), [17.0]);
        drag(&ui, (70.0, 3.0), (900.0, 3.0));
        assert_eq!((slider.value(), middle(slider)), (20.0, 100.0));
        drag(&ui, (99.0, 3.0), (-900.0, 3.0));
        assert_eq!((slider.value(), middle(slider)), (10.0, 0.0));

        // A click on the line goes there, and can be dragged on from there.
        ui.mouse_pressed(Vec2::new(40.0, 1.0), 0);
        assert_eq!(slider.value(), 14.0);
        assert!(slider.is_dragging());
        ui.mouse_moved(Vec2::new(60.0, 1.0));
        ui.mouse_released(Vec2::new(60.0, 1.0), 0, Instant::now());
        assert_eq!((slider.value(), slider.is_dragging()), (16.0, false));
        ui.mouse_pressed(Vec2::new(90.0, 1.0), 1);
        assert_eq!(slider.value(), 16.0, "with the other button");

        for (delta, expected) in [
            ((0.0, 1.0), 15.0),
            ((0.0, -2.0), 16.0),
            ((3.0, 1.0), 17.0),
            ((-1.0, 0.0), 16.0),
            ((0.0, 0.0), 16.0),
        ] {
            wheel(&ui, 5.0, 3.0, delta);
            assert!((slider.value() - expected).abs() < 1e-4, "{delta:?}");
        }
        element.set_active(false);
        wheel(&ui, 5.0, 3.0, (0.0, 1.0));
        click(&ui, 5.0, 3.0);
        drag(&ui, (60.0, 3.0), (0.0, 3.0));
        assert!((slider.value() - 16.0).abs() < 1e-4, "it is not active");
    }

    #[test]
    fn a_value_stays_in_its_range() {
        let bench = Bench::new();
        let element = bench
            .tools
            .element(RangeBar::slider(&bench.tools, Axis::Vertical));
        let slider = of::<RangeBar>(&element);
        slider.set_value(5.0, true);
        assert_eq!((slider.value(), slider.normalized()), (1.0, 1.0));
        slider.set_value(f32::NAN, true);
        assert_eq!(slider.value(), 1.0, "a NaN is no news, and stops at an end");
        slider.set_range(-10.0, 0.0);
        assert_eq!((slider.value(), slider.normalized()), (0.0, 1.0));
        slider.set_range(3.0, 3.0);
        assert_eq!((slider.value(), slider.normalized()), (3.0, 0.0));
        slider.set_range(5.0, -5.0);
        assert_eq!(slider.value(), 5.0, "the wrong way round");
        slider
            .set_range(0.0, 10.0)
            .set_step_limit(|step| step.signum() * 0.25);
        slider.step(0.01);
        assert_eq!(slider.value(), 7.5);
        slider.step(-1.0);
        assert_eq!(slider.value(), 5.0);

        restyle(
            &element,
            "slider-track-size: 3; slider-handle-size: 9; height: 50",
        );
        let _ui = bench.show(&element);
        let Look::Slider { track, fill } = &slider.look else {
            panic!("a slider");
        };
        assert_eq!((track.size(), fill.size().y), (Vec2::new(3.0, 50.0), 25.0));
        assert_eq!(slider.handle.size(), Vec2::new(7.0, 9.0));
        assert_eq!(slider.handle.position().y, 25.0 - 4.5);
    }

    #[test]
    fn a_scroller_does_not_go_past_its_end() {
        let bench = Bench::new();
        let element = bench.load(r#"<scroller-vertical style="height: 62"/>"#);
        let scroller = of::<RangeBar>(&element);
        let Look::Scroller { head, tail } = &scroller.look else {
            panic!("a scroller");
        };
        let ui = bench.show(&element);
        // Two buttons of 5 and two gaps of 1 leave 50, of which the bar is a fifth.
        assert_eq!(scroller.container.size().y, 50.0);
        let bar = || (scroller.handle.position().y, scroller.handle.size().y);
        assert_eq!(bar(), (6.0, 10.0));
        for _ in 0..3 {
            wheel(&ui, 2.0, 30.0, (0.0, -1.0));
        }
        assert!((scroller.value() - 0.3).abs() < 1e-6);
        for _ in 0..30 {
            wheel(&ui, 2.0, 30.0, (0.0, -1.0));
        }
        assert_eq!((scroller.value(), bar()), (1.0, (46.0, 10.0)));
        let end = tail.position();
        click(&ui, end.x + 1.0, end.y + 1.0);
        assert_eq!(scroller.value(), 1.0);
        let start = head.position();
        click(&ui, start.x + 1.0, start.y + 1.0);
        assert!((scroller.value() - 0.9).abs() < 1e-6);
        drag(&ui, (2.0, 45.0), (2.0, 25.0));
        assert!(
            (scroller.value() - 0.4).abs() < 1e-5,
            "40 to go for all of it"
        );
        drag(&ui, (2.0, 25.0), (2.0, -500.0));
        assert_eq!((scroller.value(), bar().0), (0.0, 6.0));
        click(&ui, 2.0, 31.0);
        assert_eq!((scroller.value(), scroller.is_dragging()), (0.5, false));
        assert_eq!(bench.copy(&element).save(), element.save());
    }

    #[test]
    fn a_bar_without_room_does_nothing() {
        let bench = Bench::new();
        for name in ["scroller-horizontal", "slider-horizontal"] {
            let element = bench.load(&format!(r#"<{name} value="0.5"/>"#));
            let bar = of::<RangeBar>(&element);
            restyle(&bar.container, "display: none");
            let ui = bench.show(&element);
            for part in [&bar.container, &bar.handle] {
                let mut event = UIEvent::new(EventKind::MouseDown, part);
                event.dispatch();
            }
            ui.mouse_moved(Vec2::new(50.0, 2.0));
            ui.mouse_released(Vec2::new(50.0, 2.0), 0, Instant::now());
            assert_eq!(bar.value(), 0.5, "{name}");
            assert!(ui.settle());
        }
    }

    #[test]
    fn a_horizontal_scroller_takes_either_wheel() {
        let bench = Bench::new();
        let element = bench.load(r#"<scroller-horizontal value="0.5"/>"#);
        let scroller = of::<RangeBar>(&element);
        let ui = bench.show(&element);
        wheel(&ui, 50.0, 2.0, (0.0, -1.0));
        assert!((scroller.value() - 0.6).abs() < 1e-6);
        wheel(&ui, 50.0, 2.0, (1.0, -1.0));
        assert!((scroller.value() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_progress_bar_goes_to_its_value() {
        let bench = Bench::new();
        let element =
            bench.load(r#"<progress-bar style="width: 108" max-value="10" text="Fuel"/>"#);
        let progress = of::<ProgressBar>(&element);
        let ui = bench.show(&element);
        let width = || {
            assert!(ui.settle());
            (progress.bar.size().x * 1000.0).round() / 1000.0
        };
        assert_eq!(width(), 0.0);
        progress.set_value(2.5, true);
        assert_eq!((progress.normalized(), width()), (0.25, 0.0));
        progress.show_between_ticks(0.5);
        assert_eq!(width(), 5.0);
        ui.tick();
        assert_eq!(width(), 10.0);
        ui.tick();
        progress.show_between_ticks(1.0);
        assert_eq!(width(), 25.0, "not past it");
        ui.tick();
        ui.tick();
        assert_eq!(width(), 25.0);
        progress.set_value(-5.0, true);
        ui.tick();
        assert_eq!((progress.value(), width()), (0.0, 15.0), "and back");

        restyle(&element, "interpolate: false");
        progress.set_value(99.0, true);
        assert_eq!((progress.value(), width()), (10.0, 100.0));
        progress.set_range(0.0, 40.0);
        assert_eq!(width(), 25.0);
        let copy = bench.copy(&element);
        assert_eq!(
            (of::<ProgressBar>(&copy).value(), copy.save()),
            (10.0, element.save())
        );
    }

    #[test]
    fn a_progress_bar_starts_at_any_side() {
        let bench = Bench::new();
        let element = bench.load(r#"<progress-bar style="width: 48; height: 28" value="0.25"/>"#);
        let progress = of::<ProgressBar>(&element);
        let ui = bench.show(&element);
        for (side, position, size) in [
            ("left-to-right", (4.0, 4.0), (10.0, 20.0)),
            ("right-to-left", (34.0, 4.0), (10.0, 20.0)),
            ("up-to-down", (4.0, 4.0), (40.0, 5.0)),
            ("down-to-up", (4.0, 19.0), (40.0, 5.0)),
            ("always-full", (4.0, 4.0), (40.0, 20.0)),
        ] {
            restyle(&element, &format!("fill-direction: {side}"));
            assert!(ui.settle());
            assert_eq!(
                (progress.bar.position(), progress.bar.size()),
                (position.into(), size.into()),
                "{side}"
            );
        }
        progress.set_range(1.0, 1.0);
        assert_eq!(progress.normalized(), 0.0);
        assert!(ui.settle());
    }
}
