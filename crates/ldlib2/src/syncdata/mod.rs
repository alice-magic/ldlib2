//! `com.lowdragmc.lowdraglib2.syncdata` — the synchronised-data backbone.
//!
//! Java's syncdata is built on reflection: [`ManagedKey`] holds a `java.lang.reflect.Field` and a
//! `Type`, `ManagedFieldHolder` walks `getDeclaredFields()`, `AccessorRegistries` keys accessors by
//! `Class<?>`, and eleven annotations are read at runtime. Rust has none of that, so every one of
//! those becomes a *declared* descriptor instead. That is the single decision this module is made
//! of; everything else follows from it.
//!
//! # What replaced what
//!
//! | Java | Rust | Why |
//! |---|---|---|
//! | `@Persisted` / `@DescSynced` / `@DropSaved` / `@LazyManaged` on a field | [`ManagedKey`] built by a fluent constructor | the flags are the annotation; there is nothing left to read |
//! | `ManagedFieldHolder.ofCache(clazz)` | [`FieldHolder`], declared once per type and shared by `Rc` | a Rust type has no runtime class to cache by |
//! | `FieldVar` reflecting `field.get(instance)` | [`Var<T>`] holding a read closure and a write closure | the holder's own field *is* the accessor |
//! | `IAccessor<TYPE>` keyed by `Class<?>` | [`Accessor<T>`] plus [`AccessorRegistries`] matching on a [`TypeDesc`] | no `Class<?>`; the registry matches a declared shape instead |
//! | `IMarkFunction<TYPE, MARK>` | [`MarkFn<T>`] — the mark is the value's own type | Rust has no `Object` to erase into; see below |
//! | `DynamicOps<T>` codecs + `RegistryFriendlyByteBuf` | [`serde_json::Value`] for saves and initial sync, [`wire::Writer`]/[`wire::Reader`] for streams | one value representation, per the crate's standing decision |
//! | `java.util.BitSet` | [`BitSet`] | |
//! | `ReentrantLock` + `volatile` | plain fields | the library half has no game thread; `Transform` already settled on single-threaded ownership |
//! | `@RPCMethod` reflection | [`rpc::RpcMethod`] with a named closure | |
//! | `@ReadOnlyManaged(serializeMethod = …)` | [`var::ManagedVar`] holding the two functions | |
//!
//! # What collapsed, and why it is not a loss
//!
//! Java's `var` package has six classes — `FieldVar`, `ReadOnlyVar`, `ArrayVar`, `ManagedHolderVar`,
//! `IReadOnlyManagedVar` and the `IVar` interface. Four of them differ only in *where the value
//! comes from*, so [`var::Var`] takes that as a constructor argument: [`Var::field`] for a field
//! reached through the holder, [`Var::owned`] for a value the var owns, [`Var::defaulted`] for
//! `ManagedHolderVar.ofNull`. `ReadOnlyVar.set` throwing `UnsupportedOperationException` becomes
//! [`Var::set`] returning false, because a library that cannot throw should not invent an error
//! type for it.
//!
//! Four more Java classes have no Rust counterpart at all, and are dropped rather than faked:
//!
//! - `utils/TypeFabricator` exists because `List`, `Set`, `Queue`, `Deque`, `Map` and `Collection`
//!   are interfaces with no no-arg constructor, so it maps each to a concrete one. In Rust those
//!   are all `Default`, so `T: Default` *is* the fabricator.
//! - `utils/StackSnapshots` copies an `ItemStack` and forces its component map to be owned. That
//!   is a Mojang aliasing detail with no analogue once the value is a [`serde_json::Value`].
//! - `mark/ItemHandlerStrategy` and `mark/FluidStorageStrategy` mark by comparing an item or fluid
//!   handler's contents. Both need a registry this crate does not have; a mod registers its own
//!   through [`MarkStrategies::register`].
//! - `holder/blockentity/*` — five interfaces mixing the sync, persist and RPC faces into
//!   `BlockEntity`. They are Minecraft's, not the library's, and [`holder::ManagedHolder`] already
//!   carries every method they declare.
//!
//! # The mark
//!
//! Java's `IMarkFunction<TYPE, MARK>` lets the mark be a different type from the value — a
//! `ContentVersionStrategy` marks an `IContentVersion` with a `Long`. Here [`MarkFn<T>`] marks a
//! value with a `T`. That is not a loss in practice: a content-versioned type compares by
//! `content_version()`, so marking it with a clone of itself and comparing versions gives the same
//! answer at the same cost. It is recorded as a deviation because it is one.
//!
//! # Ownership
//!
//! A [`Ref<T>`] reads and writes through closures that borrow the holder, so holders are shared
//! with `Rc<RefCell<_>>` exactly as [`crate::math::Transform`] already is. `Ref` is object-safe
//! through [`DynRef`], which is what [`storage::ManagedStorage`] holds.

pub mod accessor;
pub mod bitset;
pub mod content_version;
pub mod field;
pub mod holder;
pub mod mark;
pub mod persisted;
pub mod rpc;
pub mod storage;
pub mod subscription;
pub mod var;
pub mod wire;

pub use accessor::{
    Accessor, AccessorBuilder, AccessorRegistries, BUILTIN_TYPES, DEFAULT_PRIORITY, DynAccessor,
    Policy, TypeDesc,
};
pub use bitset::BitSet;
pub use content_version::{ContentChangeAware, ContentVersion};
pub use field::{DynManagedKey, FieldHolder, FieldRefs, KeyFlags, ManagedKey};
pub use holder::{
    apply_managed_entries, managed_entries, ManagedHolder, PersistManagedHolder, RpcManagedHolder,
    SyncHolder, SyncPacket, SyncPacketBatch, SyncValueHolder,
};
pub use mark::{ClosureMark, ContentVersionMark, DynMark, LazyMark, Marked, MarkFn, MarkStrategies, WithFallback};
pub use persisted::PersistedSerializable;
pub use rpc::{RpcArgMeta, RpcMethod, RpcMethodMeta, RpcSender};
pub use storage::{FieldManagedStorage, FieldUpdateListener, ManagedStorage, MultiManagedStorage};
pub use subscription::Subscription;
pub use var::{ArrayVar, ManagedVar, Var};
pub use wire::{Reader, Writer};

/// `IRef<TYPE>` — a reference to one managed field, carrying its dirtiness.
///
/// Java splits this into `Ref` (abstract), `DirectRef`, `UniqueDirectRef`, `MutableDirectRef`,
/// `ReadOnlyRef`, `ReadOnlyManagedRef`, `IManagedReadOnlyRef`, `DirectArrayRef` and
/// `ReadOnlyArrayRef`. Rust gets the same behaviour from one generic [`Ref<T>`] whose change
/// detection is a [`accessor::Policy`], because the only thing those classes differ in *is* the
/// policy. `DynRef` is the object-safe face [`storage::ManagedStorage`] uses.
pub mod r#ref {
    pub use super::ref_impl::*;
}

mod ref_impl;

pub use ref_impl::{DynRef, Ref};