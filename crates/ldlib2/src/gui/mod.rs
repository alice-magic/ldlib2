//! `com.lowdragmc.lowdraglib2.gui` — the UI half of the library.
//!
//! Java's `gui` package is 1.7 MB across the widget tree, the LSS stylesheet engine, the texture
//! system and the renderer. This crate has no game dependency, so what lands here is the parts that
//! are layout, style and state; the parts that need a GPU stay in [`mod-ldlib2`].
//!
//! Every module names the Java class it reproduces, and the deviations are written down where they
//! happen rather than hidden.

pub mod ui;