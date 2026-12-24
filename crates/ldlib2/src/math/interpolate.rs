//! `math.interpolate` — the easing set and the clock that drives it.
//!
//! Java stores an ease as a lambda behind an [`IEase`] interface and an enum of the named ones. Rust
//! keeps both halves: [`IEase`] for a caller's own curve, [`Eases`] for the twenty-four named ones,
//! and [`Interpolator`] owns the timing.

use serde::{Deserialize, Serialize};

/// Interpolates a value at `t`, normally in `0..=1`.
pub trait IEase {
    fn interpolate(&self, t: f32) -> f32;
}

/// The named eases, spelled as the Java enum spells them so a saved config reads the same.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[allow(non_camel_case_types)]
pub enum Eases {
    #[default]
    LINEAR,
    QUAD_IN,
    QUAD_IN_OUT,
    QUAD_OUT,
    CUBIC_IN,
    CUBIC_OUT,
    CUBIC_IN_OUT,
    QUART_IN,
    QUART_OUT,
    QUART_IN_OUT,
    EXPO_IN,
    EXPO_OUT,
    EXPO_IN_OUT,
    SINE_IN,
    SINE_OUT,
    SINE_IN_OUT,
    CIRC_IN,
    CIRC_OUT,
    CIRC_IN_OUT,
    ELASTIC_IN,
    ELASTIC_OUT,
    ELASTIC_IN_OUT,
}

impl IEase for Eases {
    /// Every branch reproduces the Java lambda, including its in-place mutations of `input`:
    /// `QUAD_IN_OUT` halves then pre-decrements, and `ELASTIC_IN_OUT` compares the halved value to
    /// `2` for exact equality rather than a range.
    fn interpolate(&self, t: f32) -> f32 {
        match self {
            Eases::LINEAR => t,
            Eases::QUAD_IN => t * t,
            Eases::QUAD_IN_OUT => {
                let mut input = t / 0.5;
                if input < 1.0 {
                    0.5 * input * input
                } else {
                    input -= 1.0;
                    -0.5 * (input * (input - 2.0) - 1.0)
                }
            }
            Eases::QUAD_OUT => -t * (t - 2.0),
            Eases::CUBIC_IN => t * t * t,
            Eases::CUBIC_OUT => (t - 1.0) * (t - 1.0) * (t - 1.0) + 1.0,
            Eases::CUBIC_IN_OUT => {
                let mut input = t / 0.5;
                if input < 1.0 {
                    0.5 * input * input * input
                } else {
                    input -= 2.0;
                    0.5 * (input * input * input + 2.0)
                }
            }
            Eases::QUART_IN => t * t * t * t,
            // `1 - (--input) * input * input * input` decrements first, so every factor is `t - 1`.
            Eases::QUART_OUT => {
                let input = t - 1.0;
                1.0 - input * input * input * input
            }
            Eases::QUART_IN_OUT => {
                let mut input = t / 0.5;
                if input < 1.0 {
                    0.5 * input * input * input * input
                } else {
                    input -= 2.0;
                    -0.5 * (input * input * input * input - 2.0)
                }
            }
            Eases::EXPO_IN => {
                if t == 0.0 {
                    0.0
                } else {
                    2f32.powf(10.0 * (t - 1.0))
                }
            }
            Eases::EXPO_OUT => {
                if t == 1.0 {
                    1.0
                } else {
                    -2f32.powf(-10.0 * t) + 1.0
                }
            }
            Eases::EXPO_IN_OUT => {
                if t == 0.0 {
                    return 0.0;
                }
                if t == 1.0 {
                    return 1.0;
                }
                let mut input = t / 0.5;
                if input < 1.0 {
                    0.5 * 2f32.powf(10.0 * (input - 1.0))
                } else {
                    input -= 1.0;
                    0.5 * (-2f32.powf(-10.0 * input) + 2.0)
                }
            }
            Eases::SINE_IN => 1.0 - (t * std::f32::consts::FRAC_PI_2).cos(),
            Eases::SINE_OUT => (t * std::f32::consts::FRAC_PI_2).sin(),
            Eases::SINE_IN_OUT => -0.5 * ((std::f32::consts::PI * t).cos() - 1.0),
            Eases::CIRC_IN => 1.0 - (1.0 - t * t).sqrt(),
            Eases::CIRC_OUT => (1.0 - (t - 1.0) * (t - 1.0)).sqrt(),
            Eases::CIRC_IN_OUT => {
                let mut input = t / 0.5;
                if input < 1.0 {
                    -0.5 * ((1.0 - input * input).sqrt() - 1.0)
                } else {
                    input -= 2.0;
                    0.5 * ((1.0 - input * input).sqrt() + 1.0)
                }
            }
            Eases::ELASTIC_IN => {
                if t == 0.0 {
                    return 0.0;
                }
                if t == 1.0 {
                    return 1.0;
                }
                const P: f32 = 0.3;
                let s = P / 4.0;
                let input = t - 1.0;
                -(2f32.powf(10.0 * input) * ((input - s) * (2.0 * std::f32::consts::PI) / P).sin())
            }
            Eases::ELASTIC_OUT => {
                if t == 0.0 {
                    return 0.0;
                }
                if t == 1.0 {
                    return 1.0;
                }
                const P: f32 = 0.3;
                let s = P / 4.0;
                2f32.powf(-10.0 * t) * ((t - s) * (2.0 * std::f32::consts::PI) / P).sin() + 1.0
            }
            Eases::ELASTIC_IN_OUT => {
                if t == 0.0 {
                    return 0.0;
                }
                let mut input = t / 0.5;
                if input == 2.0 {
                    return 1.0;
                }
                const P: f32 = 0.45;
                let s = P / 4.0;
                if input < 1.0 {
                    input -= 1.0;
                    -0.5 * (2f32.powf(10.0 * input) * ((input - s) * (2.0 * std::f32::consts::PI) / P).sin())
                } else {
                    input -= 1.0;
                    2f32.powf(-10.0 * input) * ((input - s) * (2.0 * std::f32::consts::PI) / P).sin() * 0.5
                        + 1.0
                }
            }
        }
    }
}

