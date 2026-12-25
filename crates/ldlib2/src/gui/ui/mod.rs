//! `com.lowdragmc.lowdraglib2.gui.ui` — widgets, layout and the stylesheet engine.
//!
//! The Java package splits into the widget tree (`ui`, `ui/elements`), the LSS style system
//! (`ui/style`), the layout solver (`ui/layout`, which is [`taffy`](https://docs.rs/taffy) here),
//! textures (`gui/texture`) and the renderer (`ui/rendering`). Only the first two are library
//! concerns; the rest need a device.

pub mod style;