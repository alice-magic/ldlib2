//! `com.lowdragmc.lowdraglib2.configurator` — the config system behind every editable field.
//!
//! Java reflects over `@Configurable` and `@ConfigSetter` on a holder's fields, finds an
//! `IConfiguratorAccessor` per type, and builds a tree of edit actions from it. Rust declares instead
//! of reflecting, so what is left of the configurator is the part Java could not get from the
//! language — the edit actions, the undo history, and the per-type accessors.
//!
//! One thing does not come for free. A [`FieldHolder`](crate::syncdata::FieldHolder) knows every
//! managed field but erases its type, because [`DynManagedKey`](crate::syncdata::DynManagedKey) has
//! to be object safe. So each editable field declares its own [`TypeDesc`] and annotations alongside
//! the key, and [`parser`] walks those declarations rather than the holder.
//!
//! # Standing decisions this package follows
//!
//! - joml → [`glam`](https://docs.rs/glam). Every `Vector2fAccessor` and friends becomes one
//!   accessor over the glam type it replaces.
//! - Mojang's `Codec` / `StreamCodec` → [`serde`]. An accessor serialises through
//!   [`serde_json::Value`](crate::utils), the crate's one value representation.
//! - No game dependency in this crate, so the Minecraft-typed accessors — block, block pos, block
//!   state, entity type, fluid, item, item stack, tag, resource location — take plain values or
//!   small local structs. [`utils::data`] already has `BlockPos`, `Direction`, `BlockState`,
//!   `ItemStack` and `CompoundTag`; reuse them rather than inventing a second set.
//! - Rust has no reflection, so `ConfiguratorAccessors.init()` registering forty accessors by class
//!   becomes a declared table keyed by [`TypeDesc`](crate::syncdata::TypeDesc), exactly as
//!   [`AccessorRegistries`](crate::syncdata::AccessorRegistries) does for marks.
//!
//! # What collapses
//!
//! The eleven `annotation/` classes exist to be read at runtime. Once the fields are declared, most
//! of them are documentation: `@Configurable` says a field is managed, which
//! [`ManagedKey`](crate::syncdata::ManagedKey) already says. What survives is the part that carries
//! data the declaration cannot — a number's min and max, a selector's option list, a header's label.

pub mod accessors;
pub mod core;
pub mod parser;
pub mod ui;