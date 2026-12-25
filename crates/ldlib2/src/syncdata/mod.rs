//! `com.lowdragmc.lowdraglib2.syncdata` — keeping an object the same on two sides, and in a save.
//!
//! Java's syncdata is built on reflection. An object is an `IManaged`, some of its fields have an
//! annotation, and the rest follows: which fields there are, how each is encoded, who is to be called.
//! Rust has none of that, so all of it is *declared* instead. That is the one decision this module is
//! made of.
//!
//! # From a field to a packet
//!
//! 1. A [`ManagedKey`] is one field of a type: a closure that reads it, one that writes it, and what the
//!    annotations say. A field that is an object with managed fields is a [`ManagedObjectKey`]. A
//!    [`FieldHolder`] has all of them, once per type, with the type's [`RpcMethod`]s.
//! 2. [`FieldHolder::create_refs`] makes a [`Ref`] of each, for one object. It knows whether the field
//!    has yet to be synced or saved, by comparing it to a [mark](MarkFn) of what it was.
//! 3. A [`FieldManagedStorage`] has the refs of one object, and a [`MultiManagedStorage`] those of
//!    several.
//! 4. [`SyncHolder`], [`PersistManagedHolder`] and [`RpcManagedHolder`] do something with a storage:
//!    send what changed, save it, call a method on the other side. A [`BlockEntityHolder`] is all three.
//!
//! What is sent and saved is a [`Value`](serde_json::Value), written to a stream with [`wire`].
//!
//! # Where the packages are
//!
//! | Java | Here |
//! |---|---|
//! | `annotation/`, `field/`, `ManagedFieldUtils` | [`field`], which says what became of each annotation |
//! | `accessor/`, `AccessorRegistries` | [`accessor`]. Most of it is serde's |
//! | `mark/`, `IMarkFunction` | [`mark`] |
//! | `var/` | [`var`] |
//! | `ref/` | [`Ref`], in a module whose name is a keyword: `r#ref` |
//! | `storage/` | [`storage`] |
//! | `holder/`, `SyncValueHolder` | [`holder`], and [`block_entity`] for `blockentity/` |
//! | `rpc/` | [`rpc`] |
//! | `IManaged` | nothing of its own. Its storage and its field holder are values, and what it is told are [closures](FieldManagedStorage::notify_persistence) of the storage |
//! | `IPersistedSerializable` | [`persisted`], which is also where undo and saving meet |
//! | `IContentVersion`, `IContentChangeAware` | [`content_version`] |
//! | `ISubscription` | [`subscription`] |
//! | `utils/TypeFabricator` | nothing. It makes an empty instance for data to be read into, and serde makes one of the data |
//! | `utils/StackSnapshots` | nothing. It copies a stack so that the copy does not change with it, and a mark is such a copy |
//! | a `Codec`, and a `StreamCodec` next to it | `Serialize` and `Deserialize`, through [`value`] and [`wire`] |
//!
//! # Ownership
//!
//! The objects are shared as `Rc<RefCell<_>>`, as [`crate::math::Transform`] is, and the closures of a
//! key borrow them. So nothing here calls a closure while it has the object borrowed, and whoever calls
//! in must not have it borrowed either. The refs keep the object alive; a storage is kept next to its
//! object, and not in it.
//!
//! There is one thread. Java syncs from another than the game's, and the locks and `volatile`s that
//! takes are gone.
//!
//! # What does not throw
//!
//! Data from the other side, or from a file, can be anything. Writing it returns false where Java
//! throws, a field that cannot hold what it is given stays as it was, and [`wire::Reader`] neither nests
//! nor allocates without a limit.
//!
//! A list or a map is not one thing in this. What cannot be read in it is null, or left out where there is
//! no null, and the rest is [read](value::decode): an entry is not worth a whole list, which would be saved
//! empty the next time. That is what `CollectionAccessor` and `MapAccessor` do for the values of a
//! `PrimitiveAccessor`. For those of a `CustomDirectAccessor`, such as an `ItemStack`, they throw in the
//! middle of it, and nothing after it is loaded. Here all are treated as the first.

pub mod accessor;
pub mod bitset;
pub mod block_entity;
pub mod content_version;
pub mod field;
pub mod holder;
pub mod mark;
pub mod persisted;
#[path = "ref_impl.rs"]
pub mod r#ref;
pub mod rpc;
pub mod storage;
pub mod subscription;
pub mod value;
pub mod var;
pub mod wire;

pub use accessor::{
    Accessor, AccessorRegistries, BUILTIN_TYPES, DEFAULT_PRIORITY, DynAccessor, TypeDesc,
};
pub use bitset::BitSet;
pub use block_entity::BlockEntityHolder;
pub use content_version::{ContentChangeAware, ContentVersion};
pub use field::{DynManagedKey, FieldHolder, FieldRefs, KeyFlags, ManagedKey, ManagedObjectKey};
pub use holder::{
    ChunkPos, ManagedHolder, PersistManagedHolder, RpcManagedHolder, SyncHolder, SyncPacketBatch,
    SyncUpdate, SyncValueHolder,
};
pub use mark::{ClosureMark, ContentVersionMark, EncodedMark, MarkFn, MarkStrategies};
pub use persisted::{PersistedSerializable, SavePoint};
pub use r#ref::{Content, FieldContent, MarkListener, ObjectContent, Ref};
pub use rpc::{BoundRpc, RpcArgMeta, RpcError, RpcMethod, RpcMethodMeta, RpcSender};
pub use storage::{FieldManagedStorage, FieldUpdateListener, ManagedStorage, MultiManagedStorage};
pub use subscription::Subscription;
pub use value::{decode, encode};
pub use var::{ArrayVar, ReadOnlyManaged, Var};
pub use wire::{Reader, Writer};
