//! `com.lowdragmc.lowdraglib2.gui.ui.style` — LSS, the stylesheet language, and its engine.
//!
//! An LSS file is a list of rules: a selector, then property declarations. Java parses that into
//! [`StyleRule`](engine::StyleRule)s, matches them against a widget's type hierarchy with
//! [`HierarchicalStyleMatcher`](engine::HierarchicalStyleMatcher), and resolves each matched
//! property into a typed [`StyleValue`](values::StyleValue) through a
//! [`Property`](properties::Property) registered by name. The result is a
//! [`StyleBag`](engine::StyleBag) a widget reads its own layout and colour out of.
//!
//! # Standing decisions this package follows
//!
//! - joml → [`glam`](https://docs.rs/glam). A transform value is a [`Mat4`](glam::Mat4) path, as
//!   [`math::Transform`](crate::math::Transform) already settled.
//! - Mojang's `Codec` → [`serde`]. A value parser produces a [`serde_json::Value`](crate::utils)
//!   and the property narrows it, rather than every value type carrying its own parser.
//! - No game dependency in this crate, so a component, resource-location and texture value take
//!   plain values or small local structs. Do NOT invent a Minecraft module.
//! - Rust has no reflection. [`PropertyRegistry`](properties::PropertyRegistry) registers by name
//!   over a declared table, exactly as
//!   [`AccessorRegistries`](crate::syncdata::AccessorRegistries) does for marks.
//!
//! # What collapses
//!
//! The twenty-three value classes become variants of one enum, and the eighteen property classes
//! become table entries: none of them kept a type of its own. The rule index Java keeps is gone,
//! because it was only an optimisation.
//!
//! `IValueInterpolator` is NOT [`crate::math::Eases`](crate::math::Eases). One blends two values at
//! a fraction; the other eases the passage of time. A transition names an ease for its timing and
//! interpolates its values separately, which is what Java does too.
//!
//! # What taffy cannot express
//!
//! [`taffy`](https://docs.rs/taffy) 0.9 has no `min-content`, `max-content`, `fit-content` or
//! `stretch`, and no layout direction, so those sizes fall back to `auto` and direction is ignored.
//! Everything else maps onto taffy's own grid and sizing types.

pub mod animation;
pub mod engine;
pub mod properties;
pub mod values;