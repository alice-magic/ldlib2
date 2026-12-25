//! `utils.animation` — key frames, the runtime that plays them, and the engine that owns the clock.
//!
//! An [`Animation`] says how long and how eased, [`KeyFrames`] says which value belongs to which
//! fraction of the way, and an [`IFrameValueHandler`] receives the values. A [`KeyFrameAnimation`]
//! ties any number of those pairs to one timing, and an [`AnimationEngine`] plays it. The timing
//! itself is [`Interpolator`]'s, as it is in Java.
//!
//! # What replaced what
//!
//! | Java | Rust | Why |
//! |---|---|---|
//! | `Util.getNanos()` | an [`Instant`] argument to [`AnimationEngine::update_frame`] | the crate's rule for randomness, applied to time: a hidden clock cannot be tested |
//! | `KFExecutor<T>` in a `KFExecutor<?>[]` | [`KFExecutor`], which forgets `T` when it is built | Rust has no wildcard type |
//! | `AnimationRuntime` passed to a handler | its [`Interpolator`] | the runtime owns the handler, so it cannot also lend itself to it; the interpolator is all it had to show |
//! | `IValueInterpolator<T>` | a closure, `Fn(&T, &T, f32) -> T` | |
//! | `Object owner()` | `Option<Rc<dyn Any>>` | |
//! | `IEase` | [`Eases`] | [`Interpolator`] already settled on the named eases |
//! | an empty `KeyFrames` throwing | [`KeyFrames::of`] returning `None` | |
//!
//! # Handlers may do anything
//!
//! An animation that closes a dialog when it finishes goes on to start, cancel and hand over other
//! animations on the very engine that is calling it. Java survives that by walking a copy of its
//! list. Here the engine is a shared handle with its state behind `RefCell`s, and none of them is
//! borrowed while a handler runs, so the same calls work.

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::math::{Eases, Interpolator};
use crate::syncdata::Subscription;

/// `animation.Animation` — the timing of an animation, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Animation {
    pub duration: f32,
    pub delay: f32,
    pub ease: Eases,
}

/// `IValueInterpolator` — the value `fraction` of the way between two others.
type ValueInterpolator<T> = Box<dyn Fn(&T, &T, f32) -> T>;

/// `animation.KeyFrames` — values pinned to fractions of an animation, at least one of them.
pub struct KeyFrames<T> {
    /// Sorted by time, each time once.
    frames: Vec<(f32, T)>,
    interpolator: ValueInterpolator<T>,
}

impl<T: Clone> KeyFrames<T> {
    /// `KeyFrames.of(interpolator, keyframes...)` — in any order. Of two at the same time the first
    /// is kept, as Java's `TreeSet` does. `None` when there are none.
    pub fn of(
        interpolator: impl Fn(&T, &T, f32) -> T + 'static,
        frames: impl IntoIterator<Item = (f32, T)>,
    ) -> Option<Self> {
        let mut frames: Vec<_> = frames.into_iter().collect();
        // `total_cmp` is `Float.compare`, except that a NaN with its sign bit set sorts first.
        frames.sort_by(|a, b| a.0.total_cmp(&b.0));
        frames.dedup_by(|later, earlier| later.0.total_cmp(&earlier.0).is_eq());
        (!frames.is_empty()).then(|| Self {
            frames,
            interpolator: Box::new(interpolator),
        })
    }

    /// `KeyFrames.of(interpolator, from, to)` — one value at each end.
    pub fn between(interpolator: impl Fn(&T, &T, f32) -> T + 'static, from: T, to: T) -> Self {
        Self {
            frames: vec![(0.0, from), (1.0, to)],
            interpolator: Box::new(interpolator),
        }
    }

    /// `getValue` — the value at `time`. Before the first key frame that is the first one's value,
    /// and after the last the last one's.
    pub fn value(&self, time: f32) -> T {
        let frames = &self.frames;
        let next = frames.partition_point(|(at, _)| at.total_cmp(&time).is_lt());
        let Some((ceiling_time, ceiling)) = frames.get(next) else {
            return frames[frames.len() - 1].1.clone();
        };
        if next == 0 || ceiling_time.total_cmp(&time).is_eq() {
            return ceiling.clone();
        }
        let (floor_time, floor) = &frames[next - 1];
        let fraction = (time - floor_time) / (ceiling_time - floor_time);
        (self.interpolator)(floor, ceiling, fraction)
    }
}

