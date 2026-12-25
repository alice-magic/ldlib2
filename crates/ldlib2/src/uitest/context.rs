//! `TestContext`, `ScenarioRun` and the step machine of `UITestRunner` — a scenario while it runs.
//!
//! # The clock
//!
//! Nothing here asks the system for the time. A scenario begins at zero, every [frame](TestContext::frame)
//! is a sixtieth of a second later than the last, however long it took, and every twentieth of a second is a
//! tick. That is what `VideoClock` does in Java while a video is recorded, and all it takes is that nobody
//! else moves the time: so an animation of a second is over after sixty frames, which take a few
//! milliseconds, a scenario that waits does not wait, and what comes of it is the same on every machine.
//!
//! # Steps
//!
//! A step is a call. It adds a [`StepReport`], does what it does, idles for
//! [`settle_ms`](ScenarioOptions::settle_ms) if that may have changed the UI, and returns. Why it is not an
//! entry in a list is in [`super`].
//!
//! `repeat`, by which a Java step asks to be called again in the next frame, is a loop with a
//! [frame](TestContext::frame) in it. [`TestContext::wait`] is that loop with a limit.

use std::cell::Cell;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};
use std::{any, mem, panic};

use glam::Vec2;

use super::capture::{Capture, CaptureKind};
use super::config::{ErrorPolicy, RunConfig, ScenarioOptions};
use super::game::{HarnessGame, Stage};
use super::input::{Input, InputEvent};
use super::record::{Overlay, Take};
use super::report::{CheckResult, Failure, ScenarioReport, Status, StepKind, StepReport};
use super::target::{self, ElementQuery};
use crate::gui::ui::widget::{ModularUI, UI, UIElement};
use crate::math::Size;
use crate::utils::Rng;

/// Frames a second, but in a take that wants others.
pub(super) const FRAME_RATE: u32 = 60;
/// The most there may be. With more than a frame has nanoseconds for, no time would pass at all.
pub(super) const MAX_FRAME_RATE: u32 = 1_000;
/// Minecraft has twenty of them a second.
const TICK: Duration = Duration::from_millis(50);

/// A frame, for a host that draws it: see [`run_shown`](super::run_shown).
pub struct Shown<'a> {
    /// Whose it is, when there are several [sides](TestContext::as_role). Otherwise empty.
    pub role: &'a str,
    /// What to draw.
    pub ui: &'a ModularUI,
    /// When, by the clock of the harness.
    pub now: Instant,
    /// What to draw on top, while a take records this one.
    pub overlay: Option<Overlay>,
}

