//! `gui.ui.style.animation` — values that change over time.
//!
//! A [`Transition`] is a property like any other: which properties glide to a new value, and how fast.
//! The [`StyleBag`] starts a [`TransitionAnimation`] when one of them changes. A [`StyleAnimation`] is
//! started from code and goes through key frames of its own. Both play on the
//! [`AnimationEngine`](crate::utils::animation) of the UI, which has the clock and the easing.
//!
//! # Deviations
//!
//! - A [`Transition`] names its properties and does not look them up. Java leaves out the names it does
//!   not know. Here they are kept, and nothing asks for them.
//! - `StyleAnimation.select(String)` went through the UI. [`StyleEngine::select`] finds the elements,
//!   and [`StyleAnimation::target`] takes their bags.
//! - An animation does not keep its elements alive.
//!
//! [`StyleEngine::select`]: super::engine::StyleEngine::select

use std::any::Any;
use std::fmt::{self, Display};
use std::rc::Rc;

use super::engine::{StyleBag, StyleOrigin, StyleSlot, WeakStyleBag};
use super::properties::{Property, PropertyId, PropertyRegistry};
use super::values::{StyleValue, number};
use crate::math::{Eases, Interpolator};
use crate::syncdata::Subscription;
use crate::utils::animation::{
    Animation, AnimationEngine, IFrameValueHandler, KFExecutor, KeyFrameAnimation, KeyFrames,
};

/// The specificity of the slot a [`StyleAnimation`] writes its frames to.
pub(super) const ANIMATION_SPECIFICITY: i32 = 999;

/// `StyleTransition` — how one property changes: `opacity 0.3 QUAD_OUT 0.1`.
#[derive(Clone, Debug, PartialEq)]
pub struct StyleTransition {
    /// The name of the property.
    pub property: String,
    /// `animation`.
    pub animation: Animation,
}

impl StyleTransition {
    /// `TransitionValue.parse` — the property and its duration, then optionally an ease and a delay.
    /// An ease that does not exist is `LINEAR`.
    pub fn parse(text: &str) -> Option<Self> {
        let words: Vec<_> = text.split_whitespace().collect();
        let (property, duration, ease, delay) = match words[..] {
            [property, duration] => (property, duration, None, None),
            [property, duration, ease] => (property, duration, Some(ease), None),
            [property, duration, ease, delay, ..] => (property, duration, Some(ease), Some(delay)),
            _ => return None,
        };
        // The enum's serde names are the Java constants.
        let ease = ease.map(|ease| serde_json::from_value(ease.to_ascii_uppercase().into()));
        let animation = Animation {
            duration: number(duration)?,
            delay: delay.map_or(Some(0.0), number)?,
            ease: ease.and_then(Result::ok).unwrap_or(Eases::LINEAR),
        };
        Some(Self {
            property: property.to_owned(),
            animation,
        })
    }
}

/// `Transition` — the value of the `transition` property.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transition {
    transitions: Vec<StyleTransition>,
}

impl Transition {
    /// `TransitionValue.doCompute` — transitions between commas. What is not one is left out.
    pub fn parse(text: &str) -> Self {
        let transitions = text.split(',').filter_map(StyleTransition::parse);
        transitions.fold(Self::default(), Self::with)
    }

    /// Adds one, in place of what there was for the same property.
    pub fn with(mut self, transition: StyleTransition) -> Self {
        self.transitions
            .retain(|other| other.property != transition.property);
        self.transitions.push(transition);
        self
    }

    /// `animations.get(property)`.
    pub fn get(&self, property: &str) -> Option<Animation> {
        let found = self
            .transitions
            .iter()
            .find(|transition| transition.property == property);
        found.map(|transition| transition.animation)
    }

    /// `animations`.
    pub fn iter(&self) -> impl Iterator<Item = &StyleTransition> {
        self.transitions.iter()
    }
}

impl Display for Transition {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (
            at,
            StyleTransition {
                property,
                animation,
            },
        ) in self.transitions.iter().enumerate()
        {
            let Animation {
                duration,
                delay,
                ease,
            } = animation;
            let separator = if at == 0 { "" } else { ", " };
            write!(f, "{separator}{property} {duration} {ease:?} {delay}")?;
        }
        Ok(())
    }
}