/// `animation.IFrameValueHandler` — receives the values of one set of [`KeyFrames`].
pub trait IFrameValueHandler<T> {
    /// The value for this frame.
    fn accept(&mut self, interpolator: &Interpolator, value: T);

    /// Called once, after the last value. Not called for an animation that is cancelled.
    fn on_finished(&mut self, interpolator: &Interpolator);

    /// What this handler animates, for [`AnimationEngine::hand_over`] to recognise. Asked for once,
    /// when the [`KFExecutor`] is built.
    fn owner(&self) -> Option<Rc<dyn Any>> {
        None
    }
}

/// Applies a frame, or finishes when there is no fraction to apply.
type Step = Box<dyn FnMut(&Interpolator, Option<f32>)>;

/// `animation.KFExecutor` — [`KeyFrames`] joined to their handler, with the value type erased.
pub struct KFExecutor {
    step: Step,
    owner: Option<Rc<dyn Any>>,
}

impl KFExecutor {
    /// `new KFExecutor(keyFrames, handler)`.
    pub fn new<T: Clone + 'static>(
        key_frames: KeyFrames<T>,
        mut handler: impl IFrameValueHandler<T> + 'static,
    ) -> Self {
        Self {
            owner: handler.owner(),
            step: Box::new(move |interpolator, lerp| match lerp {
                Some(lerp) => handler.accept(interpolator, key_frames.value(lerp)),
                None => handler.on_finished(interpolator),
            }),
        }
    }
}

/// `animation.KeyFrameAnimation` — everything one call to [`AnimationEngine::play`] drives.
pub struct KeyFrameAnimation {
    pub animation: Animation,
    pub executors: Vec<KFExecutor>,
}

/// `animation.AnimationRuntime` — one animation being played, against a clock read in seconds.
pub struct AnimationRuntime {
    executors: Vec<KFExecutor>,
    delay: f32,
    initial_time: f32,
    interpolator: Interpolator,
    /// Where the interpolator leaves its value for [`AnimationRuntime::update`] to pick up.
    lerp: Rc<Cell<Option<f32>>>,
}

impl AnimationRuntime {
    /// Starts the delay at `initial_time`. The run itself starts at the first update after it.
    pub fn new(initial_time: f32, animation: KeyFrameAnimation) -> Self {
        let timing = animation.animation;
        let lerp = Rc::new(Cell::new(None));
        let write = Rc::clone(&lerp);
        Self {
            executors: animation.executors,
            delay: timing.delay,
            initial_time,
            interpolator: Interpolator::new(0.0, 1.0, timing.duration, timing.ease, move |value| {
                write.set(Some(value))
            }),
            lerp,
        }
    }

    /// Advances to `current_time`. Does nothing during the delay or once finished.
    pub fn update(&mut self, current_time: f32) {
        if self.delay > current_time - self.initial_time {
            return;
        }
        self.interpolator.update(current_time);
        let Some(lerp) = self.lerp.take() else {
            return;
        };
        for executor in &mut self.executors {
            (executor.step)(&self.interpolator, Some(lerp));
        }
        if self.is_finished() {
            for executor in &mut self.executors {
                (executor.step)(&self.interpolator, None);
            }
        }
    }

    /// `isFinished`.
    pub fn is_finished(&self) -> bool {
        self.interpolator.is_finished()
    }

    /// `getInterpolator`.
    pub fn interpolator(&self) -> &Interpolator {
        &self.interpolator
    }

    /// `shiftClock` — moves this, delay included, onto a clock reading `offset` seconds more. See
    /// [`Interpolator::shift_clock`].
    pub fn shift_clock(&mut self, offset: f32) {
        self.initial_time += offset;
        self.interpolator.shift_clock(offset);
    }
}

/// How far a [`Playback`] has got.
#[derive(Default)]
enum Stage {
    /// Waiting for its first frame.
    Queued(KeyFrameAnimation),
    Running(AnimationRuntime),
    /// Finished, or out of its slot while its handlers run.
    #[default]
    Taken,
}

/// `AnimationEngine.Playback` — one scheduled animation.
struct Playback {
    owners: Vec<Rc<dyn Any>>,
    /// The engine playing this right now, which [`AnimationEngine::hand_over`] can change. Dangling
    /// once it has finished or been cancelled.
    engine: RefCell<Weak<EngineState>>,
    stage: RefCell<Stage>,
    /// Clock offset still to be applied. A handler may hand over the animation that is calling it,
    /// whose runtime is out of reach until it returns.
    pending_shift: Cell<f32>,
}