/// A value moving from `from` to `to` over `duration` seconds, eased.
///
/// `time` is `None` until the first [`Interpolator::update`], which is when the start time is
/// claimed — the Java signals that with `Float.NaN`, and an `Option` says the same thing without
/// inviting a comparison against itself.
pub struct Interpolator {
    pub from: f32,
    pub to: f32,
    /// `to - from`, which may be negative.
    pub range: f32,
    pub duration: f32,
    pub ease: Eases,
    /// Called with the current value on every update, and once more with `to` on the finishing one.
    pub on_interpolate: Box<dyn FnMut(f32)>,
    pub on_finished: Option<Box<dyn FnMut()>>,

    normalized_time: f32,
    time: Option<f32>,
    start_time: f32,
    finished: bool,
}

impl Interpolator {
    pub fn new(
        from: f32,
        to: f32,
        duration: f32,
        ease: Eases,
        on_interpolate: impl FnMut(f32) + 'static,
    ) -> Self {
        Self {
            from,
            to,
            range: to - from,
            duration,
            ease,
            on_interpolate: Box::new(on_interpolate),
            on_finished: None,
            normalized_time: 0.0,
            time: None,
            start_time: 0.0,
            finished: false,
        }
    }

    pub fn with_on_finished(
        mut self,
        on_finished: impl FnMut() + 'static,
    ) -> Self {
        self.on_finished = Some(Box::new(on_finished));
        self
    }

    /// Forgets the progress, so the next update claims a fresh start time.
    pub fn reset(&mut self) {
        self.time = None;
        self.finished = false;
        self.normalized_time = 0.0;
    }

    /// Moves this onto a clock running at the same rate from a different origin, keeping whatever
    /// progress it has already made.
    ///
    /// The whole conversion is one offset, because that is the only thing separating two clocks both
    /// derived from the same monotonic source: an interpolator a second into a three second run
    /// stays a second in, and one whose duration ran out while nobody was updating it still finishes
    /// on the very next update.
    pub fn shift_clock(&mut self, offset: f32) {
        self.start_time += offset;
        if let Some(time) = self.time {
            self.time = Some(time + offset);
        }
    }

    pub fn normalized_time(&self) -> f32 {
        self.normalized_time
    }

    pub fn time(&self) -> Option<f32> {
        self.time
    }

    pub fn start_time(&self) -> f32 {
        self.start_time
    }

    pub fn is_finished(&self) -> bool {
        self.finished
    }

