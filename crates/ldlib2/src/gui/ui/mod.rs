//! `com.lowdragmc.lowdraglib2.gui.ui` — widgets, layout and the stylesheet engine.
//!
//! The Java package splits into the widget tree (`ui`, `ui/elements`), the LSS style system
//! (`ui/style`), the layout solver (`ui/layout`, which is [`taffy`](https://docs.rs/taffy) here),
//! textures (`gui/texture`) and the renderer (`ui/rendering`). Only the first three are library
//! concerns; the rest need a device.
//!
//! [`widget`] is the base every element inherits from and [`template`] is how a screen is declared
//! in a file rather than built in code. [`style`] resolves a stylesheet against a widget's type
//! hierarchy; [`layout`] turns the resolved properties into a [`taffy`] tree.

pub mod layout;
pub mod style;
pub mod template;
pub mod util;
pub mod widget;