/// `TransitionProperty.shouldTriggerTransition` — not for a property that can only jump, and not into or
/// out of an animation, which has its own way there.
pub fn triggers_transition(
    property: &Property,
    old: Option<&StyleSlot>,
    new: Option<&StyleSlot>,
) -> bool {
    let is_animated =
        |slot: Option<&StyleSlot>| slot.is_some_and(|slot| slot.origin == StyleOrigin::Animation);
    property.allows_transition() && !is_animated(old) && !is_animated(new)
}

/// `TransitionAnimation<T>` — a property on its way from one value to another.
pub struct TransitionAnimation {
    current: StyleValue,
    subscription: Subscription,
}

impl TransitionAnimation {
    /// `play`. The caller keeps the result in `bag`, where the frames find it.
    pub(super) fn play(
        bag: &StyleBag,
        engine: &AnimationEngine,
        property: PropertyId,
        animation: Animation,
        from: StyleValue,
        to: StyleValue,
    ) -> Self {
        let frames = KeyFrames::between(StyleValue::interpolate, from.clone(), to);
        let handler = TransitionHandler {
            bag: bag.downgrade(),
            owner: bag.owner(),
            property,
        };
        let executors = vec![KFExecutor::new(frames, handler)];
        let subscription = engine.play(KeyFrameAnimation {
            animation,
            executors,
        });
        Self {
            current: from,
            subscription,
        }
    }

    /// `getCurrentValue`.
    pub fn current(&self) -> &StyleValue {
        &self.current
    }

    /// Moves on to `value`, and returns the one before.
    pub(super) fn advance(&mut self, value: StyleValue) -> StyleValue {
        std::mem::replace(&mut self.current, value)
    }

    /// `stop` — ends it where it is, and says where that was.
    pub(super) fn stop(mut self) -> StyleValue {
        self.subscription.unsubscribe();
        self.current
    }
}

struct TransitionHandler {
    bag: WeakStyleBag,
    owner: Rc<dyn Any>,
    property: PropertyId,
}

impl IFrameValueHandler<StyleValue> for TransitionHandler {
    fn accept(&mut self, _: &Interpolator, value: StyleValue) {
        if let Some(bag) = self.bag.upgrade() {
            bag.on_transition_update(self.property, value);
        }
    }

    fn on_finished(&mut self, _: &Interpolator) {
        if let Some(bag) = self.bag.upgrade() {
            bag.on_transition_finished(self.property);
        }
    }

    fn owner(&self) -> Option<Rc<dyn Any>> {
        Some(Rc::clone(&self.owner))
    }
}

/// `onInterpolate`.
type FrameHook = Rc<dyn Fn(&Interpolator, &StyleBag)>;
/// `onFinished`.
type FinishHook = Rc<dyn Fn(&StyleBag)>;

/// `StyleAnimation` — takes some properties of some elements through key frames.
///
/// While it runs, its values are at [`StyleOrigin::Animation`], over everything but the important ones.
/// The last of them then stays as an inline value.
#[derive(Clone)]
pub struct StyleAnimation {
    /// `duration`, `delay` and `ease`. One second, linear, at once.
    pub timing: Animation,
    /// `animationOrigin` — the layer of the running values.
    pub animation_origin: StyleOrigin,
    /// `origin` — the layer the last value stays at.
    pub origin: StyleOrigin,
    /// `specificity` of the value that stays.
    pub specificity: i32,
    /// `sourceOrder` of the value that stays.
    pub source_order: u32,
    targets: Vec<StyleBag>,
    properties: Vec<(PropertyId, Vec<(f32, StyleValue)>)>,
    on_interpolate: Option<FrameHook>,
    on_finished: Option<FinishHook>,
}