impl Playback {
    fn is_on(&self, engine: &AnimationEngine) -> bool {
        std::ptr::eq(self.engine.borrow().as_ptr(), Rc::as_ptr(&engine.0))
    }

    /// Takes this off whichever engine holds it. Harmless once it has ended.
    fn cancel(&self) {
        if let Some(engine) = self.engine.take().upgrade() {
            let mut playing = engine.playing.borrow_mut();
            playing.retain(|other| !std::ptr::eq(&**other, self));
        }
    }
}

struct EngineState {
    start_time: Instant,
    /// Java keeps the queued ones in a list of their own. A frame walks a copy taken before it calls
    /// anyone, so one queued during a frame waits for the next either way.
    playing: RefCell<Vec<Rc<Playback>>>,
}

/// `animation.AnimationEngine` — plays animations, one frame at a time.
///
/// A clone is another handle on the same engine, which is how a handler gets to use the engine that
/// is calling it. Such a handler keeps the engine alive until its animation ends, and there is no
/// garbage collector to notice, so cancel it when the UI goes away first.
#[derive(Clone)]
pub struct AnimationEngine(Rc<EngineState>);

impl AnimationEngine {
    /// An engine whose clock reads zero at `now`.
    pub fn new(now: Instant) -> Self {
        Self(Rc::new(EngineState {
            start_time: now,
            playing: RefCell::default(),
        }))
    }

    /// `getAppTime` — the seconds from the engine's start to `now`.
    pub fn app_time(&self, now: Instant) -> f32 {
        now.saturating_duration_since(self.0.start_time)
            .as_secs_f32()
    }

    /// `play` — starts `animation` on the next frame. Unsubscribing cancels it, wherever it has been
    /// handed over to since. Dropping the subscription does not.
    pub fn play(&self, animation: KeyFrameAnimation) -> Subscription {
        let playback = Rc::new(Playback {
            owners: animation
                .executors
                .iter()
                .filter_map(|executor| executor.owner.clone())
                .collect(),
            engine: RefCell::new(Rc::downgrade(&self.0)),
            stage: RefCell::new(Stage::Queued(animation)),
            pending_shift: Cell::new(0.0),
        });
        // Weak, because a handler that keeps its own subscription would otherwise keep itself alive.
        let handle = Rc::downgrade(&playback);
        self.0.playing.borrow_mut().push(playback);
        Subscription::new(move || {
            if let Some(playback) = handle.upgrade() {
                playback.cancel();
            }
        })
    }

    /// `updateFrame` — advances every animation to `now`.
    pub fn update_frame(&self, now: Instant) {
        let time = self.app_time(now);
        // Queued ones go behind any handed over since: the later of two to start has the last word.
        let is_queued =
            |playback: &Rc<Playback>| matches!(*playback.stage.borrow(), Stage::Queued(_));
        self.0.playing.borrow_mut().sort_by_key(is_queued);
        let frame = self.0.playing.borrow().clone();
        for playback in &frame {
            let stage = match playback.stage.take() {
                Stage::Queued(animation) => Stage::Running(AnimationRuntime::new(time, animation)),
                started => started,
            };
            playback.stage.replace(stage);
        }

        for playback in &frame {
            // An earlier handler in this same walk may have cancelled it or handed it over.
            if !playback.is_on(self) {
                continue;
            }
            let Stage::Running(mut runtime) = playback.stage.take() else {
                continue;
            };
            runtime.shift_clock(playback.pending_shift.take());
            runtime.update(time);
            if runtime.is_finished() {
                playback.engine.take();
            } else {
                playback.stage.replace(Stage::Running(runtime));
            }
        }
        self.sweep();
    }

