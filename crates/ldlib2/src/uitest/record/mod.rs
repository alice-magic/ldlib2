//! `uitest.record` and `UIRecording` — a video of a UI, as far as it can be made without a graphics card.
//!
//! A take in Java is an `mp4`, and next to it a poster, the captions and a timeline. The pictures need a
//! device. Everything that decides what is in them does not, and that is what a [`Recording`] holds: every
//! input and direction, with the frame it came before. Under a clock that only frames move, the pictures
//! follow from that. A host with a device has two ways to them:
//!
//! - It draws each frame as it comes, in [`run_shown`](super::run_shown), with the [`Overlay`] on top.
//! - It keeps the recording, and [plays](TestContext::replay) it to the same UI later.
//!
//! | File | Java |
//! |---|---|
//! | [`framing`] | `Framing`, `TakeOptions` |
//! | [`pacing`] | `Pacing`, `CursorPath` |
//! | [`captions`] | `Captions` |
//! | [`key_display`] | `KeyDisplay` |
//! | here | `Take`, what `RecordingOverlay` decides, and what a scenario says to a take |
//!
//! A `UIRecording` is a [`Scenario`](super::Scenario) like any other, in a list of its own so that a run of
//! tests does not come across it. It is run with [`RunConfig::record_fps`](super::RunConfig::record_fps).
//!
//! # What was dropped
//!
//! - `VideoRecorder`, `YuvConverter`, `FfmpegEncoder` and all but the rate of `RecordSettings`: reading back
//!   pixels, and encoding them. `RecordingOverlay` as far as it draws.
//! - `VideoClock`, which has the time of the game follow the frames for as long as a take lasts. The clock of
//!   the harness always does. `ServerPace` waits for a server that has a clock of its own, and none has.
//! - `zoom` and `spotlight` with a selector: with [`bounds_of`] and [`TestContext::el`] at hand, a place and
//!   an element are enough.

pub mod captions;
pub mod framing;
pub mod key_display;
pub mod pacing;

use std::collections::BTreeMap;
use std::mem;
use std::time::Duration;

use glam::Vec2;
use serde::{Deserialize, Serialize};

pub use framing::{Region, TakeOptions};
pub use key_display::ShownKey;

use super::capture::{AreaJson, Capture};
use super::context::{FRAME_RATE, MAX_FRAME_RATE, TestContext};
use super::game::Stage;
use super::input::InputEvent;
use super::report::{Failure, StepKind};
use super::target::{bounds_of, path_of};
use crate::gui::ui::widget::{ModularUI, UIElement, WeakUIElement};
use crate::nodegraph::gui::Area;
use captions::Captions;
use key_display::KeyDisplay;
use pacing::minimum_jerk;

/// `ZOOM_PADDING`.
const ZOOM_PADDING: f32 = 16.0;
/// `RIPPLE_NANOS` — how long a click shows.
const RIPPLE: Duration = Duration::from_millis(420);
/// How near to the edge of a take the pointer may be when it starts, as a part of its size.
const EDGE: f32 = 0.08;

/// What happened in a take.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Happening {
    /// A step began.
    Step(String),
    /// The mouse or the keyboard was used.
    Input(InputEvent),
    /// A caption came, or with no text went.
    Caption {
        /// A tag as WebVTT has them, `en`.
        language: String,
        /// What it says.
        text: String,
    },
    /// The camera set off to here.
    Zoom(#[serde(with = "AreaJson")] Area),
    /// Everything but the element at this path went dark, or nothing is any more.
    Spotlight(Option<String>),
}

/// One entry of `<take>.timeline.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    /// How many frames of the take were over. Java says seconds, and those are rounded.
    pub frame: u64,
    /// What it was.
    pub what: Happening,
}

/// What is left of a take: see [the module](self).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// What the scenario calls it.
    pub name: String,
    /// Frames a second.
    pub fps: u32,
    /// How many there are.
    pub frames: u64,
    /// `home` — the part of the screen it shows, while the camera is not elsewhere.
    #[serde(with = "AreaJson")]
    pub region: Area,
    /// Of the video, in pixels.
    pub size: (u32, u32),
    /// The captions of each language, as WebVTT.
    pub captions: BTreeMap<String, String>,
    /// `<take>.png` — `None` when none was asked for, or the take was over before.
    pub poster: Option<Capture>,
    /// Everything that happened, in order.
    pub events: Vec<Event>,
}