impl Default for StyleAnimation {
    fn default() -> Self {
        Self {
            timing: Animation {
                duration: 1.0,
                delay: 0.0,
                ease: Eases::LINEAR,
            },
            animation_origin: StyleOrigin::Animation,
            origin: StyleOrigin::Inline,
            specificity: 0,
            source_order: 0,
            targets: Vec::new(),
            properties: Vec::new(),
            on_interpolate: None,
            on_finished: None,
        }
    }
}

impl StyleAnimation {
    /// `StyleAnimation.of(mui)`, with this timing.
    pub fn new(timing: Animation) -> Self {
        Self {
            timing,
            ..Self::default()
        }
    }

    /// `select` — adds an element, once.
    pub fn target(mut self, bag: &StyleBag) -> Self {
        if !self.targets.contains(bag) {
            self.targets.push(bag.clone());
        }
        self
    }

    /// `style(property, pairs...)` — values at fractions of the way. Where there is none for 0 or 1, the
    /// element's own value at the start stands in.
    pub fn frames(
        mut self,
        property: PropertyId,
        frames: impl IntoIterator<Item = (f32, StyleValue)>,
    ) -> Self {
        let mut frames: Vec<_> = frames.into_iter().collect();
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.properties.retain(|(other, _)| *other != property);
        self.properties.push((property, frames));
        self
    }

    /// `style(property, value)` — from what it is to `value`.
    pub fn to(self, property: PropertyId, value: impl Into<StyleValue>) -> Self {
        self.frames(property, [(1.0, value.into())])
    }

    /// `lss(property, value)` — [`to`](Self::to) a value given as LSS text. Ignored when either is not
    /// known.
    pub fn lss(self, registry: &PropertyRegistry, name: &str, raw: &str) -> Self {
        let id = registry.by_name(name);
        let value = id.and_then(|id| registry.get(id)?.parse(raw));
        match id.zip(value) {
            Some((id, value)) => self.to(id, value),
            None => self,
        }
    }

    /// `onInterpolate` — called for each target after each frame of each property.
    pub fn on_interpolate(self, hook: impl Fn(&Interpolator, &StyleBag) + 'static) -> Self {
        Self {
            on_interpolate: Some(Rc::new(hook)),
            ..self
        }
    }

    /// `onFinished` — called for each target when each property is done.
    pub fn on_finished(self, hook: impl Fn(&StyleBag) + 'static) -> Self {
        Self {
            on_finished: Some(Rc::new(hook)),
            ..self
        }
    }

    /// `start`. A property a target does not have, or a value it does not take, is left out.
    /// Unsubscribing stops the animation where it is, and its last frame stays.
    pub fn start(&self, engine: &AnimationEngine) -> Subscription {
        let mut executors = Vec::new();
        for bag in &self.targets {
            for (property, frames) in &self.properties {
                executors.extend(self.executor(bag, *property, frames.clone()));
            }
        }
        if executors.is_empty() {
            return Subscription::noop();
        }
        engine.play(KeyFrameAnimation {
            animation: self.timing,
            executors,
        })
    }

    fn executor(
        &self,
        bag: &StyleBag,
        property: PropertyId,
        mut frames: Vec<(f32, StyleValue)>,
    ) -> Option<KFExecutor> {
        let declared = bag.registry().get(property)?;
        if !frames
            .iter()
            .all(|(_, value)| declared.kind().accepts(value))
        {
            return None;
        }
        let own = bag.winner(property).and_then(|slot| slot.value);
        let own = own.unwrap_or_else(|| declared.initial().clone());
        if frames.first().is_none_or(|(at, _)| *at != 0.0) {
            frames.insert(0, (0.0, own.clone()));
        }
        if frames.last().is_none_or(|(at, _)| *at != 1.0) {
            frames.push((1.0, own));
        }
        let last = StyleSlot {
            origin: self.origin,
            specificity: self.specificity,
            source_order: self.source_order,
            value: frames.last().map(|(_, value)| value.clone()),
        };
        let handler = StyleAnimationHandler {
            bag: bag.downgrade(),
            owner: bag.owner(),
            property,
            origin: self.animation_origin,
            last,
            on_interpolate: self.on_interpolate.clone(),
            on_finished: self.on_finished.clone(),
        };
        Some(KFExecutor::new(
            KeyFrames::of(StyleValue::interpolate, frames)?,
            handler,
        ))
    }
}

