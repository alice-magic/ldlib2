//! `com.lowdragmc.lowdraglib2.utils` — the helpers the rest of the library reaches for.
//!
//! The Java package is 58 files and half of them exist only because Java lacks the thing:
//! `Consumer1`..`Consumer16` are arity workarounds, `ReflectionUtils` reads annotations at runtime,
//! `TypeUtils` inspects `Class<?>`. Rust gets those from the language, so they collapse or vanish
//! rather than being reproduced. What survives is ported file by file, and every substitution is
//! written down in the module that makes it.
//!
//! # Standing decisions this package follows
//!
//! - joml → [`glam`](https://docs.rs/glam). `Vector3f` is `Vec3`, `Vector4f` is `Vec4`.
//! - Mojang's `Codec` / `StreamCodec` / `INBTSerializable` → [`serde`], one representation.
//!   [`codecs`] is where `LDLibExtraCodecs` and `ByteBufUtil` land.
//! - `LDLib2.RANDOM` → an explicit `&mut Rng`, never a global. See [`rng::Rng`].
//! - No game dependency in this crate, so the Minecraft-typed helpers take plain values and the
//!   caller supplies the world. [`data`] and [`ray`] are the ones that feel this most.

pub mod animation;
pub mod assets;
pub mod codecs;
pub mod clock;
pub mod color;
pub mod consumer;
pub mod data;
pub mod files;
pub mod history;
pub mod identity;
pub mod number;
pub mod persisted_parser;
pub mod ray;
pub mod rng;
pub mod scope;
pub mod search;
pub mod shape;
pub mod tag;
pub mod text;
pub mod types;
pub mod virtual_level;
pub mod xml;

pub use color::ColorUtils;
pub use number::Number;
pub use rng::Rng;