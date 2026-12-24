//! LDLib2 for Horizon: the library wired into the game.
//!
//! Everything the library *is* lives in the [`ldlib2`] crate, which has no game dependency and is
//! tested with `cargo test`. This crate is only the seam: the [`Hooks`] implementation that puts the
//! library's screens, HUD layers and input into the game, and the host adapters that give it a
//! clock, a font and a draw context.

use mod_api::*;

struct Mod;

impl Default for Mod {
    fn default() -> Self {
        Self
    }
}

#[mod_api::horizon_mod]
impl Hooks for Mod {
    fn register(&self, _: &mut dyn Registrar, _: &RegistrationContext) {}
}