//! `System.nanoTime`, for the paths that are handed no time.
//!
//! A [`Client`](crate::client::Client) is given an `Instant` by the game and passes it on, and most of the
//! library takes one as an argument. These do not: a file node listing its children, a resource cache
//! stamping what it last checked, an editor preview loading a UI, a menu making its UI. Java answers all
//! of them with `System.nanoTime()`, which is a global, and so is this.
//!
//! # Why it has to be a global
//!
//! `Instant::now` **panics** on `wasm32-unknown-unknown`, where this library runs — there is no clock of
//! its own there. So the time comes from outside: [`Client`] sets it in
//! [`tick`](crate::client::Client::tick) and again in [`build`](crate::client::Client::build), which every
//! frame goes through, and these paths read it. Before anything sets it the answer is the epoch, and a
//! duration measured from the epoch still works, which is all these paths ask of it.
//!
//! # Deviations
//!
//! - This is the one global in [`utils`](self), against the standing decision that an
//!   [`Rng`](rng::Rng) is always passed rather than shared. A random generator has a caller to hand it
//!   to; these paths have nobody.
//! - It is per thread rather than per process. The library is single threaded — everything here is an
//!   `Rc` — so one thread is the whole of it, and a test that sets the clock does not reach into
//!   another's.

use std::cell::Cell;
use std::time::Instant;

thread_local! {
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// Sets the time [`now`] reads. [`Client`](crate::client::Client) does it every tick and every frame.
pub fn set(now: Instant) {
    NOW.with(|held| held.set(Some(now)));
}

/// The game's time: what [`set`] was last given, or the platform's own clock where there is one.
///
/// On a wasm that has none, and before anything has been set, this is the epoch — an `Instant` of zero,
/// which is a value there and has no safe way to be made otherwise.
pub fn now() -> Instant {
    NOW.with(|now| now.get().unwrap_or_else(epoch))
}

/// An `Instant` of zero. On `wasm32-unknown-unknown` an `Instant` is two whole numbers for which zero is
/// a value, and `Instant::now` panics rather than reading one.
#[cfg(target_arch = "wasm32")]
fn epoch() -> Instant {
    // SAFETY: nothing reads the fields, and zero is a valid `Duration`.
    unsafe { std::mem::zeroed() }
}

/// `Instant::now`, which a platform with a clock of its own has.
#[cfg(not(target_arch = "wasm32"))]
fn epoch() -> Instant {
    Instant::now()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn what_was_set_is_what_is_read() {
        let at = Instant::now() + Duration::from_secs(60);
        set(at);
        assert_eq!(now(), at);
    }

    #[test]
    fn before_anything_is_set_it_is_the_clock_of_the_platform() {
        // Every test runs on a thread of its own, so nothing has set this one's clock.
        let spent = now().elapsed();
        assert!(spent < Duration::from_secs(60), "{spent:?}");
    }
}
