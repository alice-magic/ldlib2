//! `com.lowdragmc.lowdraglib2.gui.ui.style` — LSS, the stylesheet language, and its engine.
//!
//! An LSS file is a list of rules: a selector, then property declarations. Java parses that into
//! [`StyleRule`]s, matches them against a widget's type hierarchy with
//! [`HierarchicalStyleMatcher`], and resolves each matched property into a typed
//! [`StyleValue`](values) through a [`Property`](properties) registered by name. The result is a
//! [`StyleBag`](engine) a widget reads its own layout and colour out of.
//!
//! # Standing decisions this package follows
//!
//! - joml → [`glam`](https://docs.rs/glam). `Transform2DValue` is a [`Mat4`](glam::Mat4) path, as
//!   [`math::Transform`] already settled.
//! - Mojang's `Codec` → [`serde`]. A [`ValueParser`](engine) produces a
//!   [`serde_json::Value`](crate::utils) and the property narrows it, rather than every value type
//!   carrying its own parser.
//! - No game dependency in this crate, so `ComponentValue`, `ResourceLocationValue` and
//!   `TextureValue` take plain values or small local structs. Do NOT invent a Minecraft module.
//! - Rust has no reflection. `PropertyRegistry` registers by name over a declared table, exactly as
//!   [`AccessorRegistries`](crate::syncdata::AccessorRegistries) does for marks.
//!
//! # What collapses
//!
//! `IValueInterpolator` is [`crate::math::IEase`](crate::math::Eases) already, so a transition names
//! one of those rather than declaring its own interface.

pub mod animation;
pub mod engine;
pub mod properties;
pub mod values;