impl Recording {
    /// `videoSeconds`.
    pub fn seconds(&self) -> f64 {
        self.frames as f64 / f64::from(self.fps.max(1))
    }

    /// Every input, with the frame it came before.
    pub fn inputs(&self) -> impl Iterator<Item = (u64, &InputEvent)> {
        self.events.iter().filter_map(|event| match &event.what {
            Happening::Input(input) => Some((event.frame, input)),
            _ => None,
        })
    }
}

/// A click that still shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ripple {
    /// Where it was.
    pub at: Vec2,
    /// With which button.
    pub button: i32,
    /// How much of it is over, from 0 to 1.
    pub age: f32,
}

/// `RecordingOverlay` — what a frame of a video has on top of the UI. The pointer, the ripples and the
/// spotlight are where they are on the screen, so the camera enlarges them. The keys and the caption belong
/// in the picture, and stay as large as they are.
#[derive(Clone, Debug, PartialEq)]
pub struct Overlay {
    /// The part of the screen that fills the picture.
    pub camera: Area,
    /// Where the pointer is, if it is to be seen.
    pub cursor: Option<Vec2>,
    /// The clicks that show.
    pub ripples: Vec<Ripple>,
    /// The keys that show, the oldest first.
    pub keys: Vec<ShownKey>,
    /// What to write into the picture.
    pub caption: Option<String>,
    /// The only part that is not to be dark.
    pub spotlight: Option<Area>,
}

/// The camera on its way.
struct Glide {
    from: Area,
    to: Area,
    start: Duration,
    length: Duration,
}

/// `Take` — a recording under way.
pub(super) struct Take {
    name: String,
    options: TakeOptions,
    fps: u32,
    frames: u64,
    /// Which of the [sides](TestContext::as_role) it is of.
    pub(super) side: usize,
    screen: Vec2,
    home: Area,
    size: (u32, u32),
    glide: Glide,
    cursor: Vec2,
    ripples: Vec<(Vec2, i32, Duration)>,
    keys: KeyDisplay,
    captions: Captions,
    spotlight: Option<WeakUIElement>,
    poster: Option<Capture>,
    events: Vec<Event>,
}

impl Take {
    fn time(&self) -> Duration {
        Duration::from_secs_f64(self.frames as f64 / f64::from(self.fps))
    }

    fn event(&mut self, what: Happening) {
        let frame = self.frames;
        self.events.push(Event { frame, what });
    }

    pub(super) fn step(&mut self, name: &str) {
        self.event(Happening::Step(name.to_owned()));
    }

    /// Notes what was done, and has it show.
    pub(super) fn input(&mut self, input: &InputEvent) {
        let now = self.time();
        match input {
            InputEvent::Move(to) => self.cursor = *to,
            InputEvent::Press(button) => {
                self.keys.mouse_down(*button, now);
                self.ripples.push((self.cursor, *button, now));
            }
            InputEvent::Scroll(by) => self.keys.scroll(by.y, now),
            InputEvent::KeyDown(key) => self.keys.key_down(*key, now),
            InputEvent::KeyUp(key) => self.keys.key_up(*key),
            InputEvent::Char(character) => self.keys.char_typed(*character, now),
            InputEvent::Release(_) | InputEvent::Files(_) | InputEvent::Focus(_) => {}
        }
        self.event(Happening::Input(input.clone()));
    }

    /// `captureFrame`.
    pub(super) fn frame(&mut self, stage: &Stage, ui: &ModularUI) {
        let poster = self.options.poster_ms;
        let poster = poster.map(|ms| ms.saturating_mul(u64::from(self.fps)) / 1000);
        if poster == Some(self.frames) {
            self.poster = Some(Capture::of(stage, ui, &self.name));
        }
        self.frames += 1;
        let now = self.time();
        self.ripples.retain(|(_, _, at)| now - *at < RIPPLE);
    }