struct StyleAnimationHandler {
    bag: WeakStyleBag,
    owner: Rc<dyn Any>,
    property: PropertyId,
    origin: StyleOrigin,
    last: StyleSlot,
    on_interpolate: Option<FrameHook>,
    on_finished: Option<FinishHook>,
}

impl IFrameValueHandler<StyleValue> for StyleAnimationHandler {
    fn accept(&mut self, interpolator: &Interpolator, value: StyleValue) {
        let Some(bag) = self.bag.upgrade() else {
            return;
        };
        bag.on_animation_update(self.origin, self.property, value);
        if let Some(hook) = &self.on_interpolate {
            hook(interpolator, &bag);
        }
    }

    fn on_finished(&mut self, _: &Interpolator) {
        let Some(bag) = self.bag.upgrade() else {
            return;
        };
        bag.on_animation_finished(self.origin, self.property, self.last.clone());
        if let Some(hook) = &self.on_finished {
            hook(&bag);
        }
    }

    fn owner(&self) -> Option<Rc<dyn Any>> {
        Some(Rc::clone(&self.owner))
    }
}

#[cfg(test)]
mod tests {
    use super::super::engine::fixture::{Ui, Widget};
    use super::super::engine::{Style, StyleChange};
    use super::super::values::Length;
    use super::*;
    use serde_json::{Value, json};
    use std::cell::{Cell, RefCell};

    const OPACITY: PropertyId = PropertyRegistry::OPACITY;
    const WIDTH: PropertyId = PropertyRegistry::WIDTH;

    fn seconds(duration: f32) -> Animation {
        Animation {
            duration,
            delay: 0.0,
            ease: Eases::LINEAR,
        }
    }

    /// The new value of every computed change of `property`.
    fn log(widget: &Widget, wanted: PropertyId) -> Rc<RefCell<Vec<Value>>> {
        let log = Rc::new(RefCell::new(Vec::new()));
        let entries = Rc::clone(&log);
        widget.bag().add_listener(move |change| match change {
            StyleChange::Computed { property, new, .. } if property == wanted => {
                entries
                    .borrow_mut()
                    .push(new.map_or(Value::Null, StyleValue::to_json));
            }
            _ => {}
        });
        log
    }

    /// A button fading from 0.25 to 0.75 over ten seconds, from when it is hovered.
    fn fading_button() -> (Ui, Widget) {
        let ui = Ui::new();
        let button = ui.add(None, "button");
        ui.add_sheet(
            "button { opacity: 0.25; width: 1; transition: opacity 10; }
             button:hover { opacity: 0.75; width: 2; }",
        );
        ui.frame(0.0);
        (ui, button)
    }

    #[test]
    fn a_transition_is_at_the_old_value_at_zero_and_the_new_one_at_one() {
        let (ui, button) = fading_button();
        let changes = log(&button, OPACITY);
        ui.set_class(&button, "__hovered__", true);
        ui.settle();
        assert!(button.bag().is_transitioning(OPACITY));
        button.expect(&[("opacity", json!(0.25)), ("width", json!("2px"))]);

        // The first frame is t = 0, whenever it comes.
        ui.frame(1.0);
        button.expect(&[("opacity", json!(0.25))]);
        assert!(changes.borrow().is_empty());
        ui.frame(6.0);
        button.expect(&[("opacity", json!(0.5))]);
        ui.frame(11.0);
        button.expect(&[("opacity", json!(0.75))]);
        assert!(!button.bag().is_transitioning(OPACITY));
        ui.frame(20.0);
        assert_eq!(changes.take(), [json!(0.5), json!(0.75)]);
    }

    #[test]
    fn a_transition_turned_around_starts_from_where_it_was() {
        let (ui, button) = fading_button();
        ui.set_class(&button, "__hovered__", true);
        ui.frame(0.0);
        ui.frame(0.0);
        ui.frame(5.0);
        button.expect(&[("opacity", json!(0.5))]);
        ui.set_class(&button, "__hovered__", false);
        ui.settle();
        button.expect(&[("opacity", json!(0.5))]);
        ui.frame(5.0);
        ui.frame(10.0);
        button.expect(&[("opacity", json!(0.375))]);
        ui.frame(15.0);
        button.expect(&[("opacity", json!(0.25))]);
    }

