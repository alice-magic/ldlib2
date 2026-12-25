//! `wasm-bindgen` for a wasm that runs in Minecraft: what it imports from JavaScript is Rust, in [`host`].
//!
//! `uuid` takes its randomness and its clock from JavaScript on `wasm32-unknown-unknown`, and its `js` feature is
//! the only one of its sources that compiles there without flags for the compiler, which `cargo horizon-mod` does
//! not let through. But the game has no JavaScript, and refuses a mod that imports any:
//! `wasm mod ldlib2 refused: ... imports ...__wbindgen_externref_statics_end`.
//!
//! So the workspace puts this in place of the real crate, for `[patch.crates-io]`. It has what `uuid` and
//! `getrandom` use, and anything else does not compile, rather than to be missing in the game.

pub use wasm_bindgen_macro::wasm_bindgen;

/// `JsValue` — an error is all it is here.
#[derive(Clone, Copy, Debug)]
pub struct JsValue;

/// `UnwrapThrowExt`.
pub trait UnwrapThrowExt<T>: Sized {
    /// `unwrap_throw`.
    fn unwrap_throw(self) -> T;
}

impl<T> UnwrapThrowExt<T> for Result<T, JsValue> {
    fn unwrap_throw(self) -> T {
        self.expect("the host of this wasm did not answer")
    }
}

/// `wasm_bindgen::prelude`.
pub mod prelude {
    pub use crate::{JsValue, UnwrapThrowExt, wasm_bindgen};
}

/// What JavaScript would have been asked for. Each function has the name of the import it answers.
pub mod host {
    use std::cell::Cell;
    use std::mem::MaybeUninit;

    use crate::JsValue;

    thread_local! {
        static STATE: Cell<u64> = const { Cell::new(0) };
        static MILLIS: Cell<u64> = const { Cell::new(0) };
    }

    /// Mixes the game's clock into what is random. A wasm mod is given no randomness, so what there is comes from
    /// when the game does things: call this in every tick. Not for secrets.
    pub fn stir(millis: u64) {
        MILLIS.set(MILLIS.get().max(millis));
        STATE.set(STATE.get().rotate_left(17) ^ millis);
        next();
    }

    /// SplitMix64.
    fn next() -> u64 {
        let state = STATE.get().wrapping_add(0x9e37_79b9_7f4a_7c15);
        STATE.set(state);
        let mixed = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^ (mixed >> 31)
    }

    /// `crypto.getRandomValues`.
    ///
    /// # Errors
    ///
    /// Before the first [`stir`]: the same ids in every game are worse than none.
    pub fn get_random_values(buf: &mut [MaybeUninit<u8>]) -> Result<(), JsValue> {
        if STATE.get() == 0 {
            return Err(JsValue);
        }
        for chunk in buf.chunks_mut(8) {
            for (byte, random) in chunk.iter_mut().zip(next().to_le_bytes()) {
                byte.write(random);
            }
        }
        Ok(())
    }

    /// `Date.now`, but since the game started: it is not told what day it is.
    ///
    /// # Errors
    ///
    /// Never.
    pub fn now() -> Result<f64, JsValue> {
        Ok(MILLIS.get() as f64)
    }
}