    /// `moveCamera`.
    fn camera(&self) -> Area {
        let Glide {
            from,
            to,
            start,
            length,
        } = self.glide;
        if !self.is_camera_moving() {
            return to;
        }
        let s = minimum_jerk((self.time() - start).as_secs_f32() / length.as_secs_f32());
        Area {
            min: from.min.lerp(to.min, s),
            max: from.max.lerp(to.max, s),
        }
    }

    fn is_camera_moving(&self) -> bool {
        self.time() < self.glide.start + self.glide.length
    }

    fn glide_to(&mut self, to: Area, ms: u64) {
        self.glide = Glide {
            from: self.camera(),
            to,
            start: self.time(),
            length: Duration::from_millis(ms),
        };
        self.event(Happening::Zoom(to));
    }

    /// What is on top of the UI now.
    pub(super) fn overlay(&self) -> Overlay {
        let (options, now) = (&self.options, self.time());
        let ripple = |(at, button, since): &(Vec2, i32, Duration)| Ripple {
            at: *at,
            button: *button,
            age: (now - *since).as_secs_f32() / RIPPLE.as_secs_f32(),
        };
        let language = options.burn_captions.as_ref();
        let caption = language.and_then(|language| self.captions.showing(language));
        let lit = self.spotlight.as_ref().and_then(WeakUIElement::upgrade);
        Overlay {
            camera: self.camera(),
            cursor: options.cursor.then_some(self.cursor),
            ripples: if options.clicks {
                self.ripples.iter().map(ripple).collect()
            } else {
                Vec::new()
            },
            keys: if options.keys {
                self.keys.visible(now)
            } else {
                Vec::new()
            },
            caption: caption.map(str::to_owned),
            spotlight: lit
                .filter(|lit| lit.ui().is_some())
                .map(|lit| bounds_of(&lit)),
        }
    }

    fn finish(self) -> Recording {
        Recording {
            captions: self.captions.to_vtt(self.time().as_secs_f64()),
            name: self.name,
            fps: self.fps,
            frames: self.frames,
            region: self.home,
            size: self.size,
            poster: self.poster,
            events: self.events,
        }
    }
}

/// What a scenario says to a take. All of it does nothing where none is recording, so that a test and a video
/// can have the same steps.
impl TestContext {
    /// `take` — records what `body` does, when the run is one that records. Otherwise it is only done.
    ///
    /// Within, gestures are made as a person would: the pointer travels, rests before it presses, and text is
    /// typed at the speed of typing. A take that ends early keeps what it has.
    ///
    /// # Errors
    ///
    /// Those of `body`, and when there is a take already or nothing to show.
    pub fn take(
        &mut self,
        name: &str,
        options: TakeOptions,
        body: impl FnOnce(&mut Self) -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let Some(fps) = self.record_fps else {
            return body(self);
        };
        let is_in_another = self.take.is_some();
        let fps = options.fps.unwrap_or(fps).get().min(MAX_FRAME_RATE);
        self.run_step(StepKind::Capture, format!("take {name}"), |t| {
            t.start_take(name, options, fps)
        })?;
        let result = body(self);
        if !is_in_another {
            self.finish_take();
        }
        result
    }

    fn start_take(&mut self, name: &str, options: TakeOptions, fps: u32) -> Result<(), Failure> {
        if let Some(open) = &self.take {
            let why = format!("The take '{}' is not over yet", open.name);
            return Err(Failure::new(why));
        }
        let screen = self.require_ui()?.screen();
        let screen = Vec2::new(screen.width as f32, screen.height as f32);
        let target = match &options.region {
            None => None,
            Some(Region::Area(area)) => Some(*area),
            Some(Region::Element(selector)) => Some(bounds_of(&self.el(selector)?)),
        };
        let home = framing::region(&options, target, screen);
        let size = framing::output_size(&options, home, self.gui_scale())
            .ok_or_else(|| Failure::new("There is nothing to record"))?;
        self.take = Some(Take {
            name: name.to_owned(),
            options,
            fps,
            frames: 0,
            side: self.active,
            screen,
            home,
            size,
            glide: Glide {
                from: home,
                to: home,
                start: Duration::ZERO,
                length: Duration::ZERO,
            },
            cursor: self.cursor(),
            ripples: Vec::new(),
            keys: KeyDisplay::default(),
            captions: Captions::default(),
            spotlight: None,
            poster: None,
            events: Vec::new(),
        });
        self.frame_rate = fps;
        // Or it would come in from outside of the picture.
        let edge = home.size() * EDGE;
        let inner = Area {
            min: home.min + edge,
            max: home.max - edge,
        };
        if !inner.contains(self.cursor()) {
            self.deliver(InputEvent::Move(home.center()))?;
        }
        Ok(())
    }