    /// `handOver` — moves every animation driving something `moved` accepts to `destination`, with
    /// the progress it has made.
    ///
    /// An engine only advances while its own UI is drawn. When an element tree is re-hosted by
    /// another UI, its running animations would stay behind in an engine nobody updates any more and
    /// never finish. Moved across, one that is three quarters done stays three quarters done, and one
    /// whose time ran out meanwhile finishes on the destination's next frame.
    pub fn hand_over(
        &self,
        destination: &AnimationEngine,
        mut moved: impl FnMut(&Rc<dyn Any>) -> bool,
    ) {
        if Rc::ptr_eq(&self.0, &destination.0) {
            return;
        }
        // What the destination's clock reads beyond this one's, at any instant.
        let (here, there) = (self.0.start_time, destination.0.start_time);
        let offset = here.saturating_duration_since(there).as_secs_f32()
            - there.saturating_duration_since(here).as_secs_f32();

        let playing = self.0.playing.borrow().clone();
        for playback in &playing {
            if !playback.is_on(self) || !playback.owners.iter().any(&mut moved) {
                continue;
            }
            playback.engine.replace(Rc::downgrade(&destination.0));
            // A queued one has no clock to convert: it starts on whichever engine draws it first.
            if !matches!(*playback.stage.borrow(), Stage::Queued(_)) {
                let shift = &playback.pending_shift;
                shift.set(shift.get() + offset);
            }
            destination.0.playing.borrow_mut().push(Rc::clone(playback));
        }
        self.sweep();
    }