    #[test]
    fn a_change_without_a_transition_ends_the_one_running() {
        let (ui, button) = fading_button();
        ui.set_class(&button, "__hovered__", true);
        ui.settle();
        ui.frame(0.0);
        ui.frame(5.0);
        let style = Style::new(button.bag().clone());
        style.set(PropertyRegistry::TRANSITION, Transition::default());
        style.set(OPACITY, 0.125_f32);
        ui.settle();
        button.expect(&[("opacity", json!(0.125))]);
        ui.frame(50.0);
        button.expect(&[("opacity", json!(0.125))]);
    }

    #[test]
    fn a_property_nothing_sets_moves_from_and_to_its_initial_value() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet("a { transition: opacity 2; } .faint { opacity: 0; }");
        ui.set_class(&widget, "faint", true);
        ui.settle();
        ui.frame(0.0);
        ui.frame(1.0);
        widget.expect(&[("opacity", json!(0.5))]);
        ui.frame(2.0);
        ui.set_class(&widget, "faint", false);
        ui.settle();
        ui.frame(2.0);
        ui.frame(3.0);
        widget.expect(&[("opacity", json!(0.5))]);
        ui.frame(4.0);
        // There, it is again a property nothing sets.
        widget.expect(&[("opacity", Value::Null)]);
    }

    #[test]
    fn what_can_only_jump_does_not_transition() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet(
            "a { transition: display 5, width 0; width: 1; } .x { display: none; width: 2; }",
        );
        ui.set_class(&widget, "x", true);
        ui.settle();
        widget.expect(&[("display", json!("none")), ("width", json!("1px"))]);
        // One that takes no time is over in its first frame.
        ui.frame(0.0);
        widget.expect(&[("width", json!("2px"))]);
    }

    #[test]
    fn an_animation_goes_through_its_frames_and_leaves_the_last_inline() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet("a { opacity: 0; transition: opacity 5; }");
        let changes = log(&widget, OPACITY);
        let done = Rc::new(Cell::new(0));
        let counter = Rc::clone(&done);
        StyleAnimation::new(seconds(10.0))
            .target(widget.bag())
            .target(widget.bag())
            .frames(OPACITY, [(1.0, 0.5_f32.into()), (0.5, 1.0_f32.into())])
            .on_finished(move |_| counter.set(counter.get() + 1))
            .start(&ui.animations);

        for (at, expected) in [(0.0, 0.0), (2.5, 0.5), (5.0, 1.0), (7.5, 0.75), (10.0, 0.5)] {
            ui.frame(at);
            widget.expect(&[("opacity", json!(expected))]);
        }
        assert_eq!(done.get(), 1);
        // Neither the end of the animation nor its frames start the transition.
        assert!(!widget.bag().is_transitioning(OPACITY));
        assert_eq!(
            changes.take(),
            [json!(0.5), json!(1.0), json!(0.75), json!(0.5)]
        );
        let slots = widget.bag().candidates(OPACITY);
        let origins: Vec<_> = slots.iter().map(|slot| slot.origin).collect();
        assert_eq!(origins, [StyleOrigin::Stylesheet, StyleOrigin::Inline]);
    }

    #[test]
    fn frames_without_ends_start_and_stop_at_the_elements_own_value() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        Style::new(widget.bag().clone()).set(WIDTH, Length::Px(4.0));
        let hops = Rc::new(Cell::new(0));
        let counter = Rc::clone(&hops);
        StyleAnimation::new(seconds(2.0))
            .target(widget.bag())
            .frames(WIDTH, [(0.5, Length::Px(8.0).into())])
            .on_interpolate(move |_, _| counter.set(counter.get() + 1))
            .start(&ui.animations);
        for (at, expected) in [(0.0, "4px"), (0.5, "6px"), (1.0, "8px"), (2.0, "4px")] {
            ui.frame(at);
            widget.expect(&[("width", json!(expected))]);
        }
        assert_eq!(hops.get(), 4);
    }

    #[test]
    fn into_and_out_of_an_animation_there_is_no_transition() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        ui.add_sheet("a { opacity: 0; transition: opacity 5; }");
        let animated = Style::new(widget.bag().clone()).at(StyleOrigin::Animation);
        animated.set(OPACITY, 1.0_f32);
        ui.settle();
        widget.expect(&[("opacity", json!(1.0))]);
        animated.unset(OPACITY);
        ui.settle();
        widget.expect(&[("opacity", json!(0.0))]);
        assert!(!widget.bag().is_transitioning(OPACITY));
    }

    #[test]
    fn an_important_value_is_not_animated_over() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        Style::new(widget.bag().clone())
            .at(StyleOrigin::Important)
            .set(OPACITY, 0.5_f32);
        ui.settle();
        let animation = StyleAnimation::new(seconds(1.0))
            .target(widget.bag())
            .to(OPACITY, 0.0_f32);
        let mut subscription = animation.start(&ui.animations);
        ui.frame(0.0);
        ui.frame(0.5);
        widget.expect(&[("opacity", json!(0.5))]);
        subscription.unsubscribe();
        ui.frame(1.0);
        assert_eq!(
            widget.bag().candidates(OPACITY).last().unwrap().origin,
            StyleOrigin::Animation
        );
    }

    #[test]
    fn an_animation_of_nothing_does_nothing() {
        let ui = Ui::new();
        let widget = ui.add(None, "a");
        let animation = StyleAnimation::default().target(widget.bag());
        assert!(!animation.start(&ui.animations).is_active());
        let animation = animation.lss(&ui.registry, "opacity", "half");
        let animation = animation.lss(&ui.registry, "glow", "1");
        assert!(!animation.start(&ui.animations).is_active());
        let known = animation.clone().lss(&ui.registry, "opacity", "0.5");
        assert!(known.start(&ui.animations).is_active());
        // Of the wrong kind.
        assert!(!animation.to(OPACITY, 1).start(&ui.animations).is_active());
    }

    #[test]
    fn an_animation_does_not_keep_its_element() {
        let ui = Ui::new();
        let bag = StyleBag::new(&ui.registry);
        StyleAnimation::new(seconds(1.0))
            .target(&bag)
            .to(OPACITY, 0.0_f32)
            .start(&ui.animations);
        let weak = bag.downgrade();
        drop(bag);
        assert!(weak.upgrade().is_none());
        ui.frame(0.0);
        ui.frame(1.0);
    }

    #[test]
    fn a_transition_moves_with_its_element_to_another_engine() {
        let (ui, button) = fading_button();
        let other = ui.add(None, "a");
        ui.set_class(&button, "__hovered__", true);
        ui.settle();
        ui.frame(0.0);
        // Made two seconds in, so that its clock is behind.
        let elsewhere = AnimationEngine::new(ui.at(2.0));
        let animations = &ui.animations;
        animations.hand_over(&elsewhere, |owner| other.bag().owns(owner));
        ui.frame(5.0);
        button.expect(&[("opacity", json!(0.5))]);
        animations.hand_over(&elsewhere, |owner| button.bag().owns(owner));
        ui.frame(7.5);
        button.expect(&[("opacity", json!(0.5))]);
        elsewhere.update_frame(ui.at(7.5));
        button.expect(&[("opacity", json!(0.625))]);
        elsewhere.update_frame(ui.at(10.0));
        button.expect(&[("opacity", json!(0.75))]);
        assert!(!button.bag().is_transitioning(OPACITY));
    }

    #[test]
    fn of_two_transitions_for_a_property_the_later_counts() {
        let transition = Transition::parse("a 1, b 2 nonsense, a 3 SINE_OUT, , c, d x");
        assert_eq!(transition.to_string(), "b 2 LINEAR 0, a 3 SINE_OUT 0");
        assert_eq!(transition.iter().count(), 2);
        assert_eq!(transition.get("c"), None);
    }
}
