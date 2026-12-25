//! `com.lowdragmc.lowdraglib2.gui` — the UI half of the library.
//!
//! Java's `gui` package is 1.7 MB across the widget tree, the LSS stylesheet engine, the texture
//! system and the renderer. This crate has no game dependency and no device, so drawing ends here in
//! vertices and draw calls as data; handing those to the GPU is left to [`mod-ldlib2`].
//!
//! Every module names the Java class it reproduces, and the deviations are written down where they
//! happen rather than hidden.

pub mod editor;
pub mod factory;
pub mod holder;
pub mod slot;
pub mod sync;
pub mod texture;
pub mod ui;