/// Is called for every frame.
pub(super) type OnFrame = Rc<dyn Fn(&Shown<'_>)>;

/// Something to do at the end.
type Cleanup = Box<dyn FnOnce(&mut TestContext) -> Result<(), Failure>>;

/// One of those who take part: a screen, a mouse and a keyboard.
#[derive(Default)]
struct Side {
    role: String,
    ui: Option<ModularUI>,
    input: Input,
}

/// `TestContext` — what a scenario has: a UI, the mouse and the keyboard, the time, and a report to write
/// down in what it finds. Its gestures are in [`super::gestures`], what it waits for and checks in
/// [`super::checks`], and what it says to a camera in [`super::record`].
pub struct TestContext {
    /// `options`, which it may change for the steps that follow.
    pub options: ScenarioOptions,
    /// What to make UIs of.
    pub stage: Stage,
    /// The game that [`Self::stage`] is in, unless the scenario put another there.
    pub game: HarnessGame,
    pub(super) report: ScenarioReport,
    pub(super) active: usize,
    pub(super) take: Option<Take>,
    pub(super) record_fps: Option<NonZeroU32>,
    pub(super) frame_rate: u32,
    /// The rate the clock goes at, how many frames it has done so, and when it began.
    pace: (u32, u64, Duration),
    pub(super) rng: Rng,
    sides: Vec<Side>,
    start: Instant,
    elapsed: Duration,
    /// Shared with every [`Port`](super::Port).
    pub(super) ticks: Rc<Cell<u64>>,
    screen: Size,
    gui_scale: u32,
    /// The steps under way, by their place in the report, the innermost last.
    open: Vec<usize>,
    group: Option<String>,
    cleanups: Vec<(String, Cleanup)>,
    is_cleaning: bool,
    on_frame: Option<OnFrame>,
}

impl TestContext {
    /// For a scenario of that name and group, which seeds the randomness of its gestures.
    pub(super) fn new(
        (name, group): (&str, &str),
        options: &ScenarioOptions,
        config: &RunConfig,
        on_frame: Option<OnFrame>,
    ) -> Self {
        let gui_scale = options.gui_scale.unwrap_or(config.gui_scale).max(1);
        let game = HarnessGame {
            gui_scale: gui_scale as f32,
            ..HarnessGame::default()
        };
        // Any number that is another for another name.
        let seed = name.bytes().fold(0_u64, |seed, byte| {
            seed.wrapping_mul(31).wrapping_add(byte.into())
        });
        Self {
            options: options.clone(),
            stage: Stage::new(game.clone()),
            game,
            report: ScenarioReport {
                name: name.to_owned(),
                group: group.to_owned(),
                tags: options.tags.clone(),
                ..ScenarioReport::default()
            },
            active: 0,
            take: None,
            record_fps: config.record_fps,
            frame_rate: FRAME_RATE,
            pace: (FRAME_RATE, 0, Duration::ZERO),
            rng: Rng::from_seed(seed),
            sides: vec![Side::default()],
            start: Instant::now(),
            elapsed: Duration::ZERO,
            ticks: Rc::default(),
            screen: config.screen(gui_scale),
            gui_scale,
            open: Vec::new(),
            group: None,
            cleanups: Vec::new(),
            is_cleaning: false,
            on_frame,
        }
    }

    // ---- the UI ----

    /// `openModularUI` — shows a UI, in place of the one there is.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn open(&mut self, name: &str, ui: UI) -> Result<(), Failure> {
        self.run_step(StepKind::Open, format!("open {name}"), |t| {
            t.leave_ui();
            let ui = ModularUI::new(ui, t.now());
            ui.init(t.screen);
            t.sides[t.active].ui = Some(ui);
            Ok(())
        })
    }

    /// `closeScreen`.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn close(&mut self) -> Result<(), Failure> {
        self.run_step(StepKind::Open, "close", |t| {
            t.leave_ui();
            Ok(())
        })
    }

    fn leave_ui(&mut self) {
        if let Some(ui) = self.sides[self.active].ui.take() {
            ui.close();
        }
    }

    /// `ui` — what is open.
    pub fn ui(&self) -> Option<&ModularUI> {
        self.sides[self.active].ui.as_ref()
    }

    /// `requireUI`.
    ///
    /// # Errors
    ///
    /// When nothing is open.
    pub fn require_ui(&self) -> Result<ModularUI, Failure> {
        let ui = self.ui().cloned();
        ui.ok_or_else(|| Failure::new("No UI is open"))
    }

    /// The size of the screen, in units of the UI.
    pub fn screen(&self) -> Size {
        self.screen
    }

    pub(super) fn gui_scale(&self) -> u32 {
        self.gui_scale
    }

    /// `query` — what a selector matches, to be narrowed down.
    ///
    /// # Errors
    ///
    /// When no UI is open, and for a selector that is not one.
    pub fn query(&self, selector: &str) -> Result<ElementQuery<'_>, Failure> {
        ElementQuery::new(&self.stage, &self.require_ui()?, selector)
    }

    /// `el` — the one element a selector matches.
    ///
    /// # Errors
    ///
    /// Those of [`Self::query`], and when it is none or several.
    pub fn el(&self, selector: &str) -> Result<UIElement, Failure> {
        self.query(selector)?.one()
    }

    /// `count`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::query`].
    pub fn count(&self, selector: &str) -> Result<usize, Failure> {
        Ok(self.query(selector)?.list().len())
    }

    /// `el(selector).text()`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::el`].
    pub fn text(&self, selector: &str) -> Result<String, Failure> {
        Ok(self.stage.text(&self.el(selector)?))
    }

    /// `byPath` — the element a report names.
    pub fn by_path(&self, path: &str) -> Option<UIElement> {
        target::at_path(self.ui()?, path)
    }

    // ---- sides ----

    /// `MPScenarioBuilder.client`, `.server` and `.allClients` — does something as another who takes part,
    /// with a UI, a mouse and a keyboard of their own. All of them are at the same frame, always. See
    /// [`super::wire`].
    ///
    /// # Errors
    ///
    /// Those of `body`.
    pub fn as_role(
        &mut self,
        role: &str,
        body: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let known = self.sides.iter().position(|side| side.role == role);
        let side = known.unwrap_or_else(|| {
            self.sides.push(Side {
                role: role.to_owned(),
                ..Side::default()
            });
            self.sides.len() - 1
        });
        let before = mem::replace(&mut self.active, side);
        let result = body(self);
        self.active = before;
        result
    }

    // ---- time ----

    pub(super) fn now(&self) -> Instant {
        self.start + self.elapsed
    }

    /// Since the scenario began.
    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    /// Turns one frame: the ticks that are due, then animations, styles and layout, as the game does.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn frame(&mut self) -> Result<(), Failure> {
        if self.is_out_of_time() {
            return Err(Failure::new(format!(
                "The scenario is not over after {} ms",
                self.options.scenario_timeout_ms
            )));
        }
        // Counted from where the rate changed, as `VideoClock` does. A sixtieth of a second is no whole number
        // of nanoseconds, and three of them added up are less than a tick.
        if self.pace.0 != self.frame_rate {
            self.pace = (self.frame_rate, 0, self.elapsed);
        }
        self.pace.1 += 1;
        let (rate, frames, since) = self.pace;
        self.elapsed = since + Duration::from_nanos(frames * 1_000_000_000 / u64::from(rate));
        while TICK * self.ticks_as_u32() + TICK <= self.elapsed {
            self.ticks.set(self.ticks.get() + 1);
            for ui in self.sides.iter().filter_map(|side| side.ui.as_ref()) {
                ui.tick();
            }
        }
        let now = self.now();
        let mut has_settled = true;
        for (at, side) in self.sides.iter().enumerate() {
            let Some(ui) = &side.ui else {
                continue;
            };
            has_settled &= ui.frame(now);
            let mut take = self.take.as_mut().filter(|take| take.side == at);
            if let Some(on_frame) = &self.on_frame {
                on_frame(&Shown {
                    role: &side.role,
                    ui,
                    now,
                    overlay: take.as_ref().map(|take| take.overlay()),
                });
            }
            if let Some(take) = &mut take {
                take.frame(&self.stage, ui);
            }
        }
        if !has_settled {
            self.log("Styles and layout keep setting each other off");
        }
        Ok(())
    }

    fn ticks_as_u32(&self) -> u32 {
        u32::try_from(self.ticks.get()).unwrap_or(u32::MAX)
    }

    /// Whether the scenario has used up its time. Cleaning up is not timed.
    fn is_out_of_time(&self) -> bool {
        let limit = Duration::from_millis(self.options.scenario_timeout_ms);
        !self.is_cleaning && self.elapsed >= limit
    }

    /// Turns frames until so much time is over, and one at least.
    pub(super) fn idle(&mut self, ms: u64) -> Result<(), Failure> {
        let until = self.elapsed + Duration::from_millis(ms);
        loop {
            self.frame()?;
            if self.elapsed >= until {
                return Ok(());
            }
        }
    }

    // ---- input ----

    /// `cursorX` and `cursorY`.
    pub fn cursor(&self) -> Vec2 {
        self.sides[self.active].input.cursor()
    }

    /// `input` — uses the mouse or the keyboard, and nothing else: no frame passes. True when an element
    /// listened. What a scenario usually wants is in [`super::gestures`].
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn deliver(&mut self, event: InputEvent) -> Result<bool, Failure> {
        let ui = self.require_ui()?;
        let now = self.now();
        let take = self.take.as_mut();
        if let Some(take) = take.filter(|take| take.side == self.active) {
            take.input(&event);
        }
        Ok(self.sides[self.active].input.deliver(&ui, &event, now))
    }

    // ---- steps ----

    /// `step` — something the scenario does itself. What is checked in it belongs to it, and other steps in
    /// it are steps of their own.
    ///
    /// # Errors
    ///
    /// Those of `body`, unless the scenario [goes on](ErrorPolicy::Continue).
    pub fn step(
        &mut self,
        name: &str,
        body: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        self.run_step(StepKind::Custom, name, body)
    }

    pub(super) fn run_step(
        &mut self,
        kind: StepKind,
        name: impl Into<String>,
        body: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let at = self.open_step(kind, name.into());
        let result = body(self).and_then(|()| match kind {
            StepKind::Open | StepKind::Input | StepKind::Custom => {
                self.idle(self.options.settle_ms)
            }
            _ => Ok(()),
        });
        self.close_step(at, result.as_ref().err());
        let goes_on = self.options.on_error == ErrorPolicy::Continue && !self.is_out_of_time();
        result.or_else(|failure| if goes_on { Ok(()) } else { Err(failure) })
    }

    fn open_step(&mut self, kind: StepKind, name: String) -> usize {
        if let Some(take) = &mut self.take {
            take.step(&name);
        }
        let role = &self.sides[self.active].role;
        let at = self.report.steps.len();
        self.report.steps.push(StepReport {
            index: at + 1,
            name,
            kind,
            role: Some(role.clone()).filter(|role| !role.is_empty()),
            group: self.group.clone(),
            // When it began, until it is over.
            duration_ms: self.elapsed_ms(),
            ..StepReport::default()
        });
        self.open.push(at);
        at
    }

    fn close_step(&mut self, at: usize, failure: Option<&Failure>) {
        // A panic leaves open what was in it.
        while let Some(inner) = self.open.pop().filter(|own| *own != at) {
            self.end_step(inner, failure);
        }
        self.end_step(at, failure);
    }

    fn end_step(&mut self, at: usize, failure: Option<&Failure>) {
        let elapsed = self.elapsed_ms();
        let step = &mut self.report.steps[at];
        step.duration_ms = elapsed - step.duration_ms;
        step.error = failure.cloned();
        step.status = if failure.is_some() {
            Status::Error
        } else if step.checks.iter().any(|check| !check.passed) {
            Status::Fail
        } else {
            Status::Pass
        };
        let status = step.status;
        self.report.status = self.report.status.max(status);
        let is_bad = status > Status::Pass;
        if is_bad && self.options.capture_on_failure || self.options.capture_every_step {
            let kind = if is_bad {
                CaptureKind::Error
            } else {
                CaptureKind::Full
            };
            // What the step did wrong may go wrong again in the frame that shows it.
            let seen = guarded(|| {
                self.look(at, kind, "step");
                Ok(())
            });
            if let Err(why) = seen {
                let log = &mut self.report.steps[at].log;
                log.push(format!("There is no capture: {why}"));
            }
        }
    }

    /// Adds a capture to the step at that place, in the frame after what it did.
    fn look(&mut self, at: usize, kind: CaptureKind, label: &str) {
        // Out of time, it is of the last frame there was.
        let _ = self.frame();
        if let Some(ui) = self.ui() {
            let capture = Capture::of(&self.stage, ui, label).kind(kind);
            self.report.steps[at].captures.push(capture);
        }
    }

    fn elapsed_ms(&self) -> u64 {
        self.elapsed.as_millis() as u64
    }

    /// The innermost step under way, or for want of one the last.
    pub(super) fn current(&mut self) -> Option<&mut StepReport> {
        let at = self.open.last().copied();
        let at = at.or_else(|| self.report.steps.len().checked_sub(1))?;
        self.report.steps.get_mut(at)
    }

    /// `group` — gives the steps in `body` a label in the report. One in another replaces it meanwhile.
    ///
    /// # Errors
    ///
    /// Those of `body`.
    pub fn group(
        &mut self,
        label: &str,
        body: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let before = self.group.replace(label.to_owned());
        let result = body(self);
        self.group = before;
        result
    }

    /// `teardown` — has something done at the end, however the scenario ends. Each of them is, in this
    /// order, whatever became of the one before. Closing the UI is not needed: nothing of a scenario is
    /// there in the next.
    pub fn teardown(
        &mut self,
        name: &str,
        body: impl FnOnce(&mut Self) -> Result<(), Failure> + 'static,
    ) {
        self.cleanups.push((name.to_owned(), Box::new(body)));
    }

    /// `log` — writes something down in the step under way, or in the last one.
    pub fn log(&mut self, message: &str) {
        if let Some(step) = self.current() {
            step.log.push(message.to_owned());
        }
    }

    /// `attach` — the same, by name.
    pub fn attach(&mut self, key: &str, value: impl Into<String>) {
        if let Some(step) = self.current() {
            step.attachments.insert(key.to_owned(), value.into());
        }
    }

    /// Notes whether something holds: in the step under way, or as a step of its own.
    pub(super) fn note(&mut self, check: CheckResult) -> bool {
        let passed = check.passed;
        let own = self.open.is_empty().then(|| {
            let name = format!("check {}", check.desc);
            self.open_step(StepKind::Assert, name)
        });
        if let Some(step) = self.current() {
            step.checks.push(check);
        }
        if let Some(own) = own {
            self.close_step(own, None);
        }
        passed
    }

    /// `screenshot` — adds a [`Capture`] of the UI to the report.
    ///
    /// # Errors
    ///
    /// When no UI is open.
    pub fn screenshot(&mut self, label: &str) -> Result<(), Failure> {
        self.run_step(StepKind::Capture, format!("screenshot {label}"), |t| {
            t.require_ui()?;
            if let Some(at) = t.open.last().copied() {
                t.look(at, CaptureKind::Full, label);
            }
            Ok(())
        })
    }

    /// `screenshotElement` — of what is where an element is. Off the screen that is nothing, which the
    /// report says.
    ///
    /// # Errors
    ///
    /// Those of [`Self::el`].
    pub fn screenshot_element(&mut self, label: &str, selector: &str) -> Result<(), Failure> {
        let name = format!("screenshot {label} of {selector}");
        self.run_step(StepKind::Capture, name, |t| {
            t.frame()?;
            let element = t.el(selector)?;
            let capture = Capture::of(&t.stage, &t.require_ui()?, label).crop(&element);
            match (capture, t.current()) {
                (Some(capture), Some(step)) => step.captures.push(capture),
                _ => t.log("The element is off the screen"),
            }
            Ok(())
        })
    }

    // ---- the end ----

    /// `finishScenario` — notes how it ended, and cleans up.
    pub(super) fn finish(mut self, outcome: Result<(), Failure>) -> ScenarioReport {
        if let Err(failure) = outcome {
            self.fail(failure);
        }
        self.finish_take();
        self.is_cleaning = true;
        while !self.cleanups.is_empty() {
            let (name, body) = self.cleanups.remove(0);
            // Whatever the last one left, if it panicked.
            self.active = 0;
            self.group = None;
            self.frame_rate = FRAME_RATE;
            let at = self.open_step(StepKind::Teardown, name);
            let result = guarded(|| body(&mut self));
            self.close_step(at, result.as_ref().err());
        }
        self.report.duration_ms = self.elapsed_ms();
        self.report
    }

    fn fail(&mut self, failure: Failure) {
        // What a panic left open.
        while let Some(at) = self.open.last().copied() {
            self.close_step(at, Some(&failure));
        }
        // Said between two steps, it would be nowhere among them.
        let steps = &self.report.steps;
        if !steps
            .iter()
            .any(|step| step.error.as_ref() == Some(&failure))
        {
            let at = self.open_step(StepKind::Custom, "between steps".to_owned());
            self.close_step(at, Some(&failure));
        }
        self.report.error = Some(failure);
    }
}

/// Runs something that may panic, which is how an `assert!` says that it does not hold.
pub(super) fn guarded(body: impl FnOnce() -> Result<(), Failure>) -> Result<(), Failure> {
    let caught = panic::catch_unwind(panic::AssertUnwindSafe(body));
    caught.unwrap_or_else(|panic| Err(Failure::new(format!("Panicked: {}", message_of(&*panic)))))
}

fn message_of(panic: &(dyn any::Any + Send)) -> &str {
    let text = panic.downcast_ref::<String>().map(String::as_str);
    let text = text.or_else(|| panic.downcast_ref::<&str>().copied());
    text.unwrap_or("without a message")
}