    /// `finishTake` and `abortOpenTake`.
    pub(super) fn finish_take(&mut self) {
        if let Some(take) = self.take.take() {
            self.frame_rate = FRAME_RATE;
            self.report.takes.push(take.finish());
        }
    }

    /// `caption` — shows a text from here to the next one in that language, or to an empty one.
    pub fn caption(&mut self, language: &str, text: &str) {
        if let Some(take) = &mut self.take {
            let now = take.time().as_secs_f64();
            take.captions.caption(language, text, now);
            take.event(Happening::Caption {
                language: language.to_owned(),
                text: text.to_owned(),
            });
        }
    }

    /// `spotlight` — has everything but an element go dark, wherever it moves. `clearSpotlight` with `None`.
    pub fn spotlight(&mut self, element: Option<&UIElement>) {
        if let Some(take) = &mut self.take {
            take.spotlight = element.map(UIElement::downgrade);
            take.event(Happening::Spotlight(element.map(path_of)));
        }
    }

    /// `zoom` and `zoomTo` — moves the camera until `area` fills the picture, and returns when it is there.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn zoom(&mut self, area: Area, ms: u64) -> Result<(), Failure> {
        self.glide(ms, |take| {
            let has_room_below = take.options.keys || take.options.burn_captions.is_some();
            framing::zoom(area, ZOOM_PADDING, has_room_below, take.home, take.screen)
        })
    }

    /// `zoomOut` — back to all that the take shows.
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn zoom_out(&mut self, ms: u64) -> Result<(), Failure> {
        self.glide(ms, |take| take.home)
    }

    fn glide(&mut self, ms: u64, to: impl FnOnce(&Take) -> Area) -> Result<(), Failure> {
        if let Some(take) = &mut self.take {
            let to = to(take);
            take.glide_to(to, ms);
        }
        while self.take.as_ref().is_some_and(Take::is_camera_moving) {
            self.frame()?;
        }
        Ok(())
    }

    /// `hold` — waits for whoever is watching. Not at all in a run that does not record; what the UI needs
    /// time for is [`Self::wait_ms`].
    ///
    /// # Errors
    ///
    /// When the scenario is out of time.
    pub fn hold(&mut self, ms: u64) -> Result<(), Failure> {
        if self.record_fps.is_none() {
            return Ok(());
        }
        self.wait_ms(ms)
    }

    /// Does with the mouse and the keyboard what was done in a recording, each thing in its frame. The UI has
    /// to be as it was at the start of it, and is then as it was at the end. The captions and the camera are
    /// not the UI's, and stay in the recording.
    ///
    /// # Errors
    ///
    /// When there is no UI, or the scenario is out of time.
    pub fn replay(&mut self, recording: &Recording) -> Result<(), Failure> {
        let name = format!("replay {}", recording.name);
        self.run_step(StepKind::Input, name, |t| {
            let rate = mem::replace(&mut t.frame_rate, recording.fps.clamp(1, MAX_FRAME_RATE));
            let result = t.replay_frames(recording);
            t.frame_rate = rate;
            result
        })
    }

    fn replay_frames(&mut self, recording: &Recording) -> Result<(), Failure> {
        let mut inputs = recording.inputs().peekable();
        for frame in 0..=recording.frames {
            while let Some((_, input)) = inputs.next_if(|(at, _)| *at <= frame) {
                self.deliver(input.clone())?;
            }
            if frame < recording.frames {
                self.frame()?;
            }
        }
        Ok(())
    }
}