    /// Drops whatever has finished or left. Once per frame, because removing each on the spot would
    /// be quadratic when a style change ends a transition on every element.
    fn sweep(&self) {
        let mut playing = self.0.playing.borrow_mut();
        playing.retain(|playback| playback.is_on(self));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;
    use std::time::Duration;

    fn lerp(from: &f32, to: &f32, fraction: f32) -> f32 {
        from + (to - from) * fraction
    }

    /// What a handler has been told, readable from outside.
    #[derive(Clone, Default)]
    struct Log {
        values: Rc<RefCell<Vec<f32>>>,
        finished: Rc<Cell<u32>>,
    }

    impl Log {
        /// Asserts the values received since the last call.
        #[track_caller]
        fn expect(&self, expected: &[f32]) {
            let values = self.values.take();
            let is_close = |(a, b): (&f32, &f32)| (a - b).abs() < 1e-2;
            assert!(
                values.len() == expected.len() && values.iter().zip(expected).all(is_close),
                "{values:?} is not {expected:?}"
            );
        }
    }

    /// Logs, then runs a hook, as a handler that touches the engine would.
    struct Recorder {
        log: Log,
        owner: Option<Rc<dyn Any>>,
        on_value: Box<dyn FnMut()>,
        on_end: Box<dyn FnMut()>,
    }

    impl IFrameValueHandler<f32> for Recorder {
        fn accept(&mut self, _: &Interpolator, value: f32) {
            self.log.values.borrow_mut().push(value);
            (self.on_value)();
        }

        fn on_finished(&mut self, interpolator: &Interpolator) {
            assert!(interpolator.is_finished());
            self.log.finished.set(self.log.finished.get() + 1);
            (self.on_end)();
        }

        fn owner(&self) -> Option<Rc<dyn Any>> {
            self.owner.clone()
        }
    }

    fn recorder(log: &Log) -> Recorder {
        Recorder {
            log: log.clone(),
            owner: None,
            on_value: Box::new(|| {}),
            on_end: Box::new(|| {}),
        }
    }

    fn owned_by(log: &Log, owner: &'static str) -> Recorder {
        Recorder {
            owner: Some(Rc::new(owner)),
            ..recorder(log)
        }
    }

    fn is(owner: &'static str) -> impl Fn(&Rc<dyn Any>) -> bool {
        move |candidate| candidate.downcast_ref::<&str>() == Some(&owner)
    }

    fn linear(duration: f32, delay: f32) -> Animation {
        Animation {
            duration,
            delay,
            ease: Eases::LINEAR,
        }
    }

    /// `0 -> 100`, so a value reads as the percentage done.
    fn timed(animation: Animation, handler: Recorder) -> KeyFrameAnimation {
        let key_frames = KeyFrames::between(lerp, 0.0, 100.0);
        KeyFrameAnimation {
            animation,
            executors: vec![KFExecutor::new(key_frames, handler)],
        }
    }

    /// Ten percent a second.
    fn percent(handler: Recorder) -> KeyFrameAnimation {
        timed(linear(10.0, 0.0), handler)
    }

    /// `at` seconds into the test.
    fn instant(at: f32) -> Instant {
        static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
        *EPOCH + Duration::from_secs_f32(at)
    }

    fn engine_from(at: f32) -> AnimationEngine {
        AnimationEngine::new(instant(at))
    }

    fn update(engine: &AnimationEngine, frames: &[f32]) {
        for at in frames {
            engine.update_frame(instant(*at));
        }
    }

    // ---- key frames ----

    #[test]
    fn a_single_key_frame_holds_everywhere_and_none_is_none() {
        assert!(KeyFrames::<f32>::of(lerp, []).is_none());
        let frames = KeyFrames::of(lerp, [(0.5, 7.0)]).unwrap();
        for time in [-1.0, 0.0, 0.5, 1.0, 9.0, f32::NAN] {
            assert_eq!(frames.value(time), 7.0, "at {time}");
        }
    }

    #[test]
    fn key_frames_interpolate_between_neighbours_and_clamp_outside() {
        // Given out of order: 0 at 0, up to 10 at a quarter, back down to 4 at 1.
        let frames = KeyFrames::of(lerp, [(1.0, 4.0), (0.0, 0.0), (0.25, 10.0)]).unwrap();
        let values = [-0.5, 0.0, 0.125, 0.25, 0.625, 1.0, 1.5].map(|time| frames.value(time));
        assert_eq!(values, [0.0, 0.0, 5.0, 10.0, 7.0, 4.0, 4.0]);
    }

    #[test]
    fn the_first_of_two_key_frames_at_one_time_wins() {
        let frames = KeyFrames::of(lerp, [(0.0, 0.0), (1.0, 1.0), (1.0, 50.0)]).unwrap();
        assert_eq!(frames.value(1.0), 1.0);
        assert_eq!(frames.value(0.5), 0.5);
    }

    // ---- one engine ----

    #[test]
    fn an_engine_plays_an_animation_frame_by_frame() {
        let engine = engine_from(0.0);
        let log = Log::default();
        engine.play(percent(recorder(&log)));
        log.expect(&[]);

        // The first frame claims the clock, wherever it happens to be: the run is from 2 s to 12 s.
        for (at, expected) in [(2.0, 0.0), (4.5, 25.0), (7.0, 50.0), (11.0, 90.0)] {
            update(&engine, &[at]);
            log.expect(&[expected]);
        }
        assert_eq!(log.finished.get(), 0);

        // Once finished it hears nothing more.
        update(&engine, &[12.0, 13.0]);
        log.expect(&[100.0]);
        assert_eq!(log.finished.get(), 1);
        assert!(engine.0.playing.borrow().is_empty());
    }

    #[test]
    fn an_overshot_or_empty_run_lands_exactly_on_the_last_value() {
        let engine = engine_from(0.0);
        let (overshot, empty) = (Log::default(), Log::default());
        engine.play(percent(recorder(&overshot)));
        engine.play(timed(linear(0.0, 0.0), recorder(&empty)));
        update(&engine, &[0.0, 500.0]);
        assert_eq!(overshot.values.take(), [0.0, 100.0]);
        assert_eq!(empty.values.take(), [100.0]);
        assert_eq!((overshot.finished.get(), empty.finished.get()), (1, 1));
    }

    #[test]
    fn the_delay_holds_back_the_first_value() {
        let engine = engine_from(0.0);
        let log = Log::default();
        engine.play(timed(linear(10.0, 3.0), recorder(&log)));
        update(&engine, &[0.0, 1.0, 2.5]);
        log.expect(&[]);
        // The delay is over at exactly 3 s, and the run is measured from the frame that notices.
        update(&engine, &[3.0, 8.0]);
        log.expect(&[0.0, 50.0]);
    }

    #[test]
    fn the_ease_bends_time_before_the_key_frames_see_it() {
        let engine = engine_from(0.0);
        let log = Log::default();
        let key_frames = KeyFrames::of(lerp, [(0.0, 0.0), (0.25, 40.0), (1.0, 100.0)]).unwrap();
        engine.play(KeyFrameAnimation {
            animation: Animation {
                ease: Eases::QUAD_IN,
                ..linear(10.0, 0.0)
            },
            executors: vec![KFExecutor::new(key_frames, recorder(&log))],
        });
        // Half way in time is a quarter of the way eased, which is the middle key frame. Then 0.8
        // squared is 0.64, which is 0.52 of the way from 0.25 to 1: 40 + 60 * 0.52.
        update(&engine, &[0.0, 5.0, 8.0]);
        log.expect(&[0.0, 40.0, 71.2]);
    }

    #[test]
    fn one_animation_drives_values_of_different_types() {
        struct Words(Rc<RefCell<Vec<String>>>);
        impl IFrameValueHandler<String> for Words {
            fn accept(&mut self, _: &Interpolator, value: String) {
                self.0.borrow_mut().push(value);
            }
            fn on_finished(&mut self, _: &Interpolator) {}
        }

        let engine = engine_from(0.0);
        let (log, words) = (Log::default(), Rc::default());
        let mut animation = percent(recorder(&log));
        // `IValueInterpolator.BINARY`.
        let binary =
            |from: &String, to: &String, t: f32| if t < 0.5 { from.clone() } else { to.clone() };
        animation.executors.push(KFExecutor::new(
            KeyFrames::between(binary, "off".to_owned(), "on".to_owned()),
            Words(Rc::clone(&words)),
        ));
        engine.play(animation);
        update(&engine, &[0.0, 4.0, 6.0]);
        log.expect(&[0.0, 40.0, 60.0]);
        assert_eq!(*words.borrow(), ["off", "off", "on"]);
    }

    #[test]
    fn unsubscribing_stops_an_animation_without_finishing_it() {
        let engine = engine_from(0.0);
        let (running, queued) = (Log::default(), Log::default());
        let mut first = engine.play(percent(recorder(&running)));
        update(&engine, &[0.0]);
        let mut second = engine.play(percent(recorder(&queued)));
        first.unsubscribe();
        second.unsubscribe();
        update(&engine, &[20.0]);
        running.expect(&[0.0]);
        queued.expect(&[]);
        assert_eq!((running.finished.get(), queued.finished.get()), (0, 0));
    }

    // ---- handlers that reach back into the engine ----

    #[test]
    fn a_handler_can_play_the_next_animation_when_one_finishes() {
        let engine = engine_from(0.0);
        let (first, second) = (Log::default(), Log::default());
        let on_end = {
            let (engine, second) = (engine.clone(), second.clone());
            move || {
                engine.play(percent(recorder(&second)));
            }
        };
        engine.play(percent(Recorder {
            on_end: Box::new(on_end),
            ..recorder(&first)
        }));
        update(&engine, &[0.0, 10.0]);
        first.expect(&[0.0, 100.0]);
        second.expect(&[]);

        update(&engine, &[11.0, 16.0]);
        second.expect(&[0.0, 50.0]);
    }

    #[test]
    fn a_handler_can_cancel_itself_and_a_later_one_in_the_same_frame() {
        let engine = engine_from(0.0);
        let (first, second) = (Log::default(), Log::default());
        let subscriptions: Rc<RefCell<Vec<Subscription>>> = Rc::default();
        let cancel_all = {
            let subscriptions = Rc::clone(&subscriptions);
            move || {
                for mut subscription in subscriptions.take() {
                    subscription.unsubscribe();
                }
            }
        };
        let canceller = Recorder {
            on_value: Box::new(cancel_all),
            ..recorder(&first)
        };
        let handles = [canceller, recorder(&second)].map(|handler| engine.play(percent(handler)));
        subscriptions.borrow_mut().extend(handles);

        update(&engine, &[0.0, 5.0]);
        first.expect(&[0.0]);
        second.expect(&[]);
        assert!(engine.0.playing.borrow().is_empty());
    }

    #[test]
    fn a_handler_can_hand_over_the_animation_that_is_calling_it() {
        // The destination's clock is 1000 s ahead.
        let (source, destination) = (engine_from(1000.0), engine_from(0.0));
        let log = Log::default();
        let on_value = {
            let (source, destination) = (source.clone(), destination.clone());
            move || source.hand_over(&destination, is("dialog"))
        };
        source.play(percent(Recorder {
            on_value: Box::new(on_value),
            ..owned_by(&log, "dialog")
        }));
        update(&source, &[1000.0, 1002.0]);
        log.expect(&[0.0]);
        update(&destination, &[1005.0]);
        log.expect(&[50.0]);
    }

    // ---- hand over, after `AnimationHandOverTest` ----

    #[test]
    fn a_shifted_clock_keeps_the_progress_already_made() {
        let log = Log::default();
        let mut runtime = AnimationRuntime::new(0.0, percent(recorder(&log)));
        runtime.update(0.0);
        runtime.update(3.0);
        runtime.shift_clock(1000.0);
        runtime.update(1003.0);
        runtime.update(1008.0);
        log.expect(&[0.0, 30.0, 30.0, 80.0]);
        assert!(!runtime.is_finished());
        assert!((runtime.interpolator().normalized_time() - 0.8).abs() < 1e-4);
    }

    #[test]
    fn the_delay_is_carried_across_a_shift_rather_than_restarted() {
        let log = Log::default();
        let mut runtime = AnimationRuntime::new(0.0, timed(linear(10.0, 5.0), recorder(&log)));
        runtime.update(2.0);
        runtime.shift_clock(1000.0);
        runtime.update(1004.0);
        log.expect(&[]);
        runtime.update(1006.0);
        log.expect(&[0.0]);
    }

    #[test]
    fn handing_over_moves_one_animation_and_leaves_the_rest() {
        // The destination started later, so its clock is behind and the offset negative.
        let (source, destination) = (engine_from(0.0), engine_from(4.0));
        let (moving, staying) = (Log::default(), Log::default());
        source.play(percent(owned_by(&moving, "moving")));
        source.play(percent(owned_by(&staying, "staying")));
        source.play(percent(recorder(&staying)));
        update(&source, &[0.0, 4.0]);
        moving.expect(&[0.0, 40.0]);
        staying.expect(&[0.0, 0.0, 40.0, 40.0]);

        // To itself is no move at all, so nothing may double up or drop out.
        source.hand_over(&source.clone(), |_| true);
        source.hand_over(&destination, is("moving"));
        update(&source, &[5.0]);
        moving.expect(&[]);
        staying.expect(&[50.0, 50.0]);

        update(&destination, &[7.0]);
        moving.expect(&[70.0]);
        staying.expect(&[]);
    }

    #[test]
    fn an_animation_whose_time_ran_out_unattended_finishes_on_the_next_frame() {
        let (source, destination) = (engine_from(0.0), engine_from(60.0));
        let log = Log::default();
        source.play(percent(owned_by(&log, "bar")));
        update(&source, &[0.0, 1.0]);
        source.hand_over(&destination, is("bar"));
        update(&destination, &[61.0]);
        log.expect(&[0.0, 10.0, 100.0]);
        assert_eq!(log.finished.get(), 1);
    }

    #[test]
    fn a_queued_animation_starts_on_the_engine_it_was_handed_to() {
        let (source, destination) = (engine_from(0.0), engine_from(1.0));
        let log = Log::default();
        source.play(timed(linear(10.0, 1.0), owned_by(&log, "bar")));
        source.hand_over(&destination, is("bar"));
        update(&source, &[2.0]);
        // Its delay runs from the destination's first frame, untouched by the offset.
        update(&destination, &[3.0]);
        log.expect(&[]);
        update(&destination, &[4.0, 6.0]);
        log.expect(&[0.0, 20.0]);
    }

    #[test]
    fn an_animation_handed_over_goes_before_one_still_queued() {
        let (source, destination) = (engine_from(0.0), engine_from(0.0));
        let log = Log::default();
        source.play(percent(owned_by(&log, "bar")));
        update(&source, &[0.0]);
        destination.play(percent(recorder(&log)));
        source.hand_over(&destination, is("bar"));
        update(&destination, &[5.0, 6.0]);
        log.expect(&[0.0, 50.0, 0.0, 60.0, 10.0]);
    }

    #[test]
    fn cancelling_after_a_hand_over_reaches_the_new_engine() {
        let (source, destination) = (engine_from(0.0), engine_from(0.0));
        let log = Log::default();
        let mut subscription = source.play(percent(owned_by(&log, "bar")));
        update(&source, &[0.0]);
        source.hand_over(&destination, is("bar"));
        subscription.unsubscribe();
        update(&destination, &[5.0]);
        log.expect(&[0.0]);
        assert!(destination.0.playing.borrow().is_empty());
    }

    #[test]
    fn an_animation_survives_a_round_trip_through_json() {
        let json = r#"{"duration":1.5,"delay":0.25,"ease":"EXPO_OUT"}"#;
        let animation: Animation = serde_json::from_str(json).unwrap();
        assert_eq!((animation.duration, animation.delay), (1.5, 0.25));
        assert_eq!(serde_json::to_string(&animation).unwrap(), json);
    }
}
