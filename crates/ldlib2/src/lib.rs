//! Low Drag Lib2 in Rust.
//!
//! A port of LDLib2 2.2.52 (Low Drag MC, NeoForge, Minecraft 1.21.1). The Java original is a
//! library for UI, rendering, synchronisation and in-game editors; this crate is the library half of
//! that, with no game dependency, so `cargo test` covers it on its own. [`mod-ldlib2`] is the seam
//! that puts it into a Horizon game.
//!
//! Every module names the Java class it reproduces, and the deviations are written down where they
//! happen rather than hidden.

pub mod r#async;
pub mod client;
pub mod configurator;
pub mod core;
pub mod editor;
pub mod gui;
pub mod math;
pub mod misc;
pub mod networking;
pub mod nodegraph;
pub mod registry;
pub mod syncdata;
pub mod uitest;
pub mod utils;