    pub fn update(&mut self, current_time: f32) {
        if self.finished {
            return;
        }
        // The Java asks `Float.isNaN(time)`: true before the first update and after a `reset()`.
        // `Option::is_none` reads the same, but only while nothing else writes `time`, and every
        // update below does. So the flag is taken here, and elapsed runs from `anchor`:
        // `currentTime` on the first update — zero progress, as the Java does — then
        // `start_time` on every later one.
        let started = self.time.is_none();
        let anchor = if started { current_time } else { self.start_time };
        if started {
            self.start_time = current_time;
        }
        let elapsed = current_time - anchor;

        if elapsed >= self.duration {
            self.time = Some(anchor + self.duration);
            self.finished = true;
            self.normalized_time = 1.0;
            (self.on_interpolate)(self.to);
            if let Some(on_finished) = self.on_finished.as_mut() {
                on_finished();
            }
        } else {
            self.time = Some(current_time);
            self.normalized_time = elapsed / self.duration;
            (self.on_interpolate)(self.ease.interpolate(self.normalized_time) * self.range + self.from);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn every_ease_is_pinned_at_the_ends() {
        for ease in [
            Eases::LINEAR,
            Eases::QUAD_IN,
            Eases::QUAD_IN_OUT,
            Eases::QUAD_OUT,
            Eases::CUBIC_IN,
            Eases::CUBIC_OUT,
            Eases::CUBIC_IN_OUT,
            Eases::QUART_IN,
            Eases::QUART_OUT,
            Eases::QUART_IN_OUT,
            Eases::EXPO_IN,
            Eases::EXPO_OUT,
            Eases::EXPO_IN_OUT,
            Eases::SINE_IN,
            Eases::SINE_OUT,
            Eases::SINE_IN_OUT,
            Eases::CIRC_IN,
            Eases::CIRC_OUT,
            Eases::CIRC_IN_OUT,
            Eases::ELASTIC_IN,
            Eases::ELASTIC_OUT,
            Eases::ELASTIC_IN_OUT,
        ] {
            assert!(ease.interpolate(0.0).abs() < 1e-4, "{ease:?} at 0 was {}", ease.interpolate(0.0));
            assert!(
                (ease.interpolate(1.0) - 1.0).abs() < 1e-4,
                "{ease:?} at 1 was {}",
                ease.interpolate(1.0)
            );
        }
    }

    #[test]
    fn an_in_out_ease_is_symmetric_about_a_half() {
        for ease in [Eases::QUAD_IN_OUT, Eases::CUBIC_IN_OUT, Eases::QUART_IN_OUT, Eases::CIRC_IN_OUT] {
            let low = ease.interpolate(0.25);
            let high = ease.interpolate(0.75);
            assert!((low + high - 1.0).abs() < 1e-4, "{ease:?}: {low} + {high}");
        }
    }

    #[test]
    fn an_interpolator_walks_its_range_and_finishes() {
        // Shared rather than borrowed: the callbacks are `'static`, so they own their counters.
        let seen = std::rc::Rc::new(Cell::new(0.0f32));
        let finished = std::rc::Rc::new(Cell::new(false));
        let (write_seen, write_finished) = (std::rc::Rc::clone(&seen), std::rc::Rc::clone(&finished));

        let mut interpolator =
            Interpolator::new(0.0, 10.0, 1.0, Eases::LINEAR, move |value| write_seen.set(value))
                .with_on_finished(move || write_finished.set(true));

        interpolator.update(0.0);
        assert_eq!(seen.get(), 0.0);
        assert!(!interpolator.is_finished());

        interpolator.update(0.5);
        assert!((seen.get() - 5.0).abs() < 1e-4, "midpoint was {}", seen.get());
        assert!((interpolator.normalized_time() - 0.5).abs() < 1e-6);

        interpolator.update(1.0);
        assert_eq!(seen.get(), 10.0);
        assert!(interpolator.is_finished());
        assert!(finished.get());

        // A finished interpolator ignores the clock entirely.
        interpolator.update(99.0);
        assert_eq!(seen.get(), 10.0);
    }

    #[test]
    fn shifting_the_clock_keeps_the_progress() {
        let mut interpolator = Interpolator::new(0.0, 1.0, 2.0, Eases::LINEAR, |_| {});
        // The first update claims the clock and reports no progress — `Float.isNaN(time)` makes the
        // Java set `startTime = currentTime`, so `elapsed` is zero. Two updates to get anywhere.
        interpolator.update(0.0);
        assert_eq!(interpolator.normalized_time(), 0.0);

        interpolator.update(1.0);
        assert!((interpolator.normalized_time() - 0.5).abs() < 1e-6);

        // A clock ten seconds ahead: the run must still have a second left, not be over.
        interpolator.shift_clock(10.0);
        interpolator.update(11.5);
        assert!(!interpolator.is_finished());
        assert!((interpolator.normalized_time() - 0.75).abs() < 1e-6);

        interpolator.update(12.0);
        assert!(interpolator.is_finished());
    }

    #[test]
    fn a_negative_range_runs_backwards() {
        let seen = std::rc::Rc::new(Cell::new(0.0f32));
        let write = std::rc::Rc::clone(&seen);
        let mut interpolator =
            Interpolator::new(10.0, 0.0, 1.0, Eases::LINEAR, move |value| write.set(value));
        // Same first-update rule as above: this one parks on `from` rather than moving.
        interpolator.update(0.0);
        assert_eq!(seen.get(), 10.0);

        interpolator.update(0.5);
        assert!((seen.get() - 5.0).abs() < 1e-4, "midpoint was {}", seen.get());
    }